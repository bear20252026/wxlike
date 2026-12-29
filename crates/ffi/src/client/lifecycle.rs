//! 客户端生命周期：构造、注册/登录、会话信息、登出与直聊 id。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。

use super::panic_guard::{catch_or, catch_result};
use super::*;
use wxlike_client_core::refresh_kernel::SessionMutation;

/// 一次性清理旧版本写入未加密 SQLite 的凭证明文（issue #514 P0-2）。
///
/// 旧版 `cache.set_meta("token" / "refresh_token" / "expires_at")` 把最高敏凭证
/// 明文落进 meta 表。新版凭证只存进程内存；这里在客户端构造时对存量库删除遗留行，
/// 并 `VACUUM` 重建文件，确保已删除明文不从空闲页 / WAL 残留。没有遗留行时直接
/// 跳过，避免每次启动都付 VACUUM 代价。
fn cleanup_legacy_credentials(db_path: &std::path::Path) -> Result<(), WxlikeError> {
    let conn = rusqlite::Connection::open(db_path)
        .map_err(|e| WxlikeError::unexpected(format!("open db for credential cleanup: {e}")))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| WxlikeError::unexpected(format!("cleanup busy_timeout: {e}")))?;
    // 全新库可能还没有 meta 表：先查 sqlite_master 显式判定，缺失即安全跳过；
    // 其它 DB 错误（IO/损坏/锁定）必须上抛，不能用 unwrap_or(0) 静默跳过清理。
    let meta_exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta')",
            rusqlite::params![],
            |row| row.get(0),
        )
        .map_err(|e| {
            WxlikeError::unexpected(format!("check meta table for credential cleanup: {e}"))
        })?;
    if !meta_exists {
        return Ok(());
    }
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM meta WHERE key IN (?1, ?2, ?3)",
            rusqlite::params!["token", "refresh_token", "expires_at"],
            |row| row.get(0),
        )
        .map_err(|e| WxlikeError::unexpected(format!("count legacy credential meta: {e}")))?;
    if count == 0 {
        return Ok(());
    }
    conn.execute(
        "DELETE FROM meta WHERE key IN (?1, ?2, ?3)",
        rusqlite::params!["token", "refresh_token", "expires_at"],
    )
    .map_err(|e| WxlikeError::unexpected(format!("delete legacy credential meta: {e}")))?;
    // 先把 WAL 帧截断回主库，再 VACUUM 重建文件抹掉空闲页，最后再截断一次 WAL，
    // 确保已删明文不残留在 -wal / 空闲页（issue #653 问题3）。checkpoint/VACUUM 错误上抛。
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .map_err(|e| {
            WxlikeError::unexpected(format!("wal checkpoint after credential cleanup: {e}"))
        })?;
    // VACUUM 重建数据库文件，把已删除行占用的页抹掉，明文不会留在文件空闲页里。
    conn.execute_batch("VACUUM")
        .map_err(|e| WxlikeError::unexpected(format!("vacuum after credential cleanup: {e}")))?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .map_err(|e| WxlikeError::unexpected(format!("wal checkpoint after vacuum: {e}")))?;
    Ok(())
}

/// 带 OS 密钥端口构造客户端（Android Keystore / iOS Keychain 回调）。
///
/// 与默认构造器相比，登录/续期/登出会自动经 [`crate::secrets::SecretStore`] 持久化/清理
/// `session.credentials.v1`；冷启动用 [`WxlikeClient::restore_session`] 恢复。
#[uniffi::export]
pub fn new_wxlike_client_with_secrets(
    base: String,
    db_path: String,
    secret_store: Box<dyn crate::secrets::SecretStore>,
) -> Result<Arc<WxlikeClient>, WxlikeError> {
    catch_result(|| {
        let store: Arc<dyn crate::secrets::SecretStore> = Arc::from(secret_store);
        let secrets: Arc<dyn wxlike_client_core::ports::Secrets> =
            Arc::new(crate::secrets::CallbackSecrets::new(store));
        WxlikeClient::build(base, db_path, Some(secrets))
    })
}

impl WxlikeClient {
    /// 构造内部入口：`session_secrets` 为 `Some` 时由 Rust 会话状态机自动读写
    /// OS 密钥端口（Keystore/Keychain 回调）；`None` 保持旧壳手工注入模式。
    pub(super) fn build(
        base: String,
        db_path: String,
        session_secrets: Option<Arc<dyn wxlike_client_core::ports::Secrets>>,
    ) -> Result<Arc<Self>, WxlikeError> {
        let path = PathBuf::from(&db_path);
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| {
                    WxlikeError::unexpected(format!("create {}: {e}", dir.display()))
                })?;
            }
        }
        // issue #514 P0-2：旧版本把 token/refresh_token/expires_at 明文写进 meta 表。
        // 新版凭证只留进程内存；构造时先于 Outbox/Cache 长连接对存量库清一次遗留键并
        // VACUUM 压实（清理连接自开自关，避免与其它连接并发 VACUUM），老用户升级后明文
        // 不会继续躺在磁盘空闲页里。全新库无 meta 表时函数安全跳过。
        cleanup_legacy_credentials(&path)?;
        let outbox = Outbox::open(Some(db_path.as_str()))
            .map_err(|e| WxlikeError::unexpected(e.to_string()))?;
        let cache = Arc::new(Cache::open(&path)?);
        let my_id = cache.meta("user_id")?.unwrap_or_default();

        let (wake_tx, wake_rx) = std::sync::mpsc::channel();
        let client = Arc::new(WxlikeClient {
            base,
            token: Mutex::new(None),
            refresh_token: Mutex::new(None),
            expires_at_ms: Mutex::new(None),
            my_id: Mutex::new(my_id),
            online: AtomicBool::new(false),
            stop: Arc::new(AtomicBool::new(false)),
            wake: Mutex::new(wake_tx),
            send_sessions: RwLock::new(()),
            send_flights: Mutex::new(HashMap::new()),
            pump_error: Mutex::new(String::new()),
            // 移动端是"用户自己的客户端"：会话边界由服务端的鉴权与成员判定给，
            // 本地这层只关掉破坏性命令（撤回/踢人留给桌面端与后台）。
            policy: Policy::new(["*"], true, false),
            outbox,
            avalanche: Avalanche::new(AvalancheConfig::messages()),
            cache,
            sinks: Arc::new(crate::events::Sinks::default()),
            realtime: Mutex::new(None),
            refresh: session_refresh::RefreshFlight::new(),
            session_secrets,
            session_persistence_error: Mutex::new(None),
        });
        spawn_pump(Arc::downgrade(&client), client.stop.clone(), wake_rx);
        Ok(client)
    }
}

#[uniffi::export]
impl WxlikeClient {
    /// 建一个客户端：`base` 是服务端 HTTP 地址，`db_path` 是应用私有目录里的一个文件。
    ///
    /// 构造器是**可失败**的：库打不开必须让调用方看见。（用 constructor 而不是
    /// 顶层工厂函数；Kotlin/Swift 官方绑定对顶层对象的提升行为一致。）
    #[uniffi::constructor]
    pub fn new(base: String, db_path: String) -> Result<Arc<Self>, WxlikeError> {
        catch_result(|| Self::build(base, db_path, None))
    }

    // ---------------------------------------------------------------- 凭据

    /// 注册新账号并直接带着 token。
    pub fn register(&self, name: String, password: String) -> Result<SessionInfo, WxlikeError> {
        catch_result(|| self.credentials(&name, &password, false))
    }

    /// 登录。token 只留进程内存槽，由原生壳 OS 安全存储（Android Keystore / iOS Keychain）加密落盘；
    /// 下次冷启动由壳经 `set_session_credentials` 注入恢复，不写 SQLite。
    pub fn login(&self, name: String, password: String) -> Result<SessionInfo, WxlikeError> {
        catch_result(|| self.credentials(&name, &password, true))
    }

    /// 当前凭据状态（不联网）。启动时用 `signed_in` 决定进登录屏还是会话列表。
    pub fn session(&self) -> SessionInfo {
        // 无 Result 方法：panic 时返回未登录安全默认值（保留配置的 server），
        // 绝不把 panic 穿过 FFI 边界。
        let fallback = SessionInfo {
            user_id: String::new(),
            server: self.base.clone(),
            signed_in: false,
        };
        catch_or(
            || SessionInfo {
                user_id: self.my_id(),
                server: self.base.clone(),
                signed_in: self.token().is_some(),
            },
            fallback,
        )
    }

    /// 只读导出当前内存中的登录 token（不联网）；未登录返回 `None`。
    ///
    /// 0.6.0 Task 5 会话持久化：壳侧在登录成功后取该 token，经 AndroidKeyStore
    /// AES-GCM 加密落盘；冷启动解密后由壳侧经 `WxlikeClient.set_token` 注入类型化
    /// 业务通道（Batch C 起 Android 不再启动 CoreHandle 第二内核）。
    /// 本方法不改变核心内部凭据生命周期，也不把 token 写入日志。
    pub fn session_token(&self) -> Option<String> {
        // 无 Result 方法：panic 时降级为 None（壳侧按未登录处理）。
        catch_or(|| self.token(), None)
    }

    /// 壳侧注入 access token（AndroidKeyStore 解密恢复 / 运行期静默续期成功后调用）。
    ///
    /// 仅写进程内内存槽（`WxlikeClient` 的 `token: Mutex<Option<String>>`），
    /// **绝不写 SQLite**（issue #514 P0-1/P0-2）；此后 `http()` 构造的每个请求都带
    /// `Authorization: Bearer <token>`。空串/纯空白/含 CR/LF 一律拒绝；清空 token 请用
    /// [`WxlikeClient::clear_token`]。
    pub fn set_token(&self, token: String) -> Result<(), WxlikeError> {
        catch_result(|| {
            if !usable_token(&token) {
                return Err(WxlikeError::invalid(
                    "token 为空/纯空白或含 CR/LF，拒绝注入（仅内存、不落盘）",
                ));
            }
            // 统一状态机：epoch+1 并中止在途 refresh，防止旧 leader 用旧 epoch 回写覆盖新票。
            // 既有语义：set_token 仅覆盖 access，不动 refresh/expires/my_id/online。
            self.commit_session_change(SessionMutation::InjectAccess { access: token })?;
            Ok(())
        })
    }

    /// 冷启动从壳侧加密存储（AndroidKeyStore）恢复**完整会话凭证**：
    /// access + refresh + access 过期时间。
    ///
    /// 与 [`WxlikeClient::set_token`]（只写 access 槽）不同，本方法一次写齐
    /// access/refresh/expires 三个进程内内存槽，使冷启动 access 已过期时
    /// [`WxlikeClient::refresh_session`] 真正持有可用 refresh_token（旧路径只注入
    /// access，FFI 内存没有 refresh，冷启动过期刷新必然缺票失败）。
    ///
    /// 语义：
    /// - 仅写进程内存，**绝不写 SQLite**（凭证只由壳侧加密落盘）；
    /// - **不置在线**、不动 my_id：在线状态由后续 connect/业务请求决定；
    /// - 经统一会话状态机提交：epoch+1、中止在途 refresh，防止旧 leader 回写覆盖；
    /// - `refresh_token` / `expires_at_ms` 可为 `None`（旧密文 v1 无 refresh、
    ///   服务端未回传过期时间），此时只恢复 access，运行期 401 仍可由壳侧重试兜底。
    ///
    /// access/refresh 为空/纯空白或含 CR/LF 时拒绝，避免请求头注入。
    pub fn set_session_credentials(
        &self,
        access_token: String,
        refresh_token: Option<String>,
        expires_at_ms: Option<i64>,
    ) -> Result<(), WxlikeError> {
        catch_result(|| {
            if !usable_token(&access_token) {
                return Err(WxlikeError::invalid(
                    "access token 为空/纯空白或含 CR/LF，拒绝注入（仅内存、不落盘）",
                ));
            }
            if let Some(refresh) = &refresh_token {
                if !usable_token(refresh) {
                    return Err(WxlikeError::invalid(
                        "refresh token 为空/纯空白或含 CR/LF，拒绝注入（仅内存、不落盘）",
                    ));
                }
            }
            self.commit_session_change(SessionMutation::InjectRestored {
                access: access_token,
                refresh: refresh_token,
                expires_at_ms,
            })?;
            Ok(())
        })
    }

    /// 清除进程内 access token（退出登录 / 续期被拒降级时调用）；**不落盘**。
    /// 此后业务请求不再带 Authorization 头。
    pub fn clear_token(&self) -> Result<(), WxlikeError> {
        catch_result(|| {
            // 与登出同口径：epoch+1、中止在途 refresh、清 access/refresh/expires 并置离线；
            // my_id 按既有契约审慎保留（session() 仍以 token 是否存在判定 signed_in）。
            self.commit_session_change(SessionMutation::ClearAccess)?;
            Ok(())
        })
    }

    /// 只读导出当前登录会话的 refresh_token（不联网）；未登录或服务端未签发时返回 `None`。
    ///
    /// 0.6.1 登录永久持久化：短信/密码登录成功后，壳侧经本访问器取 refresh_token，
    /// 与 access token 一并经 AndroidKeyStore AES-GCM 加密落盘；access 过期（401/EXPIRED）
    /// 时由壳侧经 [`WxlikeClient::refresh_session`] 调权威端点 `/api/sessions/refresh`
    /// 静默续期（单飞/轮换状态机在 `client-core::refresh_kernel`）。
    /// issue #514 P0-2：refresh_token 只存 Rust 进程内存字段，不再写 SQLite meta；
    /// 本方法不打印 token，也不改变核心凭据生命周期。
    pub fn session_refresh_token(&self) -> Option<String> {
        // 无 Result 方法：panic 时降级为 None（不静默续期，壳侧走重新登录）。
        catch_or(
            || {
                self.refresh_token
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            },
            None,
        )
    }

    /// 只读导出登录首跳 access token 的过期时间（毫秒时间戳，不联网）；未登录/未回传返回 `None`。
    /// issue #514 P0-2：过期时间只存进程内存字段，不再写 SQLite meta；密码登录不回该字段时为 `None`。
    pub fn session_expires_at(&self) -> Option<i64> {
        // 无 Result 方法：panic 时降级为 None（视为未知过期时间）。
        catch_or(
            || {
                *self
                    .expires_at_ms
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
            },
            None,
        )
    }

    /// 退出登录：停实时连接、清凭据，**也清本地消息与整个发件箱**。
    pub fn logout(&self) -> Result<(), WxlikeError> {
        catch_result(|| {
            // 先停实时长连接：否则旧账号 WS 仍在收消息并回调写本地缓存。
            self.stop_realtime();
            // 统一状态机：refresh.gate 临界区内原子完成 epoch+1、中止在途 refresh、
            // 清 access/refresh/expires/my_id、cache.wipe、outbox.clear_all 与 user_id meta 收尾，
            // 与 Login/set_token/clear_token 及 leader 写回 apply_refresh_outcome 互斥。
            // 旧 leader 要么在锁内看到新 epoch / 失配 id 丢弃写回，要么在锁外写完后被这里清空，杜绝登出复活。
            self.commit_session_change(SessionMutation::Logout)?;
            Ok(())
        })
    }

    // ---------------------------------------------------------------- 好友 / 资料

    /// 和某个 user_id 的直聊会话 id。协议算法在 `wxlike_client`，移动端不要自己拼。
    pub fn direct_conv_id(&self, other_user_id: String) -> String {
        // 无 Result 方法：panic 时降级为空串（不伪造会话 id，壳侧按无效会话处理）。
        catch_or(
            || wxlike_client::direct_conv_id(&self.my_id(), &other_user_id),
            String::new(),
        )
    }
}

#[cfg(test)]
mod issue514_p0_regression {
    //! issue #514 P0-1 / P0-2 的真实回归测试。
    //!
    //! - P0-1：构造**真实 `WxlikeClient`**（真实 `wxlike_client::Http` 传输栈 + 本机回环
    //!   TCP 服务），先持旧 token，再 `set_token(新)`，发真实业务请求，断言请求头是新票；
    //!   `clear_token` 后真实请求不再带 Authorization。不使用 mock lambda 自证。
    //! - P0-2：用 rusqlite **真实打开** `db_path`，断言 meta 表无 token/refresh_token/
    //!   expires_at 行，并把 db/wal/shm 整个文件按字节扫描，扫不到明文凭证。

    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const LOGIN_BODY: &str = r#"{
        "user_id": "alice",
        "name": "alice",
        "token": "access-secret-xyz-123",
        "refresh_token": "refresh-secret-abc-456",
        "expires_at": 1893456000000
    }"#;

    #[derive(Clone, Debug)]
    struct RecordedRequest {
        path: String,
        headers: Vec<(String, String)>,
    }

    impl RecordedRequest {
        fn header(&self, name: &str) -> Option<&str> {
            let name = name.to_ascii_lowercase();
            self.headers
                .iter()
                .find(|(k, _)| k == &name)
                .map(|(_, v)| v.as_str())
        }
    }

    /// 本机回环真实 HTTP 服务：记录请求行/头，对所有请求回固定 200 JSON。
    struct RecordingServer {
        addr: std::net::SocketAddr,
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
        stop: Arc<AtomicBool>,
    }

    impl RecordingServer {
        fn start(body: &'static str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind 回环端口");
            let addr = listener.local_addr().expect("local addr");
            listener.set_nonblocking(true).expect("nonblocking");
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let (req_thread, stop_thread) = (requests.clone(), stop.clone());
            std::thread::Builder::new()
                .name("ffi-issue514-test-http".to_string())
                .spawn(move || {
                    while !stop_thread.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                let _ = stream.set_nonblocking(false);
                                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                                let mut buf = Vec::new();
                                let mut chunk = [0u8; 4096];
                                let mut header_end = None;
                                while header_end.is_none() {
                                    match stream.read(&mut chunk) {
                                        Ok(0) => break,
                                        Ok(n) => {
                                            buf.extend_from_slice(&chunk[..n]);
                                            if let Some(pos) =
                                                buf.windows(4).position(|w| w == b"\r\n\r\n")
                                            {
                                                header_end = Some(pos + 4);
                                            }
                                        }
                                        Err(_) => break,
                                    }
                                }
                                let text = String::from_utf8_lossy(&buf);
                                let mut lines = text.lines();
                                let request_line = lines.next().unwrap_or("");
                                let mut parts = request_line.split_whitespace();
                                let method = parts.next().unwrap_or("");
                                let path = parts.next().unwrap_or("").to_string();
                                let mut headers = Vec::new();
                                for line in lines {
                                    if let Some((k, v)) = line.split_once(':') {
                                        headers.push((
                                            k.trim().to_ascii_lowercase(),
                                            v.trim().to_string(),
                                        ));
                                    }
                                }
                                if !method.is_empty() && !path.is_empty() {
                                    req_thread
                                        .lock()
                                        .expect("req lock")
                                        .push(RecordedRequest { path, headers });
                                }
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                                     Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                                    body.len(),
                                    body
                                );
                                let _ = stream.write_all(resp.as_bytes());
                            }
                            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            Err(_) => break,
                        }
                    }
                })
                .expect("spawn http server");
            Self {
                addr,
                requests,
                stop,
            }
        }

        fn url(&self) -> String {
            format!("http://{}", self.addr)
        }

        fn requests(&self) -> Vec<RecordedRequest> {
            self.requests.lock().expect("req lock").clone()
        }
    }

    impl Drop for RecordingServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // 唤醒阻塞在 accept 上的线程（非阻塞模式下其实不需要，保险起见连一次）。
            let _ = TcpStream::connect(self.addr);
        }
    }

    fn scan_file_for_secret(dir: &std::path::Path, file_name: &str, secret: &str) {
        let path = dir.join(file_name);
        if !path.exists() {
            return;
        }
        let bytes = std::fs::read(&path).expect("read db file bytes");
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !text.contains(secret),
            "{file_name} 字节扫描仍命中明文凭证 {secret}"
        );
    }

    /// P0-1：真实 WxlikeClient + 真实 HTTP 栈，set_token 后业务请求必须带新票。
    #[test]
    fn p0_1_set_token_feeds_real_business_request_authorization_header() {
        let server = RecordingServer::start(LOGIN_BODY);
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("p01.db");
        let client = WxlikeClient::new(server.url(), db.display().to_string()).expect("new client");

        // 先持一枚过期/旧 token（模拟冷启动从 KeyStore 恢复的旧票）。
        client
            .set_token("old-expired-token".to_string())
            .expect("set old");
        // 壳侧双通道注入的 WxlikeCore 一路：注入新 token。
        client
            .set_token("new-fresh-token".to_string())
            .expect("set new");

        // 发一条真实业务请求（profile → GET /api/profile/alice，走真实 Http 传输栈）。
        let profile = client
            .profile("alice".to_string())
            .expect("真实业务请求 profile 应成功");
        assert_eq!(profile.user_id, "alice");

        let reqs = server.requests();
        let profile_req = reqs
            .iter()
            .find(|r| r.path == "/api/profile/alice")
            .expect("应真实发出 GET /api/profile/alice");
        assert_eq!(
            profile_req.header("authorization"),
            Some("Bearer new-fresh-token"),
            "请求头必须是注入的新 token"
        );
        assert!(
            profile_req
                .header("authorization")
                .map(|h| !h.contains("old-expired-token"))
                .unwrap_or(true),
            "请求头不得残留旧 token"
        );

        // clear_token 后，经真实 HTTP 传输再发一次，不应再带 Authorization。
        client.clear_token().expect("clear");
        assert_eq!(client.session_token(), None);
        client
            .profile("alice".to_string())
            .expect("clear 后请求仍应到达假服务");
        let reqs_after = server.requests();
        let last_profile = reqs_after
            .iter()
            .rev()
            .find(|r| r.path == "/api/profile/alice")
            .expect("clear 后应发出 GET /api/profile/alice");
        assert!(
            last_profile.header("authorization").is_none(),
            "clear_token 后真实请求不得再带 Authorization 头"
        );
    }

    /// P0-2（存量清理）：旧版本写入 meta 的明文凭证，构造新客户端时必须被删除，
    /// 且 VACUUM 后整个 db 文件字节扫描不到明文。
    #[test]
    fn p0_2_legacy_credential_meta_rows_purged_on_open_and_bytes_absent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("legacy.db");

        // 用 rusqlite 真实模拟旧版本：建 meta 表并写入三行明文凭证。
        {
            let conn = rusqlite::Connection::open(&db).expect("open legacy db");
            conn.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
                .expect("create meta");
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                rusqlite::params!["token", "legacy-access-secret-aaa"],
            )
            .expect("insert token");
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                rusqlite::params!["refresh_token", "legacy-refresh-secret-bbb"],
            )
            .expect("insert refresh");
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                rusqlite::params!["expires_at", "1893456000000"],
            )
            .expect("insert expires");
        }

        let server = RecordingServer::start(LOGIN_BODY);
        let client = WxlikeClient::new(server.url(), db.display().to_string())
            .expect("new client 应在打开时清理存量凭证");
        drop(client);

        // 真用 rusqlite 重新打开 db_path 断言行已不存在（不是 mock）。
        let conn = rusqlite::Connection::open(&db).expect("reopen db for assertion");
        for key in ["token", "refresh_token", "expires_at"] {
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM meta WHERE key = ?1",
                    rusqlite::params![key],
                    |row| row.get(0),
                )
                .expect("count meta");
            assert_eq!(n, 0, "遗留 meta 键 {key} 必须被删除");
        }
        drop(conn);

        // 整个 db 文件（含 WAL/SHM）按字节扫描，明文不得残留。
        scan_file_for_secret(dir.path(), "legacy.db", "legacy-access-secret-aaa");
        scan_file_for_secret(dir.path(), "legacy.db", "legacy-refresh-secret-bbb");
        scan_file_for_secret(dir.path(), "legacy.db-wal", "legacy-access-secret-aaa");
        scan_file_for_secret(dir.path(), "legacy.db-wal", "legacy-refresh-secret-bbb");
        scan_file_for_secret(dir.path(), "legacy.db-shm", "legacy-access-secret-aaa");
        scan_file_for_secret(dir.path(), "legacy.db-shm", "legacy-refresh-secret-bbb");
    }

    /// issue #653 问题3：cleanup_legacy_credentials 删行后必须 checkpoint(TRUNCATE)
    /// + VACUUM，WAL 被截断为 0 且 db/wal 字节扫描不到明文凭证。
    #[test]
    fn cleanup_truncates_wal_and_purges_credential_bytes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("wal-clean.db");
        {
            let conn = rusqlite::Connection::open(&db).expect("open legacy db");
            conn.execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
            )
            .expect("setup wal + meta");
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                rusqlite::params!["token", "wal-secret-653-abc"],
            )
            .expect("insert token");
            conn.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)",
                rusqlite::params!["refresh_token", "wal-refresh-653-def"],
            )
            .expect("insert refresh");
        }

        cleanup_legacy_credentials(&db).expect("cleanup must succeed");

        let wal = dir.path().join("wal-clean.db-wal");
        if wal.exists() {
            assert_eq!(
                std::fs::metadata(&wal).expect("wal metadata").len(),
                0,
                "cleanup 后 WAL 必须被 checkpoint(TRUNCATE) 截断为 0"
            );
        }
        scan_file_for_secret(dir.path(), "wal-clean.db", "wal-secret-653-abc");
        scan_file_for_secret(dir.path(), "wal-clean.db", "wal-refresh-653-def");
        scan_file_for_secret(dir.path(), "wal-clean.db-wal", "wal-secret-653-abc");
        scan_file_for_secret(dir.path(), "wal-clean.db-wal", "wal-refresh-653-def");
    }

    /// P0-2（新写入）：登录成功后凭证只在内存字段，meta 表无凭证行，db 字节扫描无明文。
    #[test]
    fn p0_2_login_credentials_remain_in_memory_and_never_persist() {
        let server = RecordingServer::start(LOGIN_BODY);
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("fresh.db");
        let client = WxlikeClient::new(server.url(), db.display().to_string()).expect("new client");

        let session = client
            .login("alice".to_string(), "pw".to_string())
            .expect("login");
        assert!(session.signed_in);

        // 凭证仍可经内存访问器读到（壳侧取走加密落 KeyStore）。
        assert_eq!(
            client.session_token().as_deref(),
            Some("access-secret-xyz-123")
        );
        assert_eq!(
            client.session_refresh_token().as_deref(),
            Some("refresh-secret-abc-456")
        );
        assert_eq!(client.session_expires_at(), Some(1893456000000));
        drop(client);

        let conn = rusqlite::Connection::open(&db).expect("reopen db");
        for key in ["token", "refresh_token", "expires_at"] {
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM meta WHERE key = ?1",
                    rusqlite::params![key],
                    |row| row.get(0),
                )
                .expect("count meta");
            assert_eq!(n, 0, "登录后 meta 表不得写入 {key}");
        }
        drop(conn);

        scan_file_for_secret(dir.path(), "fresh.db", "access-secret-xyz-123");
        scan_file_for_secret(dir.path(), "fresh.db", "refresh-secret-abc-456");
        scan_file_for_secret(dir.path(), "fresh.db-wal", "access-secret-xyz-123");
        scan_file_for_secret(dir.path(), "fresh.db-wal", "refresh-secret-abc-456");
        scan_file_for_secret(dir.path(), "fresh.db-shm", "access-secret-xyz-123");
        scan_file_for_secret(dir.path(), "fresh.db-shm", "refresh-secret-abc-456");
    }
}
