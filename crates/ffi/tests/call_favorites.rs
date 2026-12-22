//! issue #685：通话信令与收藏读取 FFI 方法的回环 HTTP 集成测试。
//!
//! 迁移自被删除的 Android `AndroidHttpCallSignalingGatewayTest` /
//! `AndroidHttpFavoritesGatewayTest`（Kotlin HttpURLConnection 胶水）：
//!  - invite/accept/decline/hangup/ice 的请求方法、路径（RFC3986 段编码）、Bearer 头与 DTO 映射；
//!  - favorite.list/search 的请求体与字段回退映射；
//!  - 401 分类为 `WxlikeError::Unauthorized`（供 Kotlin SessionExecutor 触发统一刷新重试），
//!    409 等服务端 code 保留在 detail 中（供 CallSignalingException(code)）。
//!
//! 全部走真实 TCP 回环 + 真实 `wxlike-client` 传输栈，不依赖真实网络/睡眠时序。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use wxlike_ffi::{WxlikeClient, WxlikeError};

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

struct FakeServer {
    addr: SocketAddr,
    hits: Arc<Mutex<Vec<Hit>>>,
    stop: Arc<AtomicBool>,
}

impl FakeServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&Hit) -> (u16, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 回环端口");
        let addr = listener.local_addr().expect("local addr");
        listener.set_nonblocking(true).expect("nonblocking");
        let hits = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (hits_thread, stop_thread) = (hits.clone(), stop.clone());
        let handler = Arc::new(handler);
        std::thread::Builder::new()
            .name("ffi-test-call-fav".to_string())
            .spawn(move || {
                while !stop_thread.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                            if let Ok(hit) = read_request(&mut stream) {
                                hits_thread.lock().expect("hits lock").push(hit.clone());
                                let (status, body) = handler(&hit);
                                let _ = write_response(&mut stream, status, &body);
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

impl Drop for FakeServer {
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
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        429 => "Too Many Requests",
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

fn client(server: &FakeServer, tag: &str) -> Arc<WxlikeClient> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "wxlike-ffi-call-fav-{}-{tag}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    WxlikeClient::new(server.url(), path.display().to_string()).expect("client")
}

fn call_session_json() -> Value {
    json!({
        "id": "call-1",
        "conv_id": "conv-1",
        "caller_id": "u1",
        "callee_id": "callee-1",
        "kind": "video",
        "state": "ringing",
        "created_at": 1_700_000_000_000_i64,
        "ended_at": 0
    })
}

#[test]
fn call_invite_posts_bearer_body_and_maps_session() {
    let server = FakeServer::start(|hit| {
        assert_eq!(hit.method, "POST");
        assert_eq!(hit.path, "/api/call/invite");
        (200, call_session_json().to_string())
    });
    let c = client(&server, "invite");
    c.set_token("bearer-a".to_string()).expect("set token");

    let session = c
        .call_invite(
            "callee-1".to_string(),
            "video".to_string(),
            Some("conv-1".to_string()),
        )
        .expect("invite");

    assert_eq!(session.id, "call-1");
    assert_eq!(session.conv_id, "conv-1");
    assert_eq!(session.caller_id, "u1");
    assert_eq!(session.callee_id, "callee-1");
    assert_eq!(session.kind, "video");
    assert_eq!(session.state, "ringing");
    assert_eq!(session.created_at, 1_700_000_000_000);
    assert_eq!(session.ended_at, 0);

    let hits = server.hits();
    assert_eq!(hits.len(), 1);
    let hit = &hits[0];
    assert_eq!(hit.header("authorization"), Some("Bearer bearer-a"));
    let body: Value = serde_json::from_str(&hit.body).expect("body json");
    assert_eq!(body["callee_id"], "callee-1");
    assert_eq!(body["kind"], "video");
    assert_eq!(body["conv_id"], "conv-1");
}

#[test]
fn call_actions_encode_path_segment_rfc3986() {
    let server = FakeServer::start(|hit| {
        assert!(hit.path.starts_with("/api/call/"), "{}", hit.path);
        (200, call_session_json().to_string())
    });
    let c = client(&server, "encode");
    c.set_token("bearer-a".to_string()).expect("set token");

    // 空格 / 路径分隔符 / 查询分隔符 / 中文都必须百分号编码，不能改变路由。
    let weird = "a b/c?#汉";
    c.call_accept(weird.to_string()).expect("accept");
    c.call_decline(weird.to_string()).expect("decline");
    c.call_hangup(weird.to_string()).expect("hangup");

    let hits = server.hits();
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].path, "/api/call/a%20b%2Fc%3F%23%E6%B1%89/accept");
    assert_eq!(hits[1].path, "/api/call/a%20b%2Fc%3F%23%E6%B1%89/decline");
    assert_eq!(hits[2].path, "/api/call/a%20b%2Fc%3F%23%E6%B1%89/hangup");
}

#[test]
fn call_ice_maps_enabled_and_disabled() {
    let enabled_server = FakeServer::start(|hit| {
        assert_eq!(hit.method, "GET");
        assert_eq!(hit.path, "/api/call/ice");
        (
            200,
            json!({
                "enabled": true,
                "reason": "",
                "uris": ["stun:example.com:3478", "turn:example.com:3478"],
                "credential_endpoint": "/api/call/ice/credential"
            })
            .to_string(),
        )
    });
    let c = client(&enabled_server, "ice-on");
    c.set_token("bearer-a".to_string()).expect("set token");
    let ice = c.call_ice().expect("ice");
    assert!(ice.enabled);
    assert_eq!(ice.reason, None);
    assert_eq!(ice.uris.len(), 2);
    assert_eq!(
        ice.credential_endpoint.as_deref(),
        Some("/api/call/ice/credential")
    );

    let disabled_server = FakeServer::start(|_| {
        (
            200,
            json!({"enabled": false, "reason": "turn_not_configured"}).to_string(),
        )
    });
    let c2 = client(&disabled_server, "ice-off");
    c2.set_token("bearer-a".to_string()).expect("set token");
    let ice2 = c2.call_ice().expect("ice");
    assert!(!ice2.enabled);
    assert_eq!(ice2.reason.as_deref(), Some("turn_not_configured"));
    assert!(ice2.uris.is_empty());
    assert_eq!(ice2.credential_endpoint, None);
}

#[test]
fn favorite_list_and_search_map_fallback_fields() {
    let server = FakeServer::start(|hit| {
        if hit.path.ends_with("/favorite.list") {
            (
                200,
                json!({
                    "items": [
                        {
                            "id": "f1",
                            "text": "正文",
                            "snapshot_label": "标签",
                            "kind": "image",
                            "source_conv": "conv-1",
                            "source_kind": "chat",
                            "sender": "alice",
                            "sent_at_ms": 1_700_000_000_000_i64,
                            "created_at": 1_600_000_000_000_i64,
                            "media_id": "m1",
                            "source_msg_id": "msg-1"
                        },
                        {
                            "id": "f2",
                            "kind": "voice",
                            "source_kind": "chat",
                            "created_at": 1_600_000_000_000_i64
                        }
                    ]
                })
                .to_string(),
            )
        } else {
            assert!(hit.path.ends_with("/favorite.search"));
            (200, json!({"items": []}).to_string())
        }
    });
    let c = client(&server, "fav");
    c.set_token("bearer-a".to_string()).expect("set token");

    let items = c.favorite_list(50).expect("list");
    assert_eq!(items.len(), 2);
    let first = &items[0];
    assert_eq!(first.id, "f1");
    assert_eq!(first.title, "正文");
    assert_eq!(first.source, "conv-1");
    assert_eq!(first.sender, "alice");
    assert_eq!(first.date_ms, 1_700_000_000_000);
    assert_eq!(first.kind, "image");
    assert_eq!(first.media_id, "m1");
    assert_eq!(first.source_conv, "conv-1");
    assert_eq!(first.source_msg_id, "msg-1");
    assert_eq!(first.thumbnail_label, "image");

    let second = &items[1];
    assert_eq!(second.title, "voice", "text/snapshot 缺失时回退 kind");
    assert_eq!(second.source, "chat", "source_conv 缺失时回退 source_kind");
    assert_eq!(
        second.date_ms, 1_600_000_000_000,
        "sent_at_ms 缺失时回退 created_at"
    );
    assert_eq!(second.thumbnail_label, "voice");

    let searched = c.favorite_search("会议".to_string(), 20).expect("search");
    assert!(searched.is_empty());
    let search_hit = server
        .hits()
        .into_iter()
        .find(|h| h.path.ends_with("/favorite.search"))
        .expect("search hit");
    let body: Value = serde_json::from_str(&search_hit.body).expect("search body");
    assert_eq!(body["q"], "会议");
    assert_eq!(body["limit"], 20);
}

#[test]
fn call_invite_401_is_unauthorized_with_status_and_code() {
    let server = FakeServer::start(|_| (401, json!({"error": "UNAUTHORIZED"}).to_string()));
    let c = client(&server, "call-401");
    c.set_token("expired-a".to_string()).expect("set token");

    let err = c
        .call_invite("callee-1".to_string(), "audio".to_string(), None)
        .expect_err("401 必须返回错误");
    let detail = match err {
        WxlikeError::Unauthorized { detail } => detail,
        other => panic!("401 必须分类为 Unauthorized，实际：{other:?}"),
    };
    assert!(detail.contains("401"), "detail 保留 HTTP 状态码：{detail}");
    assert!(
        detail.contains("UNAUTHORIZED"),
        "detail 保留服务端 code：{detail}"
    );
}

#[test]
fn favorite_list_409_preserves_server_code_in_detail() {
    let server =
        FakeServer::start(|_| (409, json!({"error": "FAVORITE_LIMIT_EXCEEDED"}).to_string()));
    let c = client(&server, "fav-409");
    c.set_token("bearer-a".to_string()).expect("set token");

    let err = c.favorite_list(10).expect_err("409 必须返回错误");
    let detail = match err {
        WxlikeError::Unexpected { detail } => detail,
        other => panic!("409 应归为 Unexpected（非 401/403/5xx），实际：{other:?}"),
    };
    assert!(
        detail.contains("FAVORITE_LIMIT_EXCEEDED"),
        "保留服务端 error code：{detail}"
    );
    assert!(detail.contains("409"), "保留 HTTP 状态码：{detail}");
}
