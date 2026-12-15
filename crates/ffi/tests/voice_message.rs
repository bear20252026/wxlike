//! 语音消息 FFI 侧集成测试（真实 TCP 回环假服务 + 真实 wxlike-client 传输栈）。
//!
//! 覆盖：
//!  1. send_voice 合法参数 → POST /api/conv/{conv}/send，body 含 kind=voice /
//!     media_id / duration_ms / 40 格 waveform / 幂等键，outbox 状态 Sent；
//!  2. send_voice 本地前置校验（空 conv/media/key、非法时长、非法波形）在发请求前拒绝；
//!  3. history 读回服务端 voice 行 → ChatMessage 归一化为 kind=voice、
//!     duration_ms/waveform/media_id 落字段，且不生成 `[voice]` 占位文本；
//!  4. media_upload_begin_voice / complete_voice 把 duration_ms/waveform/purpose 透传到 HTTP；
//!  5. media voice 元数据非法时在本地拒绝，不发请求。
//!
//! 不测 uniffi 生成代码（bindgen 由用户统一跑 regenerate.sh）；那部分在
//! apps/mobile 的 FFI smoke 与 Android 真机验收里。
#![allow(unknown_lints, linker_messages)]

mod support;

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use wxlike_ffi::{OutboxState, WxlikeClient};

use support::FakeHttp;

// --------------------------------------------------------------- 智能假服务端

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
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let hits = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (th, ts) = (hits.clone(), stop.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if ts.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { continue };
                let Ok(hit) = read_request(&mut stream) else {
                    continue;
                };
                th.lock().expect("lock").push(hit.clone());
                let (status, body) = respond(&hit);
                let _ = write_response(&mut stream, status, &body);
            }
        });
        Self { addr, hits, stop }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn sent_bodies(&self) -> Vec<Value> {
        self.hits
            .lock()
            .expect("lock")
            .iter()
            .filter(|h| h.method == "POST" && h.path.ends_with("/send"))
            .map(|h| serde_json::from_str(&h.body).expect("send body json"))
            .collect()
    }

    fn send_count(&self) -> usize {
        self.hits
            .lock()
            .expect("lock")
            .iter()
            .filter(|h| h.method == "POST" && h.path.ends_with("/send"))
            .count()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Hit> {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        let n = stream.read(&mut byte)?;
        if n == 0 {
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
    let len = lines
        .find_map(|l| {
            let (n, v) = l.split_once(':')?;
            if n.eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    if len > 0 {
        stream.read_exact(&mut body)?;
    }
    Ok(Hit {
        method,
        path,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

fn write_response(stream: &mut TcpStream, status: u16, body: &str) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())
}

fn respond(hit: &Hit) -> (u16, String) {
    let path = hit.path.split('?').next().unwrap_or_default().to_string();
    let reply = |v: Value| (200u16, v.to_string());
    match (hit.method.as_str(), path.as_str()) {
        ("POST", "/api/login") | ("POST", "/api/register") => {
            reply(json!({ "user_id": "alice", "token": "tok-1" }))
        }
        _ if path.starts_with("/api/conv/") && path.ends_with("/send") => {
            let key = serde_json::from_str::<Value>(&hit.body)
                .ok()
                .and_then(|v| v["idempotency_key"].as_str().map(str::to_string))
                .unwrap_or_default();
            reply(json!({
                "msg_id": format!("srv-{}", &key.chars().take(8).collect::<String>()),
                "conv_id": "d-alice~bob",
                "accepted": true,
            }))
        }
        _ if path.starts_with("/api/history/") => {
            // 服务端 history 线格式：voice 平铺顶层 kind/media_id/duration_ms/waveform。
            reply(json!({
                "conv_id": "d-alice~bob",
                "messages": [{
                    "conv_id": "d-alice~bob",
                    "seq": 9,
                    "sender": "bob",
                    "msg_id": "v9",
                    "sent_at_ms": 1_700_000_000_009i64,
                    "withdrawn": false,
                    "kind": "voice",
                    "media_id": "media-voice-1",
                    "duration_ms": 3200,
                    "waveform": [10, 20, 30, 40, 50, 60, 70, 80, 90, 100,
                                 10, 20, 30, 40, 50, 60, 70, 80, 90, 100,
                                 10, 20, 30, 40, 50, 60, 70, 80, 90, 100,
                                 10, 20, 30, 40, 50, 60, 70, 80, 90, 100]
                }],
                "next_before_seq": null
            }))
        }
        _ => (
            404,
            json!({ "error": format!("no route {path}") }).to_string(),
        ),
    }
}

fn db_path(tag: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "wxlike-ffi-voice-{}-{tag}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&p);
    p
}

fn client(url: &str, db: &Path) -> Arc<WxlikeClient> {
    WxlikeClient::new(url.to_string(), db.display().to_string()).expect("create client")
}

fn valid_wave() -> Vec<i64> {
    vec![10i64; 40]
}

// ---------------------------------------------------------------------- 测试

#[test]
fn send_voice_valid_body_is_posted_and_marked_sent() {
    let server = FakeServer::start();
    let db = db_path("send-ok");
    let c = client(&server.url(), &db);
    c.login("alice".into(), "pw".into()).expect("login");

    let outcome = c
        .send_voice(
            "d-alice~bob".into(),
            "media-voice-1".into(),
            3200,
            valid_wave(),
            "idem-voice-1".into(),
        )
        .expect("send_voice");
    assert_eq!(outcome.state, OutboxState::Sent, "{}", outcome.error);
    assert!(!outcome.msg_id.is_empty());

    let bodies = server.sent_bodies();
    assert_eq!(bodies.len(), 1);
    let b = &bodies[0];
    assert_eq!(b["kind"], "voice");
    assert_eq!(b["media_id"], "media-voice-1");
    assert_eq!(b["duration_ms"], 3200);
    assert_eq!(b["waveform"].as_array().expect("waveform").len(), 40);
    assert_eq!(b["idempotency_key"], "idem-voice-1");
}

#[test]
fn send_voice_rejects_invalid_arguments_before_network() {
    let server = FakeServer::start();
    let db = db_path("send-bad");
    let c = client(&server.url(), &db);

    let bad_duration = [0i64, 60_001];
    for d in bad_duration {
        assert!(
            c.send_voice("c".into(), "m".into(), d, valid_wave(), "k".into())
                .is_err(),
            "duration={d} 必须在本地被拒"
        );
    }
    let bad_wave = [vec![0i64; 39], vec![101i64; 40], vec![-1i64; 40]];
    for w in bad_wave {
        assert!(c
            .send_voice("c".into(), "m".into(), 1000, w, "k".into())
            .is_err());
    }
    assert!(c
        .send_voice(String::new(), "m".into(), 1000, valid_wave(), "k".into())
        .is_err());
    assert!(c
        .send_voice("c".into(), String::new(), 1000, valid_wave(), "k".into())
        .is_err());
    assert!(c
        .send_voice("c".into(), "m".into(), 1000, valid_wave(), String::new())
        .is_err());

    assert_eq!(server.send_count(), 0, "本地校验失败不得发请求");
}

#[test]
fn history_voice_row_maps_to_chat_message_fields() {
    let server = FakeServer::start();
    let db = db_path("history-voice");
    let c = client(&server.url(), &db);
    c.login("alice".into(), "pw".into()).expect("login");

    let page = c.history("d-alice~bob".into(), 0, 50).expect("history");
    assert_eq!(page.messages.len(), 1);
    let m = &page.messages[0];
    assert_eq!(m.kind, "voice");
    assert_eq!(m.media_id, "media-voice-1");
    assert_eq!(m.duration_ms, 3200);
    assert_eq!(m.waveform.len(), 40);
    assert!(m.waveform.iter().all(|v| (0..=100).contains(v)));
    // voice 不生成 `[voice]` 占位文本：气泡由波形/时长渲染。
    assert!(m.text.is_empty(), "voice 文本应为空，实际 {:?}", m.text);
}

#[test]
fn media_upload_begin_voice_passes_duration_and_waveform() {
    let fake = FakeHttp::start(r#"{"upload_id":"up-voice-1","chunk_size":524288}"#);
    let db = db_path("begin-voice");
    let c = client(&fake.url(), &db);

    let session = c
        .media_upload_begin_voice(
            "v.m4a".into(),
            1234,
            "audio/mp4".into(),
            "digest-abc".into(),
            2500,
            valid_wave(),
        )
        .expect("begin_voice");
    assert_eq!(session.upload_id, "up-voice-1");
    assert_eq!(session.purpose, "voice");
    assert_eq!(session.part_size, 524288);

    let req = fake.last().expect("begin request");
    assert_eq!(req.method, "POST");
    assert_eq!(req.path, "/api/v1/uploads");
    let body: Value = serde_json::from_str(&req.body_string()).expect("json");
    assert_eq!(body["purpose"], "voice");
    assert_eq!(body["duration_ms"], 2500);
    assert_eq!(body["waveform"].as_array().expect("wave").len(), 40);
    assert_eq!(body["mime"], "audio/mp4");
}

#[test]
fn media_upload_complete_voice_passes_meta() {
    let fake = FakeHttp::start(r#"{"media_id":"media-voice-2","object_id":"media-voice-2"}"#);
    let db = db_path("complete-voice");
    let c = client(&fake.url(), &db);

    let result = c
        .media_upload_complete_voice("up-voice-1".into(), "digest-abc".into(), 4000, valid_wave())
        .expect("complete_voice");
    assert_eq!(result.media_id, "media-voice-2");

    let req = fake.last().expect("complete request");
    assert!(req.path.ends_with("/api/v1/uploads/up-voice-1/complete"));
    let body: Value = serde_json::from_str(&req.body_string()).expect("json");
    assert_eq!(body["duration_ms"], 4000);
    assert_eq!(body["waveform"].as_array().expect("wave").len(), 40);
}

#[test]
fn media_upload_voice_rejects_bad_meta_before_http() {
    let fake = FakeHttp::start(r#"{"upload_id":"up-x"}"#);
    let db = db_path("media-bad");
    let c = client(&fake.url(), &db);

    assert!(c
        .media_upload_begin_voice(
            "v.m4a".into(),
            10,
            "audio/mp4".into(),
            "".into(),
            0,
            valid_wave()
        )
        .is_err());
    assert!(c
        .media_upload_begin_voice(
            "v.m4a".into(),
            10,
            "audio/mp4".into(),
            "".into(),
            1000,
            vec![0; 39]
        )
        .is_err());
    assert!(c
        .media_upload_complete_voice("up-x".into(), "".into(), 60_001, valid_wave())
        .is_err());
    assert!(fake.requests().is_empty(), "非法元数据不得发 HTTP");
}
