//! AppState：一个窗口的整个后端状态与业务方法。
//!
//! G00-02 纯移动拆分：内容自原 app_state.rs 原样搬出，签名零改动；
//! 状态结构、构造与跨子模块共享原语留在本模块，业务按职责分到
//! auth/social/wallet/media/hub/messaging/local_db/secret/sessions/events。
//! 可见性经 lib.rs 的 pub(crate) 再导出 + `use super::*` 保持。

use super::*;

pub(crate) use wxlike_client_native::SqliteStore;

pub struct AppState {
    /// 共享 HTTP 传输：桌面读路径与 `client_core::Session` 的 `HttpTransport`
    /// 共用同一个 `HttpTransport`（同一个 ureq agent / live token 槽），不再另建
    /// 第二份 `wxlike_client::Http`。锁只保护切换服务器时的整只替换。
    pub(super) http: Mutex<Arc<wxlike_client_native::HttpTransport>>,
    pub(super) seq: AtomicU64,
    /// P1 secret chat: the local Olm account, held for the app session
    /// (key persistence lands with P4's full secret chats). Shared with the
    /// receive pump so inbound sealed payloads decrypt before emit.
    pub(super) secret: Arc<Mutex<Option<SecretStore>>>,
    /// 数据目录（本地库所在目录）：秘密聊天的密钥与快照也放这里。
    pub(super) data_dir: Mutex<Option<std::path::PathBuf>>,
    /// 秘密会话开关的本地缓存。**服务端是唯一真相**（`secret_settings`），
    /// 这里只是发送路径的快速判断：每发一条都去 GET 一次不现实，而且网络
    /// 抖动不该让"这条能不能发"变得不可知。
    pub(super) secret_convs: Mutex<std::collections::HashMap<String, bool>>,
    /// 会话 TTL 缓存（0 = 不消失）。与本地库 `secret_ttls` 表同步，
    /// 这样重启后离线也能继续按期限清理。
    pub(super) secret_ttls: Arc<Mutex<std::collections::HashMap<String, u64>>>,
    pub(super) ttl_purge_started: AtomicBool,
    /// 共享核心唯一本地库（`client.db`）：历史/回显/kv/秘密 TTL 全部落这一份，
    /// 与 `client_core` 句柄持有的 `Arc<SqliteStore>` 指向同一库文件。
    pub(super) local: Arc<Mutex<Option<Arc<SqliteStore>>>>,
    /// 当前控制面基址的来源（`default`/`saved`/`env`），由引导与 config.set 维护。
    pub(super) server_source: Mutex<String>,
    /// 本地连接状态记账（`unknown`/`connecting`/`online`/`offline`）。
    pub(super) conn: Mutex<ConnStatus>,
    /// `platform.file` 句柄令牌表（open→read_chunk→close）+ 对话框授权路径集合。
    /// P0 安全修复：文件读不再接受任意路径字符串，只认句柄 + 允许根白名单。
    pub(super) file_handles: Mutex<FileHandleTable>,
    /// B2：桌面端持有的共享客户端核心会话（`client_core::Session`），
    /// 由 [`app_state::client_core`] 装配并同步登录 token / 后台补发。
    pub(super) client_core: Arc<Mutex<Option<client_core::ClientCoreHandle>>>,
    /// 启动任务只投递一次，避免并发调用 `start_client_core_session` 抢同一把
    /// `client.lock` 导致第二个 Session 打开失败。
    pub(super) client_core_started: AtomicBool,
    /// 就绪屏障：`start_client_core_session` 打开成功才写入 `Ok`，打开失败写入
    /// `Err`；发送/读取/订阅在未就绪时 fail-closed 返回明确错误。
    pub(super) client_core_ready:
        Arc<Mutex<Option<Result<Arc<wxlike_client_core::runtime::Session>, String>>>>,
}

mod auth;
mod client_core;
pub(crate) use client_core::ClientCoreSendOutcome;
mod connection;
use connection::*;
mod events;
mod file_handles;
pub(crate) use file_handles::{FileHandleError, FileHandleTable};
mod hub;
mod local_db;
mod media;
mod messaging;
mod messaging_http;
pub(crate) use messaging::rich_msg_body;
mod secret;
mod sessions;
mod social;

impl AppState {
    /// 控制面默认基址的**唯一**收敛点。lib.rs 装配处不再写死地址；启动优先级见
    /// [`AppState::bootstrap`]（本地 SQLite kv `server.base_url` > 环境变量
    /// `WXLIKE_SERVER` > 本常量）。
    pub const DEFAULT_BASE_URL: &str = "http://175.178.227.196:8099";

    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            http: Mutex::new(Arc::new(wxlike_client_native::HttpTransport::new(base_url))),
            seq: AtomicU64::new(1),
            secret: Arc::new(Mutex::new(None)),
            data_dir: Mutex::new(None),
            secret_convs: Mutex::new(std::collections::HashMap::new()),
            secret_ttls: Arc::new(Mutex::new(std::collections::HashMap::new())),
            ttl_purge_started: AtomicBool::new(false),
            local: Arc::new(Mutex::new(None)),
            server_source: Mutex::new("default".to_string()),
            conn: Mutex::new(ConnStatus::default()),
            file_handles: Mutex::new(FileHandleTable::new()),
            client_core: Arc::new(Mutex::new(None)),
            client_core_started: AtomicBool::new(false),
            client_core_ready: Arc::new(Mutex::new(None)),
        }
    }

    /// 启动引导：按 **本地 SQLite kv `server.base_url` > 环境变量 `WXLIKE_SERVER`
    /// > [`DEFAULT_BASE_URL`]** 的优先级解析控制面基址，并记录来源。
    ///
    /// 本地库尚未打开（登录前）时，这里只在 `client.db` 已存在的情况下短开一条
    /// 只读连接读 kv，不替换 AppState 的本地库槽位；读不到/文件不存在就继续往下。
    pub fn bootstrap(data_dir: Option<&std::path::Path>) -> (Self, String) {
        let (base, source) = resolve_initial_base_url(data_dir);
        let state = Self::new(base);
        *state
            .server_source
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = source.clone();
        (state, source)
    }

    pub(crate) fn http(&self) -> MutexGuard<'_, Arc<wxlike_client_native::HttpTransport>> {
        self.http.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 当前共享传输的 `Arc`（Session 端口与读路径共用同一实例）。
    pub(crate) fn transport_arc(&self) -> Arc<wxlike_client_native::HttpTransport> {
        self.http().clone()
    }

    /// `platform.file` 句柄表（open/read/close/grant 都经这把锁）。
    pub(crate) fn file_handles(&self) -> MutexGuard<'_, FileHandleTable> {
        self.file_handles
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed)
    }

    /// 数据目录。秘密聊天**必须**有它才能持久化密钥，所以没打开本地库时
    /// 明确报错，而不是退回进程内状态（那等于"重启换身份"）。
    pub(crate) fn data_dir(&self) -> Result<std::path::PathBuf, String> {
        self.data_dir
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or("本地库未打开：秘密聊天需要数据目录保存密钥".to_string())
    }

    /// 控制面地址（`http://host:port`），诊断用。
    pub(crate) fn http_base(&self) -> String {
        self.http
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .base
            .clone()
    }

    /// 本地库槽位（core 桥与备份导入共用同一把锁）。
    pub(crate) fn local_arc(&self) -> Arc<Mutex<Option<Arc<SqliteStore>>>> {
        self.local.clone()
    }

    /// 备份导入前关闭本地库：整文件替换必须先让两条连接放手。
    pub(crate) fn close_local(&self) {
        *self.local.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// 就绪屏障：共享核心 Session 已打开完成。
    pub(crate) fn mark_client_core_ready(
        &self,
        result: Result<Arc<wxlike_client_core::runtime::Session>, String>,
    ) {
        *self
            .client_core_ready
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(result);
    }

    /// 当前共享核心会话；未就绪时返回明确错误（fail-closed），不静默回退旧链路。
    pub(crate) fn require_client_core_session(
        &self,
    ) -> Result<Arc<wxlike_client_core::runtime::Session>, String> {
        self.client_core_session()
            .ok_or_else(|| "client-core session 尚未就绪，已拒绝操作（fail-closed）".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R5 #73 复核：local_history 的翻页游标必须在 TTL 过滤**前**按原始页判定。
    ///
    /// 构造：5 条消息，最新一条（seq 5）已到期，其余 4 条新鲜；limit=4。
    /// store.page 取满 4 条（seq 5,4,3,2），TTL 过滤掉 seq 5 后只剩 3 条。
    /// 正确行为：原始页取满 limit ⇒ 还有更旧消息（seq 1），游标应非空，
    /// 翻页能拿到 seq 1。若用过滤后的 rows.len()==limit 判定，会误以为到底，
    /// 游标置 null，seq 1 被静默丢弃。
    #[test]
    fn local_history_cursor_survives_ttl_filtering() {
        // 纳秒级唯一目录+会话 id：避免并行测试/残留文件互相干扰（flaky 防护）。
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("wxlike-ttl-cursor-{}-{}", std::process::id(), uniq));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("local.db");

        let state = AppState::new("http://127.0.0.1:1");
        state.local_open(&db).unwrap();

        let conv = format!("d-ttl-cursor-{uniq}");
        let conv = conv.as_str();
        // 60s 而不是 1s：CI 冷启动时 local_open + 五条写入可能超过 1s，
        // 那样连“新鲜”消息也会过期，测试会以 0 条失败。TTL 长短不影响
        // 本用例的翻页语义，只影响时间余量。
        let ttl_ms: u64 = 60_000;
        // 直接写内存 TTL 缓存，避免依赖服务端（单元测试离线）。
        state.cache_secret_conv(conv, true, ttl_ms);
        let now = wxlike_core::types::now_ms() as i64;

        // seq 1..4 新鲜；seq 5 已到期（sent_at + ttl <= now）。
        for seq in 1..=4i64 {
            state.local_append(&serde_json::json!({
                "kind": "msg.text", "conv_id": conv, "seq": seq,
                "msg_id": format!("m{seq}"), "sender": "a", "text": format!("fresh {seq}"),
                "sent_at_ms": now,
            }));
        }
        state.local_append(&serde_json::json!({
            "kind": "msg.text", "conv_id": conv, "seq": 5,
            "msg_id": "m5", "sender": "a", "text": "expired 5",
            "sent_at_ms": now - ttl_ms as i64 - 10_000,
        }));

        let page1 = state.local_history(conv, 0, 4).unwrap();
        let msgs = page1["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3, "到期的 seq 5 被过滤，剩 seq 2,3,4");
        assert!(msgs.iter().all(|m| m["text"] != "expired 5"));

        let cursor = page1["next_before_seq"].as_i64();
        assert!(
            cursor.is_some(),
            "原始页取满 limit，仍有更旧的 seq 1，游标不能为 null（R5 #73）"
        );

        let page2 = state.local_history(conv, cursor.unwrap(), 4).unwrap();
        let msgs2 = page2["messages"].as_array().unwrap();
        assert!(
            msgs2.iter().any(|m| m["text"] == "fresh 1"),
            "翻页必须能拿到更旧的 seq 1，不能被静默丢弃"
        );

        let _ = std::fs::remove_file(&db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_conversation_cursors_take_max_positive_seq_per_conv() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("wxlike-cursors-{}-{}", std::process::id(), uniq));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("local.db");
        let state = AppState::new("http://127.0.0.1:1");
        state.local_open(&db).unwrap();
        let a = format!("d-a-{uniq}");
        let b = format!("d-b-{uniq}");
        for (conv, seq, mid) in [
            (a.as_str(), 1, "a1"),
            (a.as_str(), 3, "a3"),
            (b.as_str(), 7, "b7"),
        ] {
            state.local_append(&serde_json::json!({
                "kind": "msg.text", "conv_id": conv, "seq": seq,
                "msg_id": mid, "sender": "a", "text": "hi", "sent_at_ms": 1,
            }));
        }
        let mut cursors = {
            let guard = state.local.lock().unwrap();
            guard.as_ref().unwrap().conversation_cursors().unwrap()
        };
        cursors.sort();
        assert_eq!(cursors, vec![(a, 3), (b, 7)]);
        let _ = std::fs::remove_file(&db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// P0-2（issue #634）：秘密聊天闸门必须 fail-closed——
    /// 1) 缓存未命中且服务端不可达时，`conv_is_secret`/`conv_ttl_ms` 报错而不是
    ///    静默返回 false/0（旧实现会在网络抖动时放行明文）；
    /// 2) 重启后 `local_open` 从本地库恢复开关与 TTL，离线也有确定答案。
    #[test]
    fn secret_gate_fails_closed_offline_and_restores_from_disk() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "wxlike-secret-gate-{}-{}",
            std::process::id(),
            uniq
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("local.db");

        let state = AppState::new("http://127.0.0.1:1");
        state.local_open(&db).unwrap();
        state.cache_secret_conv("c-secret", true, 60_000);
        state.cache_secret_conv("c-plain", false, 0);

        // 未知会话 + 离线：必须显式报错，不能 fail-open。
        assert!(
            state.conv_is_secret("c-unknown").is_err(),
            "unknown conv with unreachable server must fail closed"
        );
        assert!(
            state.conv_ttl_ms("c-unknown").is_err(),
            "unknown TTL with unreachable server must fail closed"
        );

        // 重启：新 AppState 重新打开同一个本地库。
        let restored = AppState::new("http://127.0.0.1:1");
        restored.local_open(&db).unwrap();
        assert_eq!(
            restored.conv_is_secret("c-secret").unwrap(),
            true,
            "secret flag restored from local store"
        );
        assert_eq!(
            restored.conv_ttl_ms("c-secret").unwrap(),
            60_000,
            "TTL restored from local store"
        );
        assert_eq!(
            restored.conv_is_secret("c-plain").unwrap(),
            false,
            "disabled flag restored too"
        );
        assert_eq!(restored.conv_ttl_ms("c-plain").unwrap(), 0);

        let _ = std::fs::remove_file(&db);
        let _ = std::fs::remove_file(db.with_extension("db-wal"));
        let _ = std::fs::remove_file(db.with_extension("db-shm"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
