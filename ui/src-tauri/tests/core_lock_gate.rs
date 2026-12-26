//! P2-7：应用锁对 `core_subscribe` 补发与 `emit_core` 实时推送通道的闸门。
//!
//! 锁真值与 `core_dispatch` 共用 `CoreState::is_locked`；本文件钉死三条安全语义：
//!
//! 1. 锁定态 `core_subscribe` 不回放 journal/持久化历史，回执 `gap=true,
//!    reason="locked"` 且游标原样回显（不推进补发水位）；
//! 2. 锁定态 `emit_core` 只放行锁屏/登录必需事件（session/qr/app.connection），
//!    消息/会话/好友等敏感事件只记录不推送；
//! 3. 解锁后用原游标重订阅能补齐锁内事件（无静默漏事件），实时推送恢复。
//!
//! 事件由真实生产者 [`forward_inbound`] 产生；锁态直接置 `CoreState.lock`
//! （集成测试走 pub 字段，生产迁移走 `security.lock`/`unlock` action）。

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tauri::{Listener as _, Manager as _};
use wxlike_ui_lib::core_bridge::{emit_core, forward_inbound, subscribe, CoreState};

type MockApp = tauri::App<tauri::test::MockRuntime>;
type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

fn boot() -> (MockApp, MockHandle) {
    let app = tauri::test::mock_app();
    app.manage(CoreState::new());
    let handle = app.handle().clone();
    (app, handle)
}

/// 直接置锁态（集成测试无 `#[cfg(test)]` 的 `set_locked_for_test`，用 pub 字段）。
fn set_locked(core: &CoreState, locked: bool) {
    core.lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .locked = locked;
}

fn inbound(msg: &str, seq: u64, conv: &str, sender: &str) -> Value {
    json!({
        "conv_id": conv, "kind": "text", "text": msg, "seq": seq,
        "sent_at_ms": 1_700_000_000_000i64 + seq as i64,
        "msg_id": format!("m-{seq}"), "sender": sender,
    })
}

fn wire_of(payload: &Value) -> wxlike_core::Envelope {
    wxlike_core::Envelope::direct(
        payload["conv_id"].as_str().unwrap_or_default(),
        payload["sender"].as_str().unwrap_or_default(),
        vec![],
        payload["seq"].as_u64().unwrap_or_default(),
        payload["text"].as_str().unwrap_or_default(),
    )
}

fn forward_text(handle: &MockHandle, payload: &Value, me: Option<&str>) {
    forward_inbound(handle, &wire_of(payload), payload, me);
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Value>>>);

impl Capture {
    fn attach(&self, handle: &MockHandle) -> tauri::EventId {
        let sink = self.0.clone();
        handle.listen("core://event", move |event| {
            if let Ok(envelope) = serde_json::from_str::<Value>(event.payload()) {
                sink.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(envelope);
            }
        })
    }

    fn len(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    fn types(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|e| e["event_type"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn tail_from(&self, skip: usize) -> Vec<Value> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .skip(skip)
            .cloned()
            .collect()
    }

    fn last_cursor(&self) -> String {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last()
            .and_then(|e| e["cursor"]["cursor"].as_str())
            .unwrap_or_else(|| panic!("信封要带 cursor 字段"))
            .to_string()
    }
}

fn event_text(envelope: &Value) -> Option<&str> {
    envelope["payload"]["body"]["text"]
        .as_str()
        .or_else(|| envelope["payload"]["last_preview"].as_str())
}

/// 锁定态带旧游标订阅：零历史补发、gap=locked、游标原样回显、不向 webview emit。
#[test]
fn locked_subscribe_replays_nothing_and_reports_locked_gap() {
    let (_app, handle) = boot();
    let capture = Capture::default();
    let _id = capture.attach(&handle);
    forward_text(&handle, &inbound("锁定前消息", 1, "d-a~b", "b"), Some("a"));
    let cursor = capture.last_cursor();
    let core = handle.state::<CoreState>();
    set_locked(&core, true);

    let reply = subscribe(
        &handle,
        &core,
        Some(json!({ "stream_id": "core", "cursor": cursor })),
    );
    assert_eq!(reply["subscribed"], json!(true), "回执: {reply}");
    assert_eq!(reply["replayed"], json!(0), "锁定态不得补发历史: {reply}");
    assert_eq!(reply["gap"], json!(true));
    assert_eq!(reply["reason"], json!("locked"));
    assert_eq!(reply["locked"], json!(true));
    assert_eq!(
        reply["cursor"]["cursor"],
        json!(cursor),
        "锁定回执必须原样回显游标，不得推进到被跳过事件之后"
    );
    assert_eq!(capture.len(), 2, "锁定订阅不得 emit 任何历史事件");

    // 冷订阅（无游标）同样安全：回执形状完整、零补发、给基线游标。
    let fresh = subscribe(&handle, &core, None);
    assert_eq!(fresh["replayed"], json!(0));
    assert_eq!(fresh["gap"], json!(true));
    assert_eq!(fresh["reason"], json!("locked"));
    assert!(fresh["cursor"]["cursor"].as_str().is_some());
    assert_eq!(capture.len(), 2);
}

/// 锁定态订阅不推进补发去重水位；解锁后用同一游标重订阅能补齐锁内事件。
#[test]
fn locked_subscribe_keeps_cursor_then_unlock_resumes() {
    let (_app, handle) = boot();
    let capture = Capture::default();
    let _id = capture.attach(&handle);
    forward_text(&handle, &inbound("第一条", 1, "d-a~b", "b"), Some("a"));
    let cursor = capture.last_cursor();
    let core = handle.state::<CoreState>();
    set_locked(&core, true);

    // 锁内入站：实时推送被闸门拦截（capture 不增长），但 journal 照常记录。
    forward_text(&handle, &inbound("锁内消息", 2, "d-a~b", "b"), Some("a"));
    assert_eq!(capture.len(), 2);

    // 锁内重订一次（模拟 webview 刷新）：零补发、不推进 resumed 水位。
    let locked_reply = subscribe(
        &handle,
        &core,
        Some(json!({ "stream_id": "core", "cursor": cursor.clone() })),
    );
    assert_eq!(locked_reply["reason"], json!("locked"));
    assert_eq!(locked_reply["replayed"], json!(0));

    set_locked(&core, false);
    let reply = subscribe(
        &handle,
        &core,
        Some(json!({ "stream_id": "core", "cursor": cursor })),
    );
    assert_eq!(
        reply["gap"],
        json!(false),
        "同进程 journal 应可补齐: {reply}"
    );
    assert_eq!(
        reply["replayed"],
        json!(2),
        "一条入站 = message+conversation 两个事件"
    );
    let replayed = capture.tail_from(2);
    let texts: Vec<&str> = replayed.iter().filter_map(event_text).collect();
    assert!(
        texts.contains(&"锁内消息"),
        "解锁后重订阅必须补发锁内消息，实际: {texts:?}"
    );
}

/// 锁定态 emit_core：敏感业务事件不推送；锁屏/登录/连接必需流放行；解锁恢复。
#[test]
fn locked_emit_blocks_sensitive_events_but_allows_lock_streams() {
    let (_app, handle) = boot();
    let capture = Capture::default();
    let _id = capture.attach(&handle);
    let core = handle.state::<CoreState>();
    set_locked(&core, true);

    // 真实生产者：锁内消息/会话事件必须被拦截。
    forward_text(&handle, &inbound("锁内消息", 1, "d-a~b", "b"), Some("a"));
    assert_eq!(
        capture.len(),
        0,
        "锁定态 message.created/conversation.upsert 不得推送"
    );

    // 锁屏必需流放行。
    emit_core(
        &handle,
        "session.state",
        "session",
        json!({ "phase": "locked" }),
    );
    emit_core(
        &handle,
        "qr.state",
        "ticket-1",
        json!({ "state": "WAITING" }),
    );
    emit_core(
        &handle,
        "app.connection",
        "connection",
        json!({ "state": "online" }),
    );
    assert_eq!(capture.len(), 3, "session/qr/app.connection 锁屏流应放行");
    let types = capture.types();
    assert!(types.contains(&"session.state".to_string()));
    assert!(types.contains(&"qr.state".to_string()));
    assert!(types.contains(&"app.connection".to_string()));

    // 其它敏感/未知事件 fail-closed 拒绝（含资金 commerce、好友、群、快捷键等）。
    for event_type in [
        "contact.updated",
        "group.members.updated",
        "preferences.updated",
        "search.invalidated",
        "commerce.transfer.create",
        "platform.shortcut",
        "unknown.event",
    ] {
        emit_core(&handle, event_type, "agg", json!({}));
    }
    assert_eq!(capture.len(), 3, "未登记事件锁定态一律不得推送");

    // 解锁后实时推送恢复。
    set_locked(&core, false);
    forward_text(&handle, &inbound("解锁后消息", 2, "d-a~b", "b"), Some("a"));
    assert_eq!(capture.len(), 5, "解锁后 message+conversation 应恢复推送");
}
