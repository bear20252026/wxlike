//! 客户端生命周期：构造、注册/登录、会话信息、登出与直聊 id。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。

use super::*;

#[uniffi::export]
impl WxlikeClient {
    /// 建一个客户端：`base` 是服务端 HTTP 地址，`db_path` 是应用私有目录里的一个文件。
    ///
    /// 构造器是**可失败**的：库打不开必须让调用方看见。（用 constructor 而不是
    /// 顶层工厂函数，还有一层现实原因：`uniffi-bindgen-dart` 0.2.0 生成的
    /// "返回对象的顶层函数"少了 handle→对象的提升，Dart 侧编不过。）
    #[uniffi::constructor]
    pub fn new(base: String, db_path: String) -> Result<Arc<Self>, WxlikeError> {
        let path = PathBuf::from(&db_path);
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| {
                    WxlikeError::unexpected(format!("create {}: {e}", dir.display()))
                })?;
            }
        }
        let outbox = Outbox::open(Some(db_path.as_str()))
            .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
        let cache = Cache::open(&path)?;
        let cached_token = cache.meta("token")?;
        let token = match cached_token.as_deref() {
            Some(token) if usable_token(token) => cached_token,
            // 存量的坏 token（空、或带 CR/LF）留在库里只会每次启动都撞同一条拒绝
            // 路径，直接删掉：带着它发请求是风险，留着它是噪声。
            Some(_) => {
                cache.set_meta("token", "")?;
                None
            }
            None => None,
        };
        let my_id = cache.meta("user_id")?.unwrap_or_default();

        let (wake_tx, wake_rx) = std::sync::mpsc::channel();
        let client = Arc::new(WxlikeClient {
            base,
            token: Mutex::new(token),
            my_id: Mutex::new(my_id),
            online: AtomicBool::new(false),
            stop: Arc::new(AtomicBool::new(false)),
            wake: Mutex::new(wake_tx),
            send_lock: Mutex::new(()),
            pump_error: Mutex::new(String::new()),
            // 移动端是"用户自己的客户端"：会话边界由服务端的鉴权与成员判定给，
            // 本地这层只关掉破坏性命令（撤回/踢人留给桌面端与后台）。
            policy: Policy::new(["*"], true, false),
            outbox,
            cache,
        });
        spawn_pump(Arc::downgrade(&client), client.stop.clone(), wake_rx);
        Ok(client)
    }

    // ---------------------------------------------------------------- 凭据

    /// 注册新账号并直接带着 token。
    pub fn register(&self, name: String, password: String) -> Result<SessionInfo, WxlikeError> {
        self.credentials(&name, &password, false)
    }

    /// 登录。token 落本地库，下次 `create_client` 直接恢复。
    pub fn login(&self, name: String, password: String) -> Result<SessionInfo, WxlikeError> {
        self.credentials(&name, &password, true)
    }

    /// 当前凭据状态（不联网）。启动时用 `signed_in` 决定进登录屏还是会话列表。
    pub fn session(&self) -> SessionInfo {
        SessionInfo {
            user_id: self.my_id(),
            server: self.base.clone(),
            signed_in: self.token().is_some(),
        }
    }

    /// 只读导出当前内存中的登录 token（不联网）；未登录返回 `None`。
    ///
    /// 0.6.0 Task 5 会话持久化：壳侧在登录成功后取该 token，经 AndroidKeyStore
    /// AES-GCM 加密落盘；冷启动解密后由壳侧经 `CoreHandle.set_token` 注入通用通道。
    /// 本方法不改变核心内部凭据生命周期，也不把 token 写入日志。
    pub fn session_token(&self) -> Option<String> {
        self.token()
    }

    /// 只读导出当前登录会话的 refresh_token（不联网）；未登录或服务端未签发时返回 `None`。
    ///
    /// 0.6.1 登录永久持久化：短信/密码登录成功后，壳侧经本访问器取 refresh_token，
    /// 与 access token 一并经 AndroidKeyStore AES-GCM 加密落盘；access 过期（401/EXPIRED）
    /// 时由壳侧 SessionRefreshCoordinator 用它调 `/api/auth/refresh` 静默续期。
    /// 本方法不打印 token，也不改变核心凭据生命周期；轮换后的新 refresh 由服务端回包、
    /// 壳侧整体覆盖落盘，Rust 侧 meta 仅保存登录首跳那份。
    pub fn session_refresh_token(&self) -> Option<String> {
        self.cache.meta("refresh_token").ok().flatten()
    }

    /// 只读导出登录首跳 access token 的过期时间（毫秒时间戳，不联网）；未登录/服务端未回传返回 `None`。
    ///
    /// 登录永久持久化 follow-up：短信 verify / QR 兑换回包带 `expires_at`（毫秒），Rust 捕获进
    /// cache meta；壳侧登录成功后经本访问器取出并随凭证加密落盘，冷启动据此判断是否先静默刷新。
    /// 密码 `/api/login` 的 auth_reply 当前不回 `expires_at`，故可能为 `None`（壳侧改由运行期 401 兜底）。
    /// 本方法不改变核心凭据生命周期；刷新轮换后的新过期时间由壳侧刷新回包覆盖落盘。
    pub fn session_expires_at(&self) -> Option<i64> {
        self.cache
            .meta("expires_at")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<i64>().ok())
    }

    /// 退出登录：清凭据，**也清本地消息与队列**。
    pub fn logout(&self) -> Result<(), WxlikeError> {
        self.set_online(false);
        self.cache.wipe()?;
        // 队列里没发出去的消息属于上一个人，不能留给下一个登录者
        let stuck: Vec<String> = self
            .scan_pending()?
            .into_iter()
            .map(|t| t.task_id)
            .chain(self.failed_tasks()?.into_iter().map(|t| t.task_id))
            .collect();
        for task_id in stuck {
            self.outbox
                .remove(&task_id)
                .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
        }
        self.outbox
            .purge_sent(i64::MAX)
            .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
        self.set_token(None);
        self.set_my_id("")?;
        Ok(())
    }

    // ---------------------------------------------------------------- 好友 / 资料

    /// 和某个 user_id 的直聊会话 id。协议算法在 `wxlike_client`，移动端不要自己拼。
    pub fn direct_conv_id(&self, other_user_id: String) -> String {
        wxlike_client::direct_conv_id(&self.my_id(), &other_user_id)
    }
}
