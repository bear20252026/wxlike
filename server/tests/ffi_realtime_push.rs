//! issue #571 方向 1 集成验收：Android FFI 的实时长连接（纯客户端传输层）在
//! **不断轮询** 的情况下经既有 `EventSink` 回调收到服务端推送的入站消息。
//!
//! 测试打真实 `start_stack`（同一套 HTTP + WS 网关 + hub），流程：
//! 1. 两个真实 `WxlikeClient` 登录（Alice / Bob）；
//! 2. Alice `subscribe_events(EventSink)` + `start_realtime()`，等 `realtime.connected`；
//! 3. Bob 走正常业务发送路径发一条消息；
//! 4. Alice 的回调收到 `realtime.message`（含消息正文），期间不调用任何拉取接口。

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use wxlike_ffi::{EventSink, OutboxState, WxlikeClient};
use wxlike_server::{start_stack, Stack, StackOptions};

struct CapturedEvents {
    events: Mutex<Vec<String>>,
    signal: Condvar,
}

impl CapturedEvents {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            events: Mutex::new(Vec::new()),
            signal: Condvar::new(),
        })
    }

    fn push(&self, text: String) {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(text);
        self.signal.notify_all();
    }

    fn wait_for(
        &self,
        timeout: Duration,
        mut matches: impl FnMut(&Value) -> bool,
    ) -> Option<Value> {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let guard = self.events.lock().unwrap_or_else(|e| e.into_inner());
                for text in guard.iter() {
                    let Ok(value) = serde_json::from_str::<Value>(text) else {
                        continue;
                    };
                    if matches(&value) {
                        return Some(value);
                    }
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let remaining = deadline - now;
            let guard = self.events.lock().unwrap_or_else(|e| e.into_inner());
            let _ = self
                .signal
                .wait_timeout(guard, remaining.min(Duration::from_millis(200)));
        }
    }
}

struct RecordingSink {
    captured: Arc<CapturedEvents>,
}

impl EventSink for RecordingSink {
    fn on_event(&self, event_json: String) {
        self.captured.push(event_json);
    }
}

fn temp_db(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "wxlike-ffi-realtime-{}-{}-{}.db",
        std::process::id(),
        tag,
        wxlike_core::types::now_ms()
    ))
}

fn cleanup_db(path: &PathBuf) {
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    let _ = std::fs::remove_file(format!("{}-shm", path.display()));
}

/// 建立好友关系（直发双方须为好友）：请求 → 对方接受。
fn befriend(stack: &Stack, a: &str, a_tok: &str, b: &str, b_tok: &str) {
    let base = format!("http://{}", stack.http_addr);
    ureq::post(&format!("{base}/api/friends/requests"))
        .header("Authorization", &format!("Bearer {a_tok}"))
        .send_json(serde_json::json!({"to_user_id": b, "message": ""}))
        .unwrap();
    let incoming: Value = ureq::get(&format!("{base}/api/friends/requests/incoming"))
        .header("Authorization", &format!("Bearer {b_tok}"))
        .call()
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let id = incoming[0]["id"].as_str().unwrap().to_string();
    ureq::post(&format!("{base}/api/friends/requests/{id}/accept"))
        .header("Authorization", &format!("Bearer {b_tok}"))
        .send_empty()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ffi_realtime_pushes_message_event_without_polling() {
    let stack = start_stack(StackOptions::default()).await.unwrap();
    let base = format!("http://{}", stack.http_addr);

    let alice_db = temp_db("alice");
    let bob_db = temp_db("bob");
    let alice = WxlikeClient::new(base.clone(), alice_db.to_string_lossy().into_owned()).unwrap();
    let bob = WxlikeClient::new(base.clone(), bob_db.to_string_lossy().into_owned()).unwrap();

    let alice_info = alice.login("alice".into(), "pw".into()).unwrap();
    let bob_info = bob.login("bob".into(), "pw".into()).unwrap();
    alice.connect().unwrap();
    bob.connect().unwrap();
    let alice_tok = alice.session_token().unwrap();
    let bob_tok = bob.session_token().unwrap();
    befriend(
        &stack,
        &alice_info.user_id,
        &alice_tok,
        &bob_info.user_id,
        &bob_tok,
    );

    let captured = CapturedEvents::new();
    alice
        .subscribe_events(Box::new(RecordingSink {
            captured: captured.clone(),
        }))
        .unwrap();
    alice.start_realtime().unwrap();

    let connected = captured
        .wait_for(Duration::from_secs(10), |v| {
            v["kind"].as_str() == Some("realtime.connected")
        })
        .expect("realtime.connected 事件应在握手后推送");
    assert_eq!(
        connected["user_id"].as_str(),
        Some(alice_info.user_id.as_str())
    );
    assert!(alice.realtime_status().running);
    assert!(alice.realtime_status().connected);

    let conv = wxlike_platform::direct_conv_id(&alice_info.user_id, &bob_info.user_id);
    let outcome = bob
        .send_text(conv.clone(), "realtime push from bob".into())
        .unwrap();
    assert_eq!(outcome.state, OutboxState::Sent);

    let pushed = captured
        .wait_for(Duration::from_secs(10), |v| {
            v["kind"].as_str() == Some("realtime.message")
                && v["message"]["text"].as_str() == Some("realtime push from bob")
        })
        .expect("realtime.message 应经 EventSink 回调实时推送（不轮询）");
    assert_eq!(pushed["message"]["conv"].as_str(), Some(conv.as_str()));
    assert_eq!(
        pushed["message"]["sender"].as_str(),
        Some(bob_info.user_id.as_str())
    );
    assert_eq!(pushed["message"]["mine"].as_bool(), Some(false));

    alice.stop_realtime();
    assert!(!alice.realtime_status().running);
    assert!(!alice.realtime_status().connected);

    drop(alice);
    drop(bob);
    cleanup_db(&alice_db);
    cleanup_db(&bob_db);
}
