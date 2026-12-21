//! issue #653 问题6：FFI 薄适配集成测试。
//!
//! 纯状态机（单飞/leader 所有权/epoch 围栏/guard id 围栏）已迁移到
//! `wxlike_client_core::refresh_kernel` 的单测；本模块只保留需要真实
//! `WxlikeClient` 内存槽、SQLite、回环 HTTP 与线程/Condvar 等待的薄集成测试，
//! 不重复内核状态机断言。
use super::*;

fn new_client(tag: &str) -> (tempfile::TempDir, Arc<WxlikeClient>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join(format!("{tag}.db"));
    // 不发真实 HTTP：构造器只做本地清理/打开库与启动补发线程（online=false 不发请求）。
    let client = WxlikeClient::new("http://127.0.0.1:1".to_string(), db.display().to_string())
        .expect("new client");
    (dir, client)
}

fn leader_id(flight: &RefreshFlight, now_ms: i64) -> u64 {
    match flight.begin(now_ms) {
        RefreshTicket::Leader(id) => id,
        other => panic!("期望 Leader 票，实际 {other:?}"),
    }
}

#[test]
fn stale_leader_outcome_cannot_overwrite_or_clear_new_session() {
    let (_dir, client) = new_client("stale");
    // 模拟当前所有权属于 Leader(2)：先入场 id1，回收后第二轮成为 owner=2。
    let first = client.refresh.begin(1_000);
    assert!(matches!(first, RefreshTicket::Leader(1)));
    client
        .refresh
        .kernel()
        .abort_active(RefreshOutcome::Unavailable {
            reason: "takeover".to_string(),
        });
    let second = client.refresh.begin(2_000);
    assert!(matches!(second, RefreshTicket::Leader(2)));

    client.set_token_memory(Some("new-access-2".to_string()));
    client.set_refresh_token_memory(Some("new-refresh-2".to_string()));
    client.set_expires_at_memory(Some(9_999));
    let epoch = client.session_epoch();

    // 旧 Leader(1) 带回 Refreshed（试图覆写）。
    let refreshed = RefreshOutcome::Refreshed {
        access_token: "old-access-1".to_string(),
        refresh_token: "old-refresh-1".to_string(),
        expires_at_ms: 1,
    };
    let result = client.apply_refresh_outcome(1, refreshed, epoch);
    assert!(
        !result.refreshed,
        "过期 leader 的 Refreshed 必须被 id 围栏拒绝"
    );
    assert_eq!(client.token().as_deref(), Some("new-access-2"));
    assert_eq!(
        client.session_refresh_token().as_deref(),
        Some("new-refresh-2")
    );
    assert_eq!(client.session_expires_at(), Some(9_999));

    // 旧 Leader(1) 带回 Failed（试图清空新会话）。
    let failed = RefreshOutcome::Failed {
        reason: "invalid".to_string(),
    };
    let result = client.apply_refresh_outcome(1, failed, epoch);
    assert!(
        !result.logout_required,
        "过期 leader 的 Failed 不得触发清会话"
    );
    assert_eq!(client.token().as_deref(), Some("new-access-2"));
    assert_eq!(
        client.session_refresh_token().as_deref(),
        Some("new-refresh-2")
    );
}

#[test]
fn epoch_advance_rejects_late_leader_writeback() {
    let (_dir, client) = new_client("epoch");
    let epoch = client.session_epoch();

    // logout 持同一 gate 推进 epoch、中止续期并清空内存。
    {
        let _g = client.refresh.gate_lock();
        client.refresh.kernel().advance_epoch();
        client.refresh.abort_active_locked("已登出，续期中止");
        client.set_token_memory(None);
        client.set_refresh_token_memory(None);
        client.set_expires_at_memory(None);
    }

    let late = RefreshOutcome::Refreshed {
        access_token: "late-access".to_string(),
        refresh_token: "late-refresh".to_string(),
        expires_at_ms: 1,
    };
    let result = client.apply_refresh_outcome(1, late, epoch);
    assert!(!result.refreshed, "登出后旧 epoch 的写回必须被拒绝");
    assert_eq!(client.token(), None);
    assert_eq!(client.session_refresh_token(), None);
    assert_eq!(client.session_expires_at(), None);
}

#[test]
fn current_leader_writeback_updates_memory() {
    let (_dir, client) = new_client("happy");
    let id = match client.refresh.begin(1_000) {
        RefreshTicket::Leader(id) => id,
        other => panic!("期望 Leader 票，实际 {other:?}"),
    };
    let epoch = client.session_epoch();
    let outcome = RefreshOutcome::Refreshed {
        access_token: "a7".to_string(),
        refresh_token: "r7".to_string(),
        expires_at_ms: 12_345,
    };
    let result = client.apply_refresh_outcome(id, outcome, epoch);
    assert!(
        result.refreshed,
        "当前 leader + 匹配 epoch 的正常写回应放行"
    );
    assert_eq!(client.token().as_deref(), Some("a7"));
    assert_eq!(client.session_refresh_token().as_deref(), Some("r7"));
    assert_eq!(client.session_expires_at(), Some(12_345));
}

// ------------------------------------------------------------
// issue #653 残余项 3：所有会话变更入口必须走同一状态机，
// 在 refresh.gate 临界区内 epoch+1 / abort / 凭证原子提交。
// 以下用例默认 `cargo test` 可跑：不发真实网络（回环夹具或纯内存状态机）。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

/// 最小本机回环 HTTP 服务：对任意请求回固定 200 JSON（不访问真实网络）。
struct LoopbackServer {
    addr: std::net::SocketAddr,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl LoopbackServer {
    fn start(body: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        std::thread::Builder::new()
            .name("ffi-653-loopback".to_string())
            .spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // Windows 上 accept 可能继承 listener 的非阻塞模式；显式
                            // 关掉并阻塞读到完整请求，避免 WouldBlock 提前关连接触发 RST。
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let mut buf = [0u8; 4096];
                            let mut request = Vec::new();
                            // 读到完整请求（头 + Content-Length 指定的 body）再回应。
                            // 若只看 \r\n\r\n 就提前写响应并关闭，body 尚未读走时
                            // Windows 会发 RST，客户端报 connection aborted (10053)。
                            let mut header_end: Option<usize> = None;
                            let mut content_length = 0usize;
                            loop {
                                match stream.read(&mut buf) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        request.extend_from_slice(&buf[..n]);
                                        if header_end.is_none() {
                                            if let Some(pos) =
                                                request.windows(4).position(|w| w == b"\r\n\r\n")
                                            {
                                                let end = pos + 4;
                                                header_end = Some(end);
                                                content_length = request[..end]
                                                    .split(|&b| b == b'\n')
                                                    .find_map(|line| {
                                                        let line = line
                                                            .strip_suffix(b"\r")
                                                            .unwrap_or(line);
                                                        let colon =
                                                            line.iter().position(|&b| b == b':')?;
                                                        if line[..colon]
                                                            .eq_ignore_ascii_case(b"content-length")
                                                        {
                                                            std::str::from_utf8(&line[colon + 1..])
                                                                .ok()?
                                                                .trim()
                                                                .parse::<usize>()
                                                                .ok()
                                                        } else {
                                                            None
                                                        }
                                                    })
                                                    .unwrap_or(0);
                                            }
                                        }
                                        if let Some(end) = header_end {
                                            if request.len() >= end + content_length {
                                                break;
                                            }
                                        }
                                    }
                                    Err(_) => break,
                                }
                            }
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                                 Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            );
                            let _ = stream.write_all(response.as_bytes());
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn loopback server");
        Self { addr, stop }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // 唤醒阻塞在 accept 上的线程（非阻塞模式下保险连一次）。
        let _ = TcpStream::connect(self.addr);
    }
}

fn new_loopback_client(
    tag: &str,
    body: &'static str,
) -> (LoopbackServer, tempfile::TempDir, Arc<WxlikeClient>) {
    let server = LoopbackServer::start(body);
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join(format!("{tag}.db"));
    let client = WxlikeClient::new(server.url(), db.display().to_string()).expect("new client");
    (server, dir, client)
}

/// 播种一个已登录会话（走统一 Login 提交，避免直接写槽绕过状态机）。
fn seed_session(client: &WxlikeClient, access: &str, refresh: &str, expires: i64, uid: &str) {
    client
        .commit_session_change(SessionMutation::Login {
            access: access.to_string(),
            refresh: Some(refresh.to_string()),
            expires_at_ms: Some(expires),
            user_id: Some(uid.to_string()),
        })
        .expect("seed login commit");
}

/// 模拟 leader 已入场、正在发 HTTP：内核 + FFI 所有权置为 Active，返回 (leader id, 入场时 epoch)。
fn inflight_leader(client: &WxlikeClient, now_ms: i64) -> (u64, u64) {
    let id = leader_id(&client.refresh, now_ms);
    let epoch = client.session_epoch();
    (id, epoch)
}

/// 旧 leader 迟到带回 Refreshed：必须被 epoch/id 围栏拒绝，且不得覆盖新会话。
fn assert_stale_refresh_rejected(
    client: &WxlikeClient,
    id: u64,
    epoch: u64,
    expected_access: &str,
    expected_refresh: &str,
) {
    let late = RefreshOutcome::Refreshed {
        access_token: "late-old-access".to_string(),
        refresh_token: "late-old-refresh".to_string(),
        expires_at_ms: 1,
    };
    let result = client.apply_refresh_outcome(id, late, epoch);
    assert!(!result.refreshed, "旧 epoch/旧轮次的 Refreshed 必须被拒");
    assert_eq!(client.token().as_deref(), Some(expected_access));
    assert_eq!(
        client.session_refresh_token().as_deref(),
        Some(expected_refresh)
    );

    // 旧 leader 带回 Failed 也不得清空新会话（不复活、不踢登出）。
    let failed = RefreshOutcome::Failed {
        reason: "stale-invalid".to_string(),
    };
    let result = client.apply_refresh_outcome(id, failed, epoch);
    assert!(
        !result.logout_required,
        "旧 leader 的 Failed 不得触发清会话"
    );
    assert_eq!(client.token().as_deref(), Some(expected_access));
    assert_eq!(
        client.session_refresh_token().as_deref(),
        Some(expected_refresh)
    );
}

#[test]
fn set_token_invalidates_inflight_refresh_and_keeps_new_access() {
    let (_dir, client) = new_client("set-token-race");
    seed_session(&client, "cur-access", "cur-refresh", 5_000, "u1");
    let (id, epoch) = inflight_leader(&client, 1_000);

    // 壳侧注入新 access（冷启动恢复/换票）：epoch+1、中止在途 refresh。
    client
        .set_token("new-injected-access".to_string())
        .expect("set_token");
    assert_eq!(client.session_epoch(), epoch + 1);

    // 旧 leader 写回被拒；set_token 既有语义：只覆盖 access，不动 refresh/expires/my_id。
    assert_stale_refresh_rejected(&client, id, epoch, "new-injected-access", "cur-refresh");
    assert_eq!(client.session_expires_at(), Some(5_000));
    assert_eq!(client.my_id(), "u1");
}

#[test]
fn clear_token_aborts_refresh_and_clears_residual_session() {
    let (_dir, client) = new_client("clear-token-race");
    seed_session(&client, "cur-access", "cur-refresh", 5_000, "u1");
    assert!(client.online.load(Ordering::SeqCst), "播种后应在线");
    let (id, epoch) = inflight_leader(&client, 1_000);

    client.clear_token().expect("clear_token");
    assert_eq!(client.session_epoch(), epoch + 1);
    assert_eq!(client.token(), None);
    assert_eq!(
        client.session_refresh_token(),
        None,
        "clear_token 必须清掉残留 refresh"
    );
    assert_eq!(
        client.session_expires_at(),
        None,
        "clear_token 必须清掉残留 expires"
    );
    assert!(
        !client.online.load(Ordering::SeqCst),
        "clear_token 必须置离线"
    );
    assert_eq!(
        client.my_id(),
        "u1",
        "审慎保留 my_id（clear_token 既有契约）"
    );

    // 旧 leader 的 Refreshed/Failed 都不得复活已清除会话。
    let late = RefreshOutcome::Refreshed {
        access_token: "late-a".to_string(),
        refresh_token: "late-r".to_string(),
        expires_at_ms: 1,
    };
    let result = client.apply_refresh_outcome(id, late, epoch);
    assert!(!result.refreshed);
    assert_eq!(client.token(), None);
    assert_eq!(client.session_refresh_token(), None);
    assert_eq!(client.session_expires_at(), None);
    assert!(!client.online.load(Ordering::SeqCst));

    let failed = RefreshOutcome::Failed {
        reason: "x".to_string(),
    };
    let result = client.apply_refresh_outcome(id, failed, epoch);
    assert!(!result.logout_required);
    assert_eq!(client.token(), None);
}

#[test]
fn login_commit_rejects_stale_refresh_and_keeps_new_credentials() {
    let (_dir, client) = new_client("login-race");
    seed_session(&client, "old-access", "old-refresh", 1_000, "old-user");
    let (id, epoch) = inflight_leader(&client, 1_000);

    // 短信 verify / QR exchange / 密码登录成功后都走同一个 Login 提交。
    client
        .commit_session_change(SessionMutation::Login {
            access: "new-access".to_string(),
            refresh: Some("new-refresh".to_string()),
            expires_at_ms: Some(9_999),
            user_id: Some("new-user".to_string()),
        })
        .expect("login commit");
    assert_eq!(client.session_epoch(), epoch + 1);

    assert_stale_refresh_rejected(&client, id, epoch, "new-access", "new-refresh");
    assert_eq!(client.session_expires_at(), Some(9_999));
    assert_eq!(client.my_id(), "new-user");
    assert!(client.online.load(Ordering::SeqCst), "登录提交应置在线");
}

const SMS_BODY: &str = r#"{"access_token":"sms-access-1","refresh_token":"sms-refresh-1","expires_at":1893456000000,"user_id":"sms-user"}"#;
const QR_BODY: &str = r#"{"access_token":"qr-access-1","refresh_token":"qr-refresh-1","expires_at":1893456000000,"user_id":"qr-user","audience":"app","sid":"sid-1"}"#;

#[test]
fn sms_verify_submit_invalidates_inflight_refresh() {
    let (server, _dir, client) = new_loopback_client("sms-race", SMS_BODY);
    seed_session(&client, "old-access", "old-refresh", 1_000, "old-user");
    let (id, epoch) = inflight_leader(&client, 1_000);

    // 真实 FFI 入口（loopback 回固定 JSON，不发真实网络）：短信校验成功提交。
    let session = client
        .identity_login_verify(
            "challenge-1".to_string(),
            "123456".to_string(),
            String::new(),
            String::new(),
        )
        .expect("sms verify");
    assert!(session.signed_in);
    assert_eq!(client.token().as_deref(), Some("sms-access-1"));
    assert_eq!(
        client.session_refresh_token().as_deref(),
        Some("sms-refresh-1")
    );
    assert_eq!(client.my_id(), "sms-user");

    // 在途旧 refresh leader 迟到写回必须被拒，新短信会话不被覆盖/复活。
    assert_stale_refresh_rejected(&client, id, epoch, "sms-access-1", "sms-refresh-1");
    drop(client);
    drop(server);
}

#[test]
fn qr_exchange_submit_invalidates_inflight_refresh() {
    let (server, _dir, client) = new_loopback_client("qr-race", QR_BODY);
    seed_session(&client, "old-access", "old-refresh", 1_000, "old-user");
    let (id, epoch) = inflight_leader(&client, 1_000);

    // 真实 FFI 入口（loopback）：QR 兑换成功提交。
    let exchanged = client
        .qr_login_exchange(
            "qr-id-1".to_string(),
            "a".repeat(43),
            "device-1234".to_string(),
            "android".to_string(),
            "test-agent".to_string(),
        )
        .expect("qr exchange");
    assert_eq!(exchanged.access_token, "qr-access-1");
    assert_eq!(client.token().as_deref(), Some("qr-access-1"));
    assert_eq!(
        client.session_refresh_token().as_deref(),
        Some("qr-refresh-1")
    );
    assert_eq!(client.my_id(), "qr-user");

    assert_stale_refresh_rejected(&client, id, epoch, "qr-access-1", "qr-refresh-1");
    drop(client);
    drop(server);
}

#[test]
fn logout_then_relogin_keeps_stale_leader_fenced() {
    let (_dir, client) = new_client("relogin-fence");
    seed_session(&client, "a1", "r1", 1_000, "u1");
    let (old_id, old_epoch) = inflight_leader(&client, 1_000);

    // 登出：epoch+1、中止在途 refresh、清空全部凭证与 my_id。
    client.logout().expect("logout");
    let after_logout = client.session_epoch();
    assert_eq!(after_logout, old_epoch + 1);
    assert_eq!(client.token(), None);
    assert_eq!(client.session_refresh_token(), None);
    assert_eq!(client.session_expires_at(), None);
    assert_eq!(client.my_id(), "");
    assert!(!client.online.load(Ordering::SeqCst));

    // 重登：再 +1，建立全新会话。
    seed_session(&client, "a2", "r2", 2_000, "u2");
    let after_relogin = client.session_epoch();
    assert_eq!(after_relogin, after_logout + 1);

    // 旧 leader（登出前捕获的 epoch）迟到写回必须被拒，不得复活旧会话。
    let late = RefreshOutcome::Refreshed {
        access_token: "old-a".to_string(),
        refresh_token: "old-r".to_string(),
        expires_at_ms: 1,
    };
    let result = client.apply_refresh_outcome(old_id, late, old_epoch);
    assert!(!result.refreshed);
    assert_eq!(client.token().as_deref(), Some("a2"));
    assert_eq!(client.session_refresh_token().as_deref(), Some("r2"));
    assert_eq!(client.my_id(), "u2");

    // 旧 leader 的 Failed 也不得清空重登后的新会话。
    let failed = RefreshOutcome::Failed {
        reason: "stale".to_string(),
    };
    let result = client.apply_refresh_outcome(old_id, failed, old_epoch);
    assert!(!result.logout_required);
    assert_eq!(client.token().as_deref(), Some("a2"));
}

#[test]
fn all_session_entries_advance_epoch_monotonically() {
    let (_dir, client) = new_client("epoch-mono");
    let mut epoch = client.session_epoch();

    client.set_token("t1".to_string()).expect("set_token");
    epoch += 1;
    assert_eq!(client.session_epoch(), epoch);

    client
        .commit_session_change(SessionMutation::Login {
            access: "a".to_string(),
            refresh: None,
            expires_at_ms: None,
            user_id: None,
        })
        .expect("login");
    epoch += 1;
    assert_eq!(client.session_epoch(), epoch);

    client.clear_token().expect("clear_token");
    epoch += 1;
    assert_eq!(client.session_epoch(), epoch);

    client.logout().expect("logout");
    epoch += 1;
    assert_eq!(client.session_epoch(), epoch);

    // 登出后再登录，代数继续单调递增。
    client
        .commit_session_change(SessionMutation::Login {
            access: "a2".to_string(),
            refresh: None,
            expires_at_ms: None,
            user_id: None,
        })
        .expect("login2");
    epoch += 1;
    assert_eq!(client.session_epoch(), epoch);
}

#[test]
fn session_change_abort_wakes_waiting_follower() {
    let (_dir, client) = new_client("follower-wake");
    let leader_ticket = client.refresh.begin(1_000);
    assert!(matches!(leader_ticket, RefreshTicket::Leader(1)));
    let follower_ticket = client.refresh.begin(1_001);
    assert!(matches!(follower_ticket, RefreshTicket::Follower(1)));

    let (tx, rx) = std::sync::mpsc::channel::<RefreshOutcome>();
    let follower_client = Arc::clone(&client);
    let ticket = follower_ticket;
    let handle = std::thread::spawn(move || {
        let outcome = follower_client.wait_refresh(&ticket);
        let _ = tx.send(outcome);
    });
    // 等 follower 进入 condvar 等待；即使 abort 先到，join 也会直接返回 Done，断言同样成立。
    std::thread::sleep(Duration::from_millis(50));

    // clear_token 走统一状态机：abort_active_locked + notify_all 唤醒 follower。
    client
        .clear_token()
        .expect("clear_token aborts active leader");
    let outcome = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("follower 必须被 abort 唤醒");
    assert!(
        matches!(outcome, RefreshOutcome::Unavailable { .. }),
        "follower 应收到 abort 的 Unavailable，实际 {outcome:?}"
    );
    handle.join().expect("follower 线程正常结束");
    assert!(!client.refresh.kernel().in_flight(), "abort 后单飞槽应释放");
}

#[test]
fn login_commit_persists_user_id_and_memory_together() {
    let (_dir, client) = new_client("login-db");
    client
        .commit_session_change(SessionMutation::Login {
            access: "a1".to_string(),
            refresh: Some("r1".to_string()),
            expires_at_ms: Some(123),
            user_id: Some("u1".to_string()),
        })
        .expect("login commit");

    // 内存与 DB 在同一 gate 临界区内提交，必须同时可见。
    assert_eq!(client.token().as_deref(), Some("a1"));
    assert_eq!(client.session_refresh_token().as_deref(), Some("r1"));
    assert_eq!(client.session_expires_at(), Some(123));
    assert_eq!(client.my_id(), "u1");
    assert!(client.online.load(Ordering::SeqCst));
    assert_eq!(
        client.cache.meta("user_id").expect("read user_id meta"),
        Some("u1".to_string())
    );
}

#[test]
fn logout_clears_memory_and_db_atomically() {
    let (_dir, client) = new_client("logout-db");
    seed_session(&client, "a1", "r1", 123, "u1");
    assert_eq!(
        client.cache.meta("user_id").expect("read meta"),
        Some("u1".to_string())
    );

    client.logout().expect("logout");

    // 内存会话字段全部清空。
    assert_eq!(client.token(), None);
    assert_eq!(client.session_refresh_token(), None);
    assert_eq!(client.session_expires_at(), None);
    assert_eq!(client.my_id(), "");
    assert!(!client.online.load(Ordering::SeqCst));
    // cache.wipe 清空 meta 后，logout 在同一临界区显式写回空串（既有契约）。
    assert_eq!(
        client
            .cache
            .meta("user_id")
            .expect("read meta after logout"),
        Some(String::new()),
        "登出后 DB user_id 必须为空串，不得残留上一账号"
    );
}

#[test]
fn login_logout_concurrent_interleaving_keeps_db_and_memory_consistent() {
    // 复现复审缺口：Login 的 user_id 持久化与 Logout 的 cache.wipe/outbox 清理
    // 曾分处 gate 外，可交错成"DB 已清空但内存已登录"。现在全部在同一 gate 临界区，
    // 多线程并发 login/logout 后，最终内存态与 DB meta 必须一致（无半提交）。
    let (_dir, client) = new_client("login-logout-race");
    let barrier = Arc::new(std::sync::Barrier::new(4));
    let mut handles = Vec::new();
    for t in 0..4u32 {
        let client = Arc::clone(&client);
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            for i in 0..25u32 {
                if (i + t) % 2 == 0 {
                    client
                        .commit_session_change(SessionMutation::Login {
                            access: format!("a-{t}-{i}"),
                            refresh: Some(format!("r-{t}-{i}")),
                            expires_at_ms: Some(1_000 + i as i64),
                            user_id: Some(format!("u-{t}")),
                        })
                        .expect("concurrent login commit");
                } else {
                    client.logout().expect("concurrent logout");
                }
            }
        }));
    }
    for handle in handles {
        handle.join().expect("worker thread 正常结束");
    }

    // 所有线程 join 后无并发变更，最终态必须满足 DB↔内存一致不变量。
    let token = client.token();
    let my_id = client.my_id();
    let meta = client.cache.meta("user_id").expect("read user_id meta");
    let online = client.online.load(Ordering::SeqCst);
    match token {
        Some(access) => {
            assert!(!access.is_empty(), "登录态 access 不得为空");
            assert!(!my_id.is_empty(), "登录态 my_id 必须非空");
            assert_eq!(
                meta.as_deref(),
                Some(my_id.as_str()),
                "登录态 DB user_id 必须与内存 my_id 一致（不得被并发 logout wipe 后残留/错位）"
            );
            assert!(online, "登录态应在线");
            assert!(client.session_refresh_token().is_some());
            assert!(client.session_expires_at().is_some());
        }
        None => {
            assert_eq!(my_id, "", "登出态 my_id 必须清空");
            assert_eq!(
                meta.as_deref(),
                Some(""),
                "登出态 DB user_id 必须为空串（wipe 后写空），不得残留登录态"
            );
            assert!(!online, "登出态应离线");
            assert_eq!(client.session_refresh_token(), None);
            assert_eq!(client.session_expires_at(), None);
        }
    }
}
