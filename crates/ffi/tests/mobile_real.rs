//! 移动端真实化四项的 FFI 侧验收（Rust 集成测试，不依赖手机/生成绑定）。
//!
//! 打的是本机回环假 HTTP 服务（真实 TCP + 真实 `wxlike-client` 传输栈），断言：
//! 1. `friends()` 一次性映射 nickname/avatar/signature/gender/region（无 N+1 依赖）；
//! 2. `friend_request_create` 三种目标（UserId/Handle/Phone）构造正确请求体，
//!    服务端错误码（如 FRIEND_TARGET_NOT_FOUND）经 classify 透传为 Unexpected；
//! 3. `update_profile` 透传 gender/region/phone 并映射返回资料；
//! 4. `set_avatar` 打 POST /api/profile/avatar 且带 media_id。
//!
//! 与 `tests/client.rs` 一样自包含假服务，避免改动既有测试的固定路由。
#![allow(unknown_lints, linker_messages)]

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use wxlike_ffi::{FfiFriendTarget, WxlikeClient, WxlikeError};

#[derive(Clone)]
struct Rules {
    /// POST /api/friends/requests 的状态码；200 回成功申请，其它回带 code 的错误。
    create_status: u16,
}

impl Default for Rules {
    fn default() -> Self {
        Self { create_status: 200 }
    }
}

#[derive(Clone, Debug)]
struct Hit {
    method: String,
    path: String,
    body: String,
}

struct FakeServer {
    addr: SocketAddr,
    hits: Arc<Mutex<Vec<Hit>>>,
    stop: Arc<AtomicBool>,
}

impl FakeServer {
    fn start(rules: Rules) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let hits = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (thread_hits, thread_stop) = (hits.clone(), stop.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if thread_stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { continue };
                let Ok(hit) = read_request(&mut stream) else {
                    continue;
                };
                thread_hits.lock().expect("hits lock").push(hit.clone());
                let (status, body) = respond(&hit, &rules);
                let _ = write_response(&mut stream, status, &body);
            }
        });
        Self { addr, hits, stop }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn hits(&self) -> Vec<Hit> {
        self.hits.lock().expect("hits lock").clone()
    }

    fn bodies_for(&self, method: &str, path: &str) -> Vec<Value> {
        self.hits()
            .into_iter()
            .filter(|h| h.method == method && h.path.split('?').next() == Some(path))
            .filter_map(|h| serde_json::from_str::<Value>(&h.body).ok())
            .collect()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Hit> {
    let mut buf: Vec<u8> = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        let read = stream.read(&mut byte)?;
        if read == 0 {
            break;
        }
        buf.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let content_length = lines
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                value.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        stream.read_exact(&mut body)?;
    }
    Ok(Hit {
        method,
        path,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

fn write_response(stream: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "OK",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())
}

/// 本人资料（含敏感 phone）；他人资料由服务端裁剪，这里只模拟本人 /api/me。
fn my_profile() -> Value {
    json!({
        "user_id": "alice",
        "name": "爱丽丝",
        "avatar": "media-avatar-1",
        "signature": "你好",
        "gender": "female",
        "region": "湖北十堰",
        "phone": "13800138000",
    })
}

fn respond(hit: &Hit, rules: &Rules) -> (u16, String) {
    let path = hit.path.split('?').next().unwrap_or_default().to_string();
    let reply = |value: Value| (200u16, value.to_string());
    match (hit.method.as_str(), path.as_str()) {
        ("POST", "/api/login") => reply(json!({ "user_id": "alice", "token": "tok-1" })),
        ("GET", "/api/me") => reply(my_profile()),
        ("GET", "/api/friends") => reply(json!([
            {
                "friend_id": "bob",
                "remark": "鲍勃",
                "source": "search",
                "starred": true,
                "tags": ["同事"],
                "friend_group": "friends",
                "created_at": 1700000000,
                "nickname": "Bob 昵称",
                "avatar": "media-bob",
                "signature": "Bob 的签名",
                "gender": "male",
                "region": "广东深圳",
                // 即使服务端误带 phone，FFI 结构也没有该字段，映射层不会接收。
                "phone": "13900139000"
            },
            { "friend_id": "carol" }
        ])),
        ("POST", "/api/friends/requests") if rules.create_status == 200 => {
            let sent: Value = serde_json::from_str(&hit.body).unwrap_or_else(|_| json!({}));
            reply(json!({
                "id": "fr-1",
                "from_uid": "alice",
                "to_uid": sent.get("to_user_id").or_else(|| sent.get("to_handle")).or_else(|| sent.get("to_phone")).and_then(|v| v.as_str()).unwrap_or("bob"),
                "message": sent.get("message").and_then(|v| v.as_str()).unwrap_or(""),
                "status": "pending",
                "created_at": 1700000001,
            }))
        }
        ("POST", "/api/friends/requests") => (
            rules.create_status,
            json!({
                "error": "target not found",
                "code": "FRIEND_TARGET_NOT_FOUND"
            })
            .to_string(),
        ),
        ("PUT", "/api/profile") => reply(my_profile()),
        ("POST", "/api/profile/avatar") => reply(my_profile()),
        _ => (
            404,
            json!({ "error": format!("no fake route for {} {}", hit.method, path) }).to_string(),
        ),
    }
}

fn db_path(tag: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "wxlike-ffi-mobile-real-{}-{tag}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

fn logged_in_client(server: &FakeServer, tag: &str) -> Arc<WxlikeClient> {
    let c = WxlikeClient::new(server.url(), db_path(tag).display().to_string()).expect("client");
    c.login("alice".into(), "pw".into()).expect("login");
    c
}

#[test]
fn friends_list_maps_enriched_fields_in_one_call() {
    let server = FakeServer::start(Rules::default());
    let c = logged_in_client(&server, "friends");

    let friends = c.friends().expect("friends");
    assert_eq!(friends.len(), 2);
    let bob = friends.iter().find(|f| f.friend_id == "bob").expect("bob");
    assert_eq!(bob.nickname, "Bob 昵称");
    assert_eq!(bob.avatar, "media-bob");
    assert_eq!(bob.signature, "Bob 的签名");
    assert_eq!(bob.gender, "male");
    assert_eq!(bob.region, "广东深圳");
    assert_eq!(bob.remark, "鲍勃");
    assert!(bob.starred);
    assert_eq!(bob.tags, vec!["同事"]);

    // 旧服务端/缺字段行：新增字段安全落到空串，不报错。
    let carol = friends
        .iter()
        .find(|f| f.friend_id == "carol")
        .expect("carol");
    assert_eq!(carol.nickname, "");
    assert_eq!(carol.avatar, "");
    assert_eq!(carol.signature, "");
    assert_eq!(carol.gender, "");
    assert_eq!(carol.region, "");

    // 只发了一次 GET /api/friends，没有逐行 profile 请求（消除 N+1 的客户端侧保证）。
    let gets = server
        .hits()
        .into_iter()
        .filter(|h| h.method == "GET" && h.path == "/api/friends")
        .count();
    assert_eq!(gets, 1, "好友列表必须一次请求返回，实际 {gets} 次");
}

#[test]
fn me_maps_gender_region_phone() {
    let server = FakeServer::start(Rules::default());
    let c = logged_in_client(&server, "me");
    let me = c.me().expect("me");
    assert_eq!(me.user_id, "alice");
    assert_eq!(me.gender, "female");
    assert_eq!(me.region, "湖北十堰");
    assert_eq!(me.phone, "13800138000");
    assert_eq!(me.signature, "你好");
}

#[test]
fn friend_request_create_by_handle_and_phone_sends_distinct_keys() {
    let server = FakeServer::start(Rules::default());
    let c = logged_in_client(&server, "targets");

    let by_handle = c
        .friend_request_create(FfiFriendTarget::Handle("wxlike_bob".into()), "你好".into())
        .expect("handle");
    assert_eq!(by_handle.status, "pending");
    let handle_bodies = server.bodies_for("POST", "/api/friends/requests");
    assert_eq!(handle_bodies.len(), 1);
    assert_eq!(handle_bodies[0]["to_handle"], "wxlike_bob");
    assert!(handle_bodies[0].get("to_user_id").is_none());
    assert!(handle_bodies[0].get("to_phone").is_none());
    assert_eq!(handle_bodies[0]["message"], "你好");

    let by_phone = c
        .friend_request_create(FfiFriendTarget::Phone("13800138000".into()), String::new())
        .expect("phone");
    assert_eq!(by_phone.status, "pending");
    let phone_bodies = server.bodies_for("POST", "/api/friends/requests");
    assert_eq!(phone_bodies.len(), 2);
    assert_eq!(phone_bodies[1]["to_phone"], "13800138000");
    assert!(
        phone_bodies[1].get("message").is_none(),
        "空附言不应发 message 键"
    );

    // 旧 UserId 变体保持兼容。
    c.friend_request_create(
        FfiFriendTarget::UserId("a1b2c3d4e5f60718".into()),
        String::new(),
    )
    .expect("user_id");
    let uid_bodies = server.bodies_for("POST", "/api/friends/requests");
    assert_eq!(uid_bodies.len(), 3);
    assert_eq!(uid_bodies[2]["to_user_id"], "a1b2c3d4e5f60718");
}

#[test]
fn friend_request_not_found_code_is_passed_through_as_unexpected() {
    let server = FakeServer::start(Rules { create_status: 404 });
    let c = logged_in_client(&server, "notfound");
    let err = c
        .friend_request_create(FfiFriendTarget::Phone("13900000000".into()), String::new())
        .unwrap_err();
    assert!(!err.retryable(), "目标不存在不是网络问题，不该重试");
    match err {
        WxlikeError::Unexpected { detail } => {
            assert!(
                detail.contains("FRIEND_TARGET_NOT_FOUND"),
                "错误码必须透传到 detail：{detail}"
            );
            assert!(detail.contains("404"), "状态码必须在 detail：{detail}");
        }
        other => panic!("404 应归为 Unexpected，实际 {other:?}"),
    }
}

#[test]
fn update_profile_sends_gender_region_phone_and_maps_reply() {
    let server = FakeServer::start(Rules::default());
    let c = logged_in_client(&server, "update");
    let updated = c
        .update_profile(
            Some("爱丽丝".into()),
            None,
            Some("新签名".into()),
            Some("female".into()),
            Some("湖北武汉".into()),
            Some("13800138000".into()),
        )
        .expect("update_profile");
    assert_eq!(updated.gender, "female");
    assert_eq!(updated.region, "湖北十堰"); // 假服务端固定回 my_profile，这里只验证映射不崩
    assert_eq!(updated.phone, "13800138000");

    let bodies = server.bodies_for("PUT", "/api/profile");
    assert_eq!(bodies.len(), 1);
    let body = &bodies[0];
    assert_eq!(body["name"], "爱丽丝");
    assert_eq!(body["signature"], "新签名");
    assert_eq!(body["gender"], "female");
    assert_eq!(body["region"], "湖北武汉");
    assert_eq!(body["phone"], "13800138000");
    assert!(body.get("avatar").is_none(), "None 字段不应出现在 body");
}

#[test]
fn set_avatar_posts_media_id_and_returns_profile() {
    let server = FakeServer::start(Rules::default());
    let c = logged_in_client(&server, "avatar");
    let profile = c.set_avatar("media-abc-123".into()).expect("set_avatar");
    assert_eq!(profile.avatar, "media-avatar-1");

    let hits = server
        .hits()
        .into_iter()
        .filter(|h| h.method == "POST" && h.path == "/api/profile/avatar")
        .collect::<Vec<_>>();
    assert_eq!(hits.len(), 1);
    let body: Value = serde_json::from_str(&hits[0].body).expect("body json");
    assert_eq!(body["media_id"], "media-abc-123");
}
