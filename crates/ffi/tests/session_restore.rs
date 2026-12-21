//! issue #685：冷启动完整凭证恢复 + FFI 统一刷新的回环 HTTP 集成测试。
//!
//! 迁移自被删除的 Android `SessionColdStartRefreshTest` / `LoginSessionRefreshEndToEndTest`
//! 中与旧 Kotlin 会话刷新 HTTP 胶水耦合的回归断言：
//!  - 冷启动从 Keystore 解密出 access/refresh/expires 后，`set_session_credentials`
//!    写入 FFI 内存，过期时 `refresh_session()` 走权威 `POST /api/sessions/refresh` 成功轮换；
//!  - 401/REFRESH_INVALID → logout_required 且清空三槽（旧 Android 清会话语义）；
//!  - 5xx 瞬时失败 → retryable 且保留凭证（旧 Android 保留密文/内存语义）；
//!  - 2xx 轮换响应损坏（缺令牌）→ 宽限内重试一次后成功；
//!  - `set_session_credentials` 拒绝空白 access，refresh/expires 可缺省。
//!
//! 单飞/并发只刷一次、内核状态机决策已在 `client-core::refresh_kernel` 单元测试覆盖，
//! 这里只验证 FFI 导出方法 + 真实 HTTP 传输 + 内存写回的端到端行为。

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use wxlike_ffi::WxlikeClient;

#[derive(Clone, Debug)]
struct Hit {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Hit {
    fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| k == &name)
            .map(|(_, v)| v.as_str())
    }
}

/// 按入队顺序循环复用响应：每次弹出后重新压回队尾（r1,r2,r1,r2…），便于断言多次/重试请求；
/// 仅当初始队列为空时才回 500（"no queued response"）。
struct QueueServer {
    addr: SocketAddr,
    hits: Arc<Mutex<Vec<Hit>>>,
    stop: Arc<AtomicBool>,
}

impl QueueServer {
    fn start(responses: Vec<(u16, String)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 回环端口");
        let addr = listener.local_addr().expect("local addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let hits = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let queue = Arc::new(Mutex::new(responses.into_iter().collect::<VecDeque<_>>()));
        let (hits_thread, stop_thread, queue_thread) = (hits.clone(), stop.clone(), queue.clone());
        std::thread::Builder::new()
            .name("ffi-test-session-restore".to_string())
            .spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                            if let Ok(hit) = read_request(&mut stream) {
                                hits_thread.lock().expect("hits lock").push(hit.clone());
                                let response = {
                                    let mut q = queue_thread.lock().expect("queue lock");
                                    match q.pop_front() {
                                        Some(resp) => {
                                            // 弹出后重新压回队尾，循环复用同一批响应（而非耗尽）。
                                            q.push_back(resp.clone());
                                            resp
                                        }
                                        None => (
                                            500,
                                            json!({"error": "no queued response"}).to_string(),
                                        ),
                                    }
                                };
                                let _ = write_response(&mut stream, response.0, &response.1);
                            }
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn fake http");
        Self { addr, hits, stop }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn hits(&self) -> Vec<Hit> {
        self.hits.lock().expect("hits lock").clone()
    }
}

impl Drop for QueueServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Hit> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut header_end = None;
    while header_end.is_none() {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                }
            }
            Err(_) => break,
        }
    }
    let (header_bytes, mut body) = match header_end {
        Some(end) => (buf[..end].to_vec(), buf[end..].to_vec()),
        None => (buf.clone(), Vec::new()),
    };
    let header_text = String::from_utf8_lossy(&header_bytes);
    let mut lines = header_text.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim().to_string();
            if name == "content-length" {
                content_length = value.parse().unwrap_or(0);
            }
            headers.push((name, value));
        }
    }
    while body.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
    }
    Ok(Hit {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn write_response(stream: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())
}

fn client(server: &QueueServer, tag: &str) -> Arc<WxlikeClient> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "wxlike-ffi-session-restore-{}-{tag}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    WxlikeClient::new(server.url(), path.display().to_string()).expect("client")
}

fn refreshed_json(access: &str, refresh: &str, expires_at: i64) -> String {
    json!({
        "access_token": access,
        "refresh_token": refresh,
        "expires_at": expires_at
    })
    .to_string()
}

#[test]
fn cold_restore_full_credentials_then_refresh_rotates_and_writes_memory() {
    let server = QueueServer::start(vec![(
        200,
        refreshed_json("new-access", "new-refresh", 9_999_999_999_i64),
    )]);
    let c = client(&server, "restore-ok");

    // 冷启动从 AndroidKeyStore 解密出完整旧凭证（access/refresh/expires）。
    c.set_session_credentials(
        "old-access".to_string(),
        Some("old-refresh".to_string()),
        Some(1_000_i64),
    )
    .expect("set_session_credentials");
    assert_eq!(c.session_token().as_deref(), Some("old-access"));
    assert_eq!(c.session_refresh_token().as_deref(), Some("old-refresh"));
    assert_eq!(c.session_expires_at(), Some(1_000_i64));

    let result = c.refresh_session().expect("refresh_session");
    assert!(result.refreshed);
    assert!(!result.retryable);
    assert!(!result.logout_required);

    // 轮换后的新三槽写回进程内存，供后续业务请求与壳侧加密落盘读取。
    assert_eq!(c.session_token().as_deref(), Some("new-access"));
    assert_eq!(c.session_refresh_token().as_deref(), Some("new-refresh"));
    assert_eq!(c.session_expires_at(), Some(9_999_999_999_i64));

    let hits = server.hits();
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.method, "POST");
    assert_eq!(hit.path, "/api/sessions/refresh");
    // 刷新端点是公开端点：不带过期 access Bearer，只在 body 放 refresh_token。
    assert_eq!(hit.header("authorization"), None);
    let body: Value = serde_json::from_str(&hit.body).expect("refresh body");
    assert_eq!(body["refresh_token"], "old-refresh");
}

#[test]
fn invalid_refresh_401_requires_logout_and_clears_memory() {
    let server = QueueServer::start(vec![(401, json!({"error": "REFRESH_INVALID"}).to_string())]);
    let c = client(&server, "restore-401");
    c.set_session_credentials(
        "old-access".to_string(),
        Some("old-refresh".to_string()),
        Some(1_000_i64),
    )
    .expect("restore");

    let result = c
        .refresh_session()
        .expect("refresh_session 对 401 返回结构化结果而非 Err");
    assert!(result.logout_required);
    assert!(!result.refreshed);
    assert!(!result.retryable);

    // 与旧 Android 清会话语义一致：access/refresh/expires 全部清空。
    assert_eq!(c.session_token(), None);
    assert_eq!(c.session_refresh_token(), None);
    assert_eq!(c.session_expires_at(), None);
}

#[test]
fn transient_5xx_is_retryable_and_keeps_restored_credentials() {
    let server = QueueServer::start(vec![(500, json!({"error": "INTERNAL_ERROR"}).to_string())]);
    let c = client(&server, "restore-500");
    c.set_session_credentials(
        "old-access".to_string(),
        Some("old-refresh".to_string()),
        Some(1_000_i64),
    )
    .expect("restore");

    let result = c.refresh_session().expect("refresh_session");
    assert!(result.retryable);
    assert!(!result.refreshed);
    assert!(!result.logout_required);

    // 瞬时失败保留密文/内存凭证，等待下次重试（旧 Android Unavailable 语义）。
    assert_eq!(c.session_token().as_deref(), Some("old-access"));
    assert_eq!(c.session_refresh_token().as_deref(), Some("old-refresh"));
    assert_eq!(c.session_expires_at(), Some(1_000_i64));
}

#[test]
fn rotated_corrupt_2xx_retries_once_then_succeeds() {
    let server = QueueServer::start(vec![
        // 首次 2xx 但缺令牌：旧 refresh 可能已被消费，内核宽限内重试一次。
        (200, json!({}).to_string()),
        (
            200,
            refreshed_json("new-access", "new-refresh", 9_999_999_999_i64),
        ),
    ]);
    let c = client(&server, "restore-rotated");
    c.set_session_credentials(
        "old-access".to_string(),
        Some("old-refresh".to_string()),
        Some(1_000_i64),
    )
    .expect("restore");

    let result = c.refresh_session().expect("refresh_session");
    assert!(result.refreshed, "第二次响应完整，应刷新成功");
    assert_eq!(server.hits().len(), 2, "损坏轮换响应应恰好重试一次");
    assert_eq!(c.session_token().as_deref(), Some("new-access"));
    assert_eq!(c.session_refresh_token().as_deref(), Some("new-refresh"));
}

#[test]
fn set_session_credentials_validates_access_and_allows_optional_refresh() {
    let server = QueueServer::start(vec![(200, refreshed_json("a", "r", 1))]);
    let c = client(&server, "restore-validate");

    // 空白 access 拒绝注入（与 set_token 同一 usable_token 校验）。
    let err = c
        .set_session_credentials("   ".to_string(), None, None)
        .expect_err("空白 access 必须拒绝");
    assert!(format!("{err:?}").contains("token") || format!("{err:?}").contains("凭证"));

    // 仅 access 合法：refresh/expires 缺省为 None，不影响后续业务请求。
    c.set_session_credentials("access-only".to_string(), None, None)
        .expect("access-only 注入");
    assert_eq!(c.session_token().as_deref(), Some("access-only"));
    assert_eq!(c.session_refresh_token(), None);
    assert_eq!(c.session_expires_at(), None);
}

#[test]
fn missing_refresh_short_circuits_without_http_and_clears_slots() {
    // 空响应队列：若误发 HTTP，server 会回 500 且 hits 非空；本用例断言零请求。
    let server = QueueServer::start(vec![]);
    let c = client(&server, "restore-no-refresh");

    // 冷启动只恢复了 access（旧密文 v1 无 refresh / 缺 expires）。
    c.set_session_credentials("access-only".to_string(), None, None)
        .expect("access-only 注入");

    let result = c
        .refresh_session()
        .expect("refresh_session 结构化返回而非 Err");
    assert!(
        result.logout_required,
        "缺失 refresh 必须降级为 logout_required"
    );
    assert!(!result.refreshed);
    assert!(!result.retryable);

    // 无票可换：不得发出任何刷新请求（不依赖真实网络/睡眠时序）。
    assert_eq!(server.hits().len(), 0, "缺失 refresh 时不得发 HTTP");

    // 降级后 access/refresh/expires 三槽全部清除，避免过期 access 残留反复触发 401 重试。
    assert_eq!(c.session_token(), None);
    assert_eq!(c.session_refresh_token(), None);
    assert_eq!(c.session_expires_at(), None);
}
