//! 桌面端共享核心会话（B2）：`AppState` 持有进程内唯一的 `client_core::Session`。
//!
//! 本文件只负责装配与生命周期：端口实现全部来自 `wxlike-client-native`，
//! 业务命令仍由 `client-core` 的 router 决定。当前 `AppState` 的旧发送路径
//! 在状态机上逐段迁移，Session 已先接管登录 token 同步、后台补发泵与
//! `client-core` 独立 outbox（后续动作接入只需调用 [`AppState::dispatch_client_core`]）。

use super::*;

use std::path::Path;
use std::sync::Arc;

use wxlike_client_core::ports::{Ports, Secrets};
use wxlike_client_core::runtime::Session;
use wxlike_client_native::{
    ChannelNotifications, FileLockPlatform, HttpTransport, SqliteStore, SystemClock,
};

/// 共享核心 `msg.send` 的同步结果：服务端已接受（带回执 JSON）或已落入
/// Session 自己的持久 outbox。
pub(crate) enum ClientCoreSendOutcome {
    Accepted(serde_json::Value),
    Queued,
}

/// `AppState` 持有的共享核心句柄：会话本体 + 可控 token 的传输层 + 唯一本地库。
pub(super) struct ClientCoreHandle {
    pub(super) session: Arc<Session>,
    pub(super) transport: Arc<HttpTransport>,
    pub(super) store: Arc<SqliteStore>,
}

impl AppState {
    /// 挂载一份已打开的共享核心会话（测试与组合根共用）。
    pub(crate) fn install_client_core(&self, handle: ClientCoreHandle) {
        *self
            .client_core
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(handle);
    }

    /// 当前共享核心会话；尚未打开（或打开失败）时为 `None`。
    pub(crate) fn client_core_session(&self) -> Option<Arc<Session>> {
        self.client_core
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|handle| handle.session.clone())
    }

    /// 共享核心唯一本地库（`client.db`）；尚未就绪时为 `None`。
    pub(crate) fn shared_store(&self) -> Option<Arc<SqliteStore>> {
        self.client_core
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|handle| handle.store.clone())
    }

    /// 桌面登录态变化后同步 token 到共享核心的 `HttpTransport`。
    pub(crate) fn set_http_token(&self, token: Option<String>) {
        self.http().set_token(token.clone());
        if let Some(handle) = self
            .client_core
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            handle.transport.set_token(token);
        }
    }

    /// 启动时打开共享核心 Session 并启动后台补发泵。
    ///
    /// 使用独立 `client.db` 与 `client.lock`（`client-native` 的既有布局），
    /// 使用独立 `client.db` 与 `client.lock`，避免两个存储层在同一文件上写坏 schema。
    pub fn start_client_core_session(&self, data_dir: &Path) {
        if self
            .client_core
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
            || self.client_core_started.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let transport = self.transport_arc();
        let token = self.auth_token();
        let dir = data_dir.to_path_buf();
        let slot = self.client_core.clone();
        let ready_slot = self.client_core_ready.clone();
        tauri::async_runtime::spawn(async move {
            let secrets: Arc<dyn Secrets> =
                Arc::new(wxlike_client_native::OsSecrets::new("wxlike", Some(&dir)));
            match open_client_core(transport, &dir, secrets, token).await {
                Ok(handle) => {
                    let session = handle.session.clone();
                    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(handle);
                    *ready_slot.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(Ok(session.clone()));
                    // 空队列/离线不空转：与桌面旧泵共用 PumpPolicy 节拍。
                    let mut wait = std::time::Duration::ZERO;
                    loop {
                        if !wait.is_zero() {
                            tokio::time::sleep(wait).await;
                        }
                        if session.cancellation().is_cancelled() {
                            break;
                        }
                        wait = match session.pump(16).await {
                            Ok(report) => {
                                use wxlike_client_core::outbox_kernel::PumpPolicy;
                                PumpPolicy::next_tick(true, report.deferred > 0)
                            }
                            Err(err) => {
                                eprintln!("[desktop] client-core outbox pump: {err}");
                                use wxlike_client_core::outbox_kernel::PumpPolicy;
                                PumpPolicy::next_tick(false, false)
                            }
                        };
                    }
                }
                Err(err) => {
                    eprintln!("[desktop] client-core session open failed: {err}");
                    *ready_slot.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(Err(format!("client-core session: {err}")));
                }
            }
        });
    }

    /// 把桌面桥的文本/图片发送参数转成 `client_core` 的 `msg.send` 命令。
    ///
    /// fail-closed：共享核心未打开（会话尚未就绪）或请求键不是合法的
    /// catalog 幂等键时直接返回错误，不再回退到任何旧 HTTP/QUIC 发送路径。
    /// `Queued` 表示 Session 已把消息写入自己的持久 outbox，调用方据此返回
    /// `LOCAL_QUEUED`，由 Session 自己的持久 outbox 负责补发。
    pub(crate) fn send_msg_via_client_core(
        &self,
        conv_id: &str,
        wire: &serde_json::Value,
        key: &str,
    ) -> Result<ClientCoreSendOutcome, String> {
        self.client_core_session()
            .ok_or_else(|| "client-core session 尚未就绪，已拒绝发送（fail-closed）".to_string())?;
        let idem =
            wxlike_types::IdempotencyKey::parse(key).map_err(|err| format!("非法幂等键：{err}"))?;
        let kind = wire
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("text");
        let mut params = serde_json::json!({
            "conv": conv_id,
            "kind": kind,
            "idempotency_key": key,
        });
        // text/image 基础字段；voice/file/sticker 的富消息字段与桌面
        // `messaging_send_rich_wire_body` 一一对应，原样透传给 catalog。
        for field in [
            "text",
            "media_id",
            "duration_ms",
            "waveform",
            "name",
            "size",
            "sha256",
            "pack",
            "sticker",
        ] {
            if let Some(value) = wire.get(field) {
                params[field] = value.clone();
            }
        }
        let action = wxlike_types::ActionId::parse("msg.send")
            .map_err(|err| format!("msg.send action id: {err}"))?;
        let request =
            wxlike_types::ActionRequest::new(action, params, wxlike_types::TraceId::derive(key))
                .with_idempotency(idem);
        let outcome = self.dispatch_client_core(request)?;
        match outcome {
            wxlike_types::ActionOutcome::Empty => {
                Ok(ClientCoreSendOutcome::Accepted(serde_json::json!({})))
            }
            wxlike_types::ActionOutcome::Ok { data }
                if data.get("queued").and_then(serde_json::Value::as_bool) == Some(true) =>
            {
                Ok(ClientCoreSendOutcome::Queued)
            }
            wxlike_types::ActionOutcome::Ok { data } => Ok(ClientCoreSendOutcome::Accepted(data)),
            wxlike_types::ActionOutcome::Failed { error } => Err(error.to_string()),
        }
    }

    /// 通过共享核心执行一条 catalog 命令（调用方负责把 `params` 规整为
    /// 命令契约字段）。未打开共享核心时返回明确错误，不静默回退到旧 HTTP。
    pub(crate) fn dispatch_client_core(
        &self,
        request: wxlike_types::ActionRequest,
    ) -> Result<wxlike_types::ActionOutcome, String> {
        let session = self
            .client_core_session()
            .ok_or_else(|| "client-core session 尚未打开".to_string())?;
        let result = wait(session.dispatch(request));
        result
            .into_payload()
            .map_err(|err| err.to_string())
            .map(|data| {
                data.map_or(wxlike_types::ActionOutcome::Empty, |data| {
                    wxlike_types::ActionOutcome::Ok { data }
                })
            })
    }
}

/// 用给定密钥后端打开共享核心端口（不触碰 Tauri 状态，便于测试）。
pub(super) async fn open_client_core(
    transport: Arc<HttpTransport>,
    data_dir: &Path,
    secrets: Arc<dyn Secrets>,
    token: Option<String>,
) -> Result<ClientCoreHandle, String> {
    std::fs::create_dir_all(data_dir).map_err(|err| format!("data dir: {err}"))?;
    transport.set_token(token);
    let store = Arc::new(
        SqliteStore::open(data_dir.join("client.db")).map_err(|err| format!("client.db: {err}"))?,
    );
    let platform = Arc::new(FileLockPlatform::new(data_dir.join("client.lock")));
    let ports = Ports::new(
        transport.clone(),
        store.clone(),
        Arc::new(SystemClock::new()),
        secrets,
        platform,
        Arc::new(ChannelNotifications::new()),
    );
    let session = Session::open(ports)
        .await
        .map_err(|err| format!("client-core session: {err}"))?;
    Ok(ClientCoreHandle {
        session: Arc::new(session),
        transport,
        store,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_client_native::FileSecrets;

    #[tokio::test]
    async fn desktop_app_state_holds_live_client_core_session() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "wxlike-desktop-session-{}-{uniq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let secrets =
            Arc::new(FileSecrets::open(dir.join("secrets.tsv")).expect("legacy file secrets"));
        let transport = Arc::new(HttpTransport::new("http://127.0.0.1:1"));
        let handle = open_client_core(transport, &dir, secrets, Some("t".into()))
            .await
            .expect("open session");
        let state = AppState::new("http://127.0.0.1:1");
        state.install_client_core(handle);
        state.set_http_token(Some("token-2".into()));
        assert!(state.client_core_session().is_some());
        assert_eq!(state.auth_token().as_deref(), Some("token-2"));
        // 离线时文本发送交给 Session：写进 client.db 的 outbox 并返回 Queued，
        // 调用方据此返回 LOCAL_QUEUED，记录落 Session 自己的持久 outbox。
        let wire = serde_json::json!({"kind": "text", "text": "hi", "idempotency_key": "k-test"});
        let outcome = state
            .send_msg_via_client_core("c1", &wire, "k-test")
            .expect("dispatch");
        assert!(matches!(outcome, ClientCoreSendOutcome::Queued));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
