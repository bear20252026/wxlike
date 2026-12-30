//! AppState：一个窗口的整个后端状态与业务方法。
//!
//! G00-02 纯移动拆分：内容自原 app_state.rs 原样搬出，签名零改动；
//! 状态结构、构造与跨子模块共享原语留在本模块，业务按职责分到
//! auth/social/wallet/media/hub/messaging/local_store/secret/sessions/events。
//! 可见性经 lib.rs 的 pub(crate) 再导出 + `use super::*` 保持。

use super::*;

pub struct AppState {
    pub(super) http: Mutex<Http>,
    /// `Arc` 是为了让后台泵能跨线程持有它（重连会替换里面的 Client，
    /// 泵每轮重新读一次，所以必须共享同一个槽而不是拷贝一份）。
    pub(super) client: Arc<Mutex<Option<Client>>>,
    pub(super) hub_addr: Mutex<Option<String>>,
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
    /// P2 local message library (client-side SQLite): the chat opens from
    /// disk instantly, the server history only *adds* older rows.
    pub(super) local: Arc<Mutex<Option<LocalStore>>>,
    /// 发送队列：`send()` 失败的消息落盘，连上后自动重发。
    /// 进程被杀也不丢——见 `wxlike_client_core::outbox_kernel::Outbox`。
    pub(super) outbox: Mutex<Option<Arc<wxlike_client_core::outbox_kernel::Outbox>>>,
    /// 重发泵只起一次：每次 `connect_hub` 都 spawn 一个的话，
    /// 重连三次就有三个线程同时抢同一条任务（靠数据库状态不会重发两次，
    /// 但白烧 CPU）。
    pub(super) outbox_pump: std::sync::atomic::AtomicBool,
    /// 重发泵立即唤醒信号：入队/重试/重连后立刻冲一轮，避免空队列 30s
    /// 空闲节拍造成新消息长时间排队。
    pub(super) outbox_wake: Arc<tokio::sync::Notify>,
    /// 收包泵代次：每次 start_recv_pump 抬一代，旧泵在下一条事件/错误后
    /// 退场——重连不再叠出双泵（旧实现重连后两个泵同时跑，重复 `im-in`、
    /// 旧泵断开时还会误报 `im-down`）。
    pub(super) pump_generation: Arc<AtomicU64>,
    /// 本地防雪崩：给**自动重发**用的频率/流量漏斗。
    /// 用户手点发送不走它（`set_active` 的语义见 `wxlike_client_core::avalanche`）。
    pub(super) avalanche: Arc<wxlike_transport_client::avalanche::Avalanche>,
    /// 当前控制面基址的来源（`default`/`saved`/`env`），由引导与 config.set 维护。
    pub(super) server_source: Mutex<String>,
    /// hub/收包泵连接状态（attempts、last_error、last_event_at_ms）。
    pub(super) conn: Mutex<ConnStatus>,
    /// hub 连接是否存活：connect_hub 成功置 true，收包泵断流/切服务器置 false。
    pub(super) hub_alive: AtomicBool,
    /// `platform.file` 句柄令牌表（open→read_chunk→close）+ 对话框授权路径集合。
    /// P0 安全修复：文件读不再接受任意路径字符串，只认句柄 + 允许根白名单。
    pub(super) file_handles: Mutex<FileHandleTable>,
    /// B2：桌面端持有的共享客户端核心会话（`client_core::Session`），
    /// 由 [`app_state::client_core`] 装配并同步登录 token / 后台补发。
    pub(super) client_core: Arc<Mutex<Option<client_core::ClientCoreHandle>>>,
    /// 启动任务只投递一次，避免并发调用 `start_client_core_session` 抢同一把
    /// `client.lock` 导致第二个 Session 打开失败。
    pub(super) client_core_started: AtomicBool,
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
mod local_store;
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
            http: Mutex::new(Http::new(base_url)),
            client: Arc::new(Mutex::new(None)),
            hub_addr: Mutex::new(None),
            seq: AtomicU64::new(1),
            secret: Arc::new(Mutex::new(None)),
            data_dir: Mutex::new(None),
            secret_convs: Mutex::new(std::collections::HashMap::new()),
            secret_ttls: Arc::new(Mutex::new(std::collections::HashMap::new())),
            ttl_purge_started: AtomicBool::new(false),
            local: Arc::new(Mutex::new(None)),
            outbox: Mutex::new(None),
            outbox_pump: std::sync::atomic::AtomicBool::new(false),
            outbox_wake: Arc::new(tokio::sync::Notify::new()),
            pump_generation: Arc::new(AtomicU64::new(0)),
            avalanche: Arc::new(wxlike_transport_client::avalanche::Avalanche::new(
                wxlike_transport_client::avalanche::AvalancheConfig::messages(),
            )),
            server_source: Mutex::new("default".to_string()),
            conn: Mutex::new(ConnStatus::default()),
            hub_alive: AtomicBool::new(false),
            file_handles: Mutex::new(FileHandleTable::new()),
            client_core: Arc::new(Mutex::new(None)),
            client_core_started: AtomicBool::new(false),
        }
    }

    /// 启动引导：按 **本地 SQLite kv `server.base_url` > 环境变量 `WXLIKE_SERVER`
    /// > [`DEFAULT_BASE_URL`]** 的优先级解析控制面基址，并记录来源。
    ///
    /// 本地库尚未打开（登录前）时，这里只在 `messages.db` 已存在的情况下短开一条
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

    pub(crate) fn http(&self) -> MutexGuard<'_, Http> {
        self.http.lock().unwrap_or_else(PoisonError::into_inner)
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

    pub(crate) fn client(&self) -> Result<Client, String> {
        self.client
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or("未连接到服务器".to_string())
    }

    pub(crate) fn send_body(
        &self,
        conv_id: &str,
        to: Vec<String>,
        body: MsgBody,
    ) -> Result<Envelope, String> {
        self.send_body_with_echo(conv_id, to, body, None)
    }

    /// 发送并如实告诉调用方：服务端已收（true 的 `accepted`）还是只落本地
    /// outbox。UI 不能把“排队”显示成“已发送”。
    pub(crate) fn send_body_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        body: MsgBody,
    ) -> Result<(Envelope, bool), String> {
        self.send_body_with_echo_status(conv_id, to, body, None)
    }

    /// `echo` 是**发送方自己已经知道的明文**（只有秘密聊天需要）：
    /// 自己的密文不能用接收方的路径去解——对端是自己，没有会话，必然失败。
    pub(crate) fn send_body_with_echo(
        &self,
        conv_id: &str,
        to: Vec<String>,
        body: MsgBody,
        echo: Option<&str>,
    ) -> Result<Envelope, String> {
        self.send_body_with_echo_status(conv_id, to, body, echo)
            .map(|(env, _)| env)
    }

    /// `Ok((envelope, accepted))`：`accepted=false` 表示已落盘排队、还没到
    /// 服务端。返回值仍是 envelope，重试泵要用同一条。
    pub(crate) fn send_body_with_echo_status(
        &self,
        conv_id: &str,
        to: Vec<String>,
        body: MsgBody,
        echo: Option<&str>,
    ) -> Result<(Envelope, bool), String> {
        // 秘密会话只收密文：明文（文本/图片/转发卡片）进秘密会话，等于把
        // 内容原样交给服务器，UI 上却挂着锁——这是"承诺没兑现"（issue #15）。
        // 控制帧（typing）放行：它本来就不落库、不带内容。
        let allowed_in_secret = matches!(&body, MsgBody::Custom { kind, .. }
            if matches!(kind.as_str(), custom_kind::E2EE_DM | custom_kind::TYPING));
        if !allowed_in_secret && self.conv_is_secret(conv_id)? {
            return Err("这是秘密聊天会话：只能发送加密消息，明文已取消发送".into());
        }
        let client = self.client()?;
        let me = self.user_id()?;
        let env = Envelope::with_body(conv_id, me, to, self.next_seq(), body);
        match wait(client.send(&env)) {
            Ok(()) => {
                self.append_own_echo(&env, echo);
                Ok((env, true))
            }
            // 连接问题不该变成"用户手动重发"：落盘排队，后台泵连上就发
            Err(err) => self
                .queue_for_retry(&env, &err, echo)
                .map(|env| (env, false)),
        }
    }

    /// 自己的消息落本地库（秘密聊天时用发送方已知的明文，不去解密自己的密文）。
    pub(crate) fn append_own_echo(&self, env: &Envelope, echo: Option<&str>) {
        if [env.is_recall(), env.is_typing()]
            .into_iter()
            .any(std::convert::identity)
        {
            return;
        }
        self.local_append(&render_event_with(env, &self.secret, echo));
    }

    /// 发送失败 → 写进 outbox，等后台泵重发。
    ///
    /// `task_id` 用 `msg_id`：重试时把**同一条 envelope** 原样重发，服务端按
    /// `msg_id` 去重，所以重试不会变成两条消息。这也是 `enqueue_with_id`
    /// 存在的原因——同一个 id 重复入队是空操作。
    pub(crate) fn queue_for_retry(
        &self,
        env: &Envelope,
        err: &anyhow::Error,
        echo: Option<&str>,
    ) -> Result<Envelope, String> {
        let Some(outbox) = self.outbox() else {
            // 没打开本地库 = 无处落盘，只能如实报错（总比假装成功好）
            return Err(format!("send: {err:#}"));
        };
        // 秘密消息把明文一起存：重发成功后本地回显才能显示正文，而不是
        // "无法解密"。普通消息保持裸 envelope，老队列项照样能读。
        let payload = match echo {
            Some(text) => serde_json::json!({ "env": env, "echo": text }),
            None => serde_json::to_value(env).map_err(|e| format!("outbox encode: {e}"))?,
        };
        outbox
            .enqueue_with_id(
                &hex_str(&env.msg_id),
                &env.conv_id,
                "envelope",
                &payload,
                wxlike_core::types::now_ms() as i64,
            )
            .map_err(|e| format!("outbox: {e:#}"))?;
        self.wake_outbox_pump();
        Ok(env.clone())
    }

    /// 立即唤醒重发泵（入队/手动重试/重连后调用；泵未启动时是空操作）。
    pub(crate) fn wake_outbox_pump(&self) {
        self.outbox_wake.notify_one();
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

    pub(crate) fn outbox(&self) -> Option<Arc<wxlike_client_core::outbox_kernel::Outbox>> {
        self.outbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 本地库槽位（core 桥与备份导入共用同一把锁）。
    pub(crate) fn local_arc(&self) -> Arc<Mutex<Option<LocalStore>>> {
        self.local.clone()
    }

    /// 备份导入前关闭本地库与发送队列：整文件替换必须先让两条连接放手。
    pub(crate) fn close_local(&self) {
        *self.outbox.lock().unwrap_or_else(PoisonError::into_inner) = None;
        *self.local.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Event payload with the local secret account applied (sealed messages
    /// come out as cleartext for the UI, or as a marked failure).
    pub(crate) fn render_event(&self, env: &Envelope) -> serde_json::Value {
        render_event_with(env, &self.secret, None)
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
