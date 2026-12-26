//! Task 2 目标②回归：发送幂等键在 HTTP / QUIC 双通道与 outbox 重试/重启间保持稳定。
//!
//! 本地可跑（无网络、无 Tauri 运行时）的部分：
//! 1. HTTP wire body 必须**字面携带**请求级幂等键（空白/缺失不编造）；
//! 2. HTTP→QUIC 回退派生的稳定 `msg_id` 与服务端 `idempotent_msg_id` 同算法、
//!    同 key 多次派生完全一致（硬编码向量钉死，不许只断计数）；
//! 3. 歧义超时「先查后发」裁决表；
//! 4. outbox 模拟「发送成功但响应丢失 → 重发」与「进程重启恢复 → 重发」：
//!    同一稳定 task_id / 同一字面 key，持久层始终只有一条任务。
//!
//! 真实服务端去重与 HTTP→QUIC 跨通道回退由文件末尾 `#[tokio::test]` 覆盖
//! （需真 server 栈，本地 FUSE 盘链接大测试二进制易卡死，重验证推 CI）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

mod support;

use tauri::Manager as _;
use wxlike_ui_lib::core_bridge::{
    decide_http_idem_replay, messaging_quic_fallback_msg_id, messaging_send_wire_body,
    HttpIdemReplayDecision,
};

const KEY: &str = "k-1";
const USER: &str = "u1";
const CONV: &str = "c1";
/// `SHA256("k-1" || "u1" || "c1")` 前 16 字节的 hex（与服务端派生算法一致）。
const EXPECTED_QUIC_MSG_ID_HEX: &str = "6ea9f94f0b0e11584865937a0a2a0d1d";

fn hex16(id: &[u8; 16]) -> String {
    let mut s = String::with_capacity(32);
    for b in id {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn temp_db(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "wxlike-store-idem-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join("outbox.db")
}

// ---- 1. HTTP wire body 字面携带幂等键 -------------------------------------

#[test]
fn http_wire_body_carries_exact_idempotency_key() {
    let text = messaging_send_wire_body("text", "你好", "", Some(KEY)).expect("text wire");
    assert_eq!(
        text["idempotency_key"].as_str(),
        Some(KEY),
        "文本 HTTP body 必须字面带 key，不能只在内存里"
    );

    let image = messaging_send_wire_body("image", "", "media-9", Some(KEY)).expect("image wire");
    assert_eq!(image["idempotency_key"].as_str(), Some(KEY));
    assert_eq!(image["media_id"].as_str(), Some("media-9"));

    // 空白键被规整为缺失，绝不替调用方编造。
    let blank = messaging_send_wire_body("text", "x", "", Some("   ")).expect("blank wire");
    assert!(
        blank.get("idempotency_key").is_none(),
        "空白 key 不得写入 body"
    );
    let none = messaging_send_wire_body("text", "x", "", None).expect("none wire");
    assert!(none.get("idempotency_key").is_none());
}

// ---- 2. QUIC 回退身份稳定且与服务端同算法 ----------------------------------

#[test]
fn quic_fallback_msg_id_is_stable_and_matches_server_derivation() {
    let first = messaging_quic_fallback_msg_id(KEY, USER, CONV);
    let second = messaging_quic_fallback_msg_id(KEY, USER, CONV);
    assert_eq!(hex16(&first), EXPECTED_QUIC_MSG_ID_HEX);
    assert_eq!(
        first, second,
        "同一逻辑消息重试/回退必须复用同一 QUIC msg_id"
    );

    // key / user / conv 任一变化都必须得到不同身份，避免把两条消息误并。
    assert_ne!(
        first,
        messaging_quic_fallback_msg_id("k-2", USER, CONV),
        "不同 key 不得派生同一 msg_id"
    );
    assert_ne!(
        first,
        messaging_quic_fallback_msg_id(KEY, "u2", CONV),
        "不同发送者不得派生同一 msg_id"
    );
    assert_ne!(
        first,
        messaging_quic_fallback_msg_id(KEY, USER, "c2"),
        "不同会话不得派生同一 msg_id"
    );
}

// ---- 3. 歧义超时「先查后发」裁决表 -----------------------------------------

#[test]
fn replay_decision_table_matches_confirm_then_fallback() {
    assert_eq!(
        decide_http_idem_replay(true, false),
        HttpIdemReplayDecision::Accepted,
        "同键重放成功 = 服务端已确认，不再回退"
    );
    assert_eq!(
        decide_http_idem_replay(false, true),
        HttpIdemReplayDecision::Rejected,
        "服务端明确拒绝（如同键异参 409）不得回退 QUIC 绕过幂等"
    );
    assert_eq!(
        decide_http_idem_replay(false, false),
        HttpIdemReplayDecision::QuicFallback,
        "仍传输失败才允许 QUIC 回退"
    );
}

// ---- 4. 响应丢失 → 重发：outbox 同 task_id/key，只留一条 -------------------

#[test]
fn outbox_ambiguous_response_lost_retry_keeps_single_task_and_same_key() {
    let path = temp_db("lost-response");
    let outbox = wxlike_client_core::outbox_kernel::Outbox::open(Some(&path.to_string_lossy()))
        .expect("open");
    let msg_id = hex16(&messaging_quic_fallback_msg_id(KEY, USER, CONV));
    let payload = serde_json::json!({
        "idempotency_key": KEY,
        "msg_id": msg_id,
        "kind": "text",
        "text": "响应丢失后重发",
    });
    let now = 1_900_000_000_000_i64;

    // 首次入队并「发送」，但响应丢失：不 mark_sent，任务仍 pending。
    outbox
        .enqueue_with_id(&msg_id, CONV, "text", &payload, now)
        .expect("enqueue first");
    // 重发：同一稳定 task_id 再次入队（ON CONFLICT DO NOTHING），不得产生第二条。
    outbox
        .enqueue_with_id(&msg_id, CONV, "text", &payload, now)
        .expect("enqueue retry");

    let due = outbox.due(now + 1, 10).expect("due");
    assert_eq!(due.len(), 1, "响应丢失重发后 outbox 必须只有一条任务");
    let task = &due[0];
    assert_eq!(
        task.task_id, msg_id,
        "重发必须复用同一 task_id（=派生 msg_id）"
    );
    assert_eq!(
        task.payload["idempotency_key"].as_str(),
        Some(KEY),
        "重发任务必须携带同一字面幂等键"
    );
    assert_eq!(task.payload["msg_id"].as_str(), Some(msg_id.as_str()));
    assert_eq!(outbox.pending_count().expect("count"), 1);
}

// ---- 5. 进程重启 → outbox 恢复 → 重发：身份与 key 跨进程不变 ----------------

#[test]
fn outbox_restart_recovery_reuses_same_task_id_and_key() {
    let path = temp_db("restart");
    let msg_id = hex16(&messaging_quic_fallback_msg_id(KEY, USER, CONV));
    let payload = serde_json::json!({
        "idempotency_key": KEY,
        "msg_id": msg_id,
        "kind": "text",
        "text": "重启后恢复重发",
    });
    let now = 1_900_000_000_000_i64;

    {
        let outbox = wxlike_client_core::outbox_kernel::Outbox::open(Some(&path.to_string_lossy()))
            .expect("open");
        outbox
            .enqueue_with_id(&msg_id, CONV, "text", &payload, now)
            .expect("enqueue");
        assert_eq!(outbox.pending_count().expect("count"), 1);
    } // drop：模拟进程退出，连接关闭、数据落盘。

    // 「新进程」重新打开同一 outbox 文件。
    let reopened = wxlike_client_core::outbox_kernel::Outbox::open(Some(&path.to_string_lossy()))
        .expect("reopen");
    let due = reopened.due(now + 1, 10).expect("due after restart");
    assert_eq!(due.len(), 1, "重启恢复后不得重复入队");
    assert_eq!(due[0].task_id, msg_id, "重启后 task_id 必须与重启前一致");
    assert_eq!(
        due[0].payload["idempotency_key"].as_str(),
        Some(KEY),
        "重启恢复的任务必须保留同一字面幂等键"
    );

    // 恢复后发送成功并标记，再重启也不会重发。
    reopened.mark_sent(&msg_id).expect("mark sent");
    drop(reopened);
    let again = wxlike_client_core::outbox_kernel::Outbox::open(Some(&path.to_string_lossy()))
        .expect("reopen 2");
    assert_eq!(again.pending_count().expect("count after sent"), 0);
    assert!(again.due(now + 1, 10).expect("due empty").is_empty());
}

// ---- 6. CI 真实链路：同键两次 dispatch 只产生一条对端消息 ------------------
//
// 本地 FUSE 盘链接大测试二进制易卡死，此用例主要在 CI 运行；`cargo check --tests`
// 会做类型检查。它走真 server 栈 + 真 Tauri dispatch（与 core_bridge_e2e 同夹具）。

static REQ_SEQ: AtomicU64 = AtomicU64::new(0);

fn call_with_key(
    app: &tauri::AppHandle<tauri::test::MockRuntime>,
    action: &str,
    params: serde_json::Value,
    key: Option<&str>,
) -> serde_json::Value {
    let handle = app.clone();
    let seq = REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let request = wxlike_ui_lib::core_bridge::CoreRequest {
        action_id: action.to_string(),
        request_id: format!("idem-{action}-{seq}"),
        idempotency_key: key.map(str::to_string),
        params,
    };
    std::thread::spawn(move || {
        let state = handle.state::<wxlike_ui_lib::AppState>();
        let core = handle.state::<wxlike_ui_lib::core_bridge::CoreState>();
        serde_json::to_value(wxlike_ui_lib::core_bridge::dispatch(
            &handle, &state, &core, request,
        ))
        .expect("dispatch serialize")
    })
    .join()
    .expect("dispatch thread")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ci_same_key_retry_produces_single_message_and_same_msg_id() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (http, quic, _platform) = support::stack().await;
    let data_dir = std::env::temp_dir().join(format!(
        "wxlike-store-idem-e2e-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    std::fs::create_dir_all(&data_dir).expect("data dir");
    // 必须在任何 AppState::new 之前设置：本地库/去重存储目录在构造时解析。
    std::env::set_var("WXLIKE_DATA_DIR", &data_dir);

    let bob = wxlike_ui_lib::AppState::new(&http);
    let bob_id = bob.register("bob_idem", "pw").expect("bob register")["user_id"]
        .as_str()
        .expect("bob id")
        .to_string();
    bob.connect_hub(
        &quic.to_string(),
        &bob.auth_token().expect("bob token"),
        &support::pins(),
    )
    .expect("bob hub");

    let app = tauri::test::mock_app();
    app.manage(wxlike_ui_lib::AppState::new(&http));
    app.manage(wxlike_ui_lib::core_bridge::CoreState::new());
    let handle = app.handle();
    handle
        .state::<wxlike_ui_lib::AppState>()
        .register("alice_idem", "pw")
        .expect("alice register");
    let login = call_with_key(
        handle,
        "identity.session.login",
        serde_json::json!({"username": "alice_idem", "password": "pw"}),
        None,
    );
    let login_v = serde_json::to_value(login).expect("login value");
    assert_eq!(login_v["data"]["phase"], "authenticated");
    let alice_id = login_v["data"]["account"]["user_id"]
        .as_str()
        .expect("alice id")
        .to_string();

    handle
        .state::<wxlike_ui_lib::AppState>()
        .friend_request(&bob_id, "idem")
        .expect("friend request");
    let incoming = bob.friend_requests_incoming().expect("incoming");
    let rid = incoming[0]["id"].as_str().expect("rid").to_string();
    bob.friend_accept(&rid).expect("accept");
    let alice_ref = handle.state::<wxlike_ui_lib::AppState>();
    for who in [alice_ref.inner(), &bob] {
        while let Ok(Ok(Some(_))) =
            tokio::time::timeout(std::time::Duration::from_millis(150), who.next_event()).await
        {
        }
    }

    let ensure = call_with_key(
        handle,
        "messaging.conversation.ensure",
        serde_json::json!({"user_id": bob_id}),
        None,
    );
    let conv_id = serde_json::to_value(ensure).expect("ensure")["data"]["conv_id"]
        .as_str()
        .expect("conv id")
        .to_string();
    assert_eq!(conv_id, wxlike_ui_lib::direct_conv_id(&alice_id, &bob_id));

    let params = serde_json::json!({
        "conv_id": conv_id,
        "body": {"kind": "text", "text": "幂等重试只产生一条"},
        "client_msg_id": "c-idem-1",
    });
    let first = call_with_key(handle, "messaging.send", params.clone(), Some(KEY));
    let second = call_with_key(handle, "messaging.send", params, Some(KEY));
    let first_v = serde_json::to_value(first).expect("first");
    let second_v = serde_json::to_value(second).expect("second");
    let m1 = first_v["data"]["msg_id"].as_str().expect("m1");
    let m2 = second_v["data"]["msg_id"].as_str().expect("m2");
    assert!(!m1.is_empty());
    assert_eq!(m1, m2, "同键重发必须返回同一 msg_id");

    // 对端只应收到一条匹配消息（真 server 幂等 / 客户端去重任一兜底都不得重复）。
    // 轮询到截止时间：超时/None 都继续，避免事件晚到导致漏数。
    let mut received = 0u32;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        let ev =
            tokio::time::timeout(std::time::Duration::from_millis(400), bob.next_event()).await;
        if let Ok(Ok(Some(v))) = ev {
            if v["conv_id"].as_str() == Some(conv_id.as_str())
                && v["text"].as_str().is_some_and(|t| t.contains("幂等重试"))
            {
                received += 1;
            }
        }
    }
    assert_eq!(received, 1, "同键两次发送对端只能收到一条消息");
}

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
