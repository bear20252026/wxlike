//! B2 桌面单路径 + 新 Session E2E：登录态建立后，桌面 `AppState` 只通过共享
//! `client_core::Session`（其 `HttpTransport` 与桌面读路径共用同一个传输）
//! 发出 typing / 已读回执 / 合并转发 / 秘密聊天密文，服务端真实 in-process 栈
//! 落库到历史；不再经过旧 QUIC/HTTP 发送路径。

use std::time::Duration;

use serde_json::json;
use wxlike_ui_lib::AppState;

fn unique_dir(tag: &str) -> std::path::PathBuf {
    let uniq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "wxlike-session-b2-{tag}-{}-{uniq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn wait_session_ready(state: &AppState, conv: &str, who: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut last = String::new();
    loop {
        match state.send_typing(conv, vec![]) {
            Ok(()) => return,
            Err(err) => last = err,
        }
        let _ = &last;
        if std::time::Instant::now() >= deadline {
            panic!("{who} client-core session 未在期限内就绪：{last}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn desktop_session_b2_actions_hit_real_stack() {
    let stack = wxlike_server::start_stack(wxlike_server::StackOptions::test_in_memory())
        .await
        .unwrap();
    let http = format!("http://{}", stack.http_addr);

    let dir_a = unique_dir("alice");
    let dir_b = unique_dir("bob");
    let alice = AppState::new(&http);
    let bob = AppState::new(&http);
    alice.local_open(&dir_a.join("client.db")).unwrap();
    bob.local_open(&dir_b.join("client.db")).unwrap();

    let alice_id = alice.register("b2-desktop-alice", "pw").unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    let bob_id = bob.register("b2-desktop-bob", "pw").unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    let alice_tok = alice.auth_token().expect("alice token");

    alice.friend_request(&bob_id, "hi").unwrap();
    let incoming = bob.friend_requests_incoming().unwrap();
    let req_id = incoming[0]["id"].as_str().unwrap().to_string();
    bob.friend_accept(&req_id).unwrap();
    let conv = wxlike_ui_lib::direct_conv_id(&alice_id, &bob_id);

    // 秘密聊天身份/预密钥走共享传输发布到服务端。
    bob.secret_enable().unwrap();
    alice.secret_enable().unwrap();

    alice.start_client_core_session(&dir_a);
    bob.start_client_core_session(&dir_b);

    // 普通文本经真实 HTTP 发一条，作为回执/合并转发的目标消息。
    let sent: serde_json::Value = ureq::post(&format!("{http}/api/conv/{conv}/send"))
        .header("Authorization", format!("Bearer {alice_tok}"))
        .send_json(json!({"text": "hello session", "idempotency_key": "b2-e2e-send-1"}))
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    let msg_id = sent["msg_id"].as_str().expect("msg_id").to_string();

    wait_session_ready(&alice, &conv, "alice");
    wait_session_ready(&bob, &conv, "bob");

    alice.send_typing(&conv, vec![bob_id.clone()]).unwrap();
    bob.send_read_receipt(&conv, &msg_id).unwrap();
    alice
        .merge_forward(
            &conv,
            vec![bob_id.clone()],
            &[json!({"conv_id": conv, "msg_id": msg_id})],
        )
        .unwrap();
    let accepted = alice
        .send_secret_text_status(
            &conv,
            vec![bob_id.clone()],
            "secret payload",
            Some("b2-e2e-secret-1"),
        )
        .unwrap();
    assert!(accepted, "在线 Session 应直接接受密文发送");

    // 轮询服务端历史，确认 Session 发的密文与合并转发卡真实落库。
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        let page: serde_json::Value =
            ureq::get(&format!("{http}/api/history/{conv}?before_seq=0&limit=100"))
                .header("Authorization", format!("Bearer {alice_tok}"))
                .call()
                .unwrap()
                .body_mut()
                .read_json()
                .unwrap();
        let messages = page["messages"].as_array().cloned().unwrap_or_default();
        let has_merge = messages.iter().any(|m| m["kind"] == "msg.merge");
        let has_secret = messages
            .iter()
            .any(|m| m["kind"] == "e2ee.dm" && m["payload"]["body"].is_string());
        if has_merge && has_secret {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Session 发送的消息未落库：merge={has_merge} secret={has_secret} page={page}"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
    }

    let _ = std::fs::remove_dir_all(&dir_a);
    let _ = std::fs::remove_dir_all(&dir_b);
}
