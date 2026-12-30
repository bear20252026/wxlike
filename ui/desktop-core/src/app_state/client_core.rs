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

/// `AppState` 持有的共享核心句柄：会话本体 + 可控 token 的传输层。
pub(super) struct ClientCoreHandle {
    pub(super) session: Arc<Session>,
    pub(super) transport: Arc<HttpTransport>,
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

    /// 桌面登录态变化后同步 token 到共享核心的 `HttpTransport`。
    pub(crate) fn set_http_token(&self, token: Option<String>) {
        self.http().token = token.clone();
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
    /// 不复用旧 `messages.db`，避免两个存储层在同一文件上写坏 schema。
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
        let base = self.http_base();
        let token = self.auth_token();
        let dir = data_dir.to_path_buf();
        let slot = self.client_core.clone();
        tauri::async_runtime::spawn(async move {
            let secrets: Arc<dyn Secrets> =
                Arc::new(wxlike_client_native::OsSecrets::new("wxlike", Some(&dir)));
            match open_client_core(&base, &dir, secrets, token).await {
                Ok(handle) => {
                    let session = handle.session.clone();
                    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(handle);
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
                }
            }
        });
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
        result.into_payload().map_err(|err| err.to_string()).map(|data| {
            data.map_or(wxlike_types::ActionOutcome::Empty, |data| {
                wxlike_types::ActionOutcome::Ok { data }
            })
        })
    }
}

/// 用给定密钥后端打开共享核心端口（不触碰 Tauri 状态，便于测试）。
pub(super) async fn open_client_core(
    base_url: &str,
    data_dir: &Path,
    secrets: Arc<dyn Secrets>,
    token: Option<String>,
) -> Result<ClientCoreHandle, String> {
    std::fs::create_dir_all(data_dir).map_err(|err| format!("data dir: {err}"))?;
    let transport = Arc::new(HttpTransport::new(base_url));
    transport.set_token(token);
    let store = Arc::new(
        SqliteStore::open(data_dir.join("client.db"))
            .map_err(|err| format!("client.db: {err}"))?,
    );
    let platform = Arc::new(FileLockPlatform::new(data_dir.join("client.lock")));
    let ports = Ports::new(
        transport.clone(),
        store,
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
        let secrets = Arc::new(
            FileSecrets::open(dir.join("secrets.tsv")).expect("legacy file secrets"),
        );
        let handle = open_client_core("http://127.0.0.1:1", &dir, secrets, Some("t".into()))
            .await
            .expect("open session");
        let state = AppState::new("http://127.0.0.1:1");
        state.install_client_core(handle);
        state.set_http_token(Some("token-2".into()));
        assert!(state.client_core_session().is_some());
        assert_eq!(state.auth_token().as_deref(), Some("token-2"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
