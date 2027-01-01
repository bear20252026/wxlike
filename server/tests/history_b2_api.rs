//! B2 HTTP 面：秘密聊天密文、typing、已读回执、合并转发。
//!
//! 这些端点与普通 `send` 共用 hub 入站路径，但各自有独立的输入边界；
//! 测试锁定形状校验、鉴权与落库/瞬态语义，不依赖任何桌面 QUIC 旧路径。

use std::time::Duration;

use wxlike_server::{start_stack, StackOptions};

struct TestStack {
    http: String,
    quic: std::net::SocketAddr,
    hub: wxlike_net::HubHandle,
}

async fn boot() -> TestStack {
    let stack = start_stack(StackOptions::test_in_memory()).await.unwrap();
    TestStack {
        http: format!("http://{}", stack.http_addr),
        quic: stack.quic_addr,
        hub: stack.hub.clone(),
    }
}

fn register(stack: &TestStack, name: &str) -> (String, String) {
    let reply: serde_json::Value = ureq::post(&format!("{}/api/register", stack.http))
        .send_json(serde_json::json!({"name": name, "password": "pw"}))
        .unwrap()
        .body_mut()
        .read_json()
        .unwrap();
    (
        reply["user_id"].as_str().unwrap().to_string(),
        reply["token"].as_str().unwrap().to_string(),
    )
}

fn auth(token: &str) -> String {
    format!("Bearer {token}")
}

fn befriend(stack: &TestStack, a_tok: &str, b_uid: &str, b_tok: &str) {
    ureq::post(&format!("{}/api/friends/requests", stack.http))
        .header("Authorization", &auth(a_tok))
        .send_json(serde_json::json!({"to_user_id": b_uid, "message": ""}))
        .unwrap();
    let incoming: serde_json::Value =
        ureq::get(&format!("{}/api/friends/requests/incoming", stack.http))
            .header("Authorization", &auth(b_tok))
            .call()
            .unwrap()
            .body_mut()
            .read_json()
            .unwrap();
    let id = incoming[0]["id"].as_str().unwrap().to_string();
    ureq::post(&format!("{}/api/friends/requests/{id}/accept", stack.http))
        .header("Authorization", &auth(b_tok))
        .send_empty()
        .unwrap();
}

fn post_json(
    stack: &TestStack,
    path: &str,
    token: &str,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    let res = ureq::post(&format!("{}{path}", stack.http))
        .header("Authorization", &auth(token))
        .send_json(body);
    match res {
        Ok(mut resp) => {
            let status = resp.status().as_u16();
            let body = resp
                .body_mut()
                .read_json()
                .unwrap_or(serde_json::Value::Null);
            (status, body)
        }
        Err(ureq::Error::StatusCode(code)) => (code, serde_json::Value::Null),
        Err(e) => panic!("transport error: {e}"),
    }
}

async fn wait_bound(stack: &TestStack, n: usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while stack.hub.online_users().await < n {
        assert!(
            std::time::Instant::now() < deadline,
            "hub never bound {n} users"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secret_typing_read_receipt_and_merge_forward_are_wired() {
    let stack = boot().await;
    let (alice, alice_tok) = register(&stack, "b2-alice");
    let (bob, bob_tok) = register(&stack, "b2-bob");
    befriend(&stack, &alice_tok, &bob, &bob_tok);
    let conv_id = wxlike_platform::direct_conv_id(&alice, &bob);

    let bob_client = wxlike_transport_client::Client::connect(stack.quic, "localhost", &bob_tok)
        .await
        .unwrap();
    wait_bound(&stack, 1).await;

    // 先发一条普通文本作为已读回执/合并转发的目标。
    let (status, sent) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/send"),
        &alice_tok,
        serde_json::json!({"text": "hello b2", "idempotency_key": "b2-send-1"}),
    );
    assert_eq!(status, 200, "{sent}");
    let msg_id = sent["msg_id"].as_str().expect("msg_id").to_string();

    // typing：瞬态 200，不落库。
    let (status, typing) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/typing"),
        &alice_tok,
        serde_json::json!({}),
    );
    assert_eq!(status, 200, "{typing}");
    assert_eq!(typing["accepted"], true);
    assert_eq!(typing["transient"], true);

    // 已读回执：目标必须属于本会话。
    let (status, receipt) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/receipt/read"),
        &bob_tok,
        serde_json::json!({"msg_id": msg_id}),
    );
    assert_eq!(status, 200, "{receipt}");
    assert_eq!(receipt["acknowledged"], true);

    // 秘密聊天密文：只接受密封信封，同幂等键重放稳定返回同一个 msg_id。
    let secret_body = serde_json::json!({
        "peer": bob,
        "sender_device": "device-alice-1",
        "pre_key": false,
        "body": "opaque-ciphertext-blob",
        "idempotency_key": "b2-secret-1",
    });
    let (status, secret) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/secret/send"),
        &alice_tok,
        secret_body.clone(),
    );
    assert_eq!(status, 200, "{secret}");
    assert_eq!(secret["accepted"], true);
    let secret_id = secret["msg_id"]
        .as_str()
        .expect("secret msg_id")
        .to_string();
    let (status, replay) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/secret/send"),
        &alice_tok,
        secret_body,
    );
    assert_eq!(status, 200, "{replay}");
    assert_eq!(replay["msg_id"], secret_id);

    // 缺 peer / 非会话对端必须拒绝，不能静默当普通消息。
    let (status, _) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/secret/send"),
        &alice_tok,
        serde_json::json!({"peer": "", "sender_device": "dev", "pre_key": false, "body": "x"}),
    );
    assert_eq!(status, 422);
    let (status, _) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/secret/send"),
        &alice_tok,
        serde_json::json!({"peer": "mallory", "sender_device": "dev", "pre_key": false, "body": "x"}),
    );
    assert_eq!(status, 400);

    // 合并不转发：按 msg_id 从归档取权威快照，同幂等键同 msg_id。
    let merge_body = serde_json::json!({
        "to_conv": conv_id,
        "msg_ids": [msg_id],
        "idempotency_key": "b2-merge-1",
    });
    let (status, merged) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/forward/merge"),
        &alice_tok,
        merge_body.clone(),
    );
    assert_eq!(status, 200, "{merged}");
    assert_eq!(merged["forwarded"], true);
    assert_eq!(merged["merged"], 1);
    let merged_id = merged["msg_id"].as_str().expect("merge msg_id").to_string();
    let (status, merged_replay) = post_json(
        &stack,
        &format!("/api/conv/{conv_id}/forward/merge"),
        &alice_tok,
        merge_body,
    );
    assert_eq!(status, 200, "{merged_replay}");
    assert_eq!(merged_replay["msg_id"], merged_id);

    tokio::time::sleep(Duration::from_millis(300)).await;
    let page: serde_json::Value = ureq::get(&format!(
        "{}/api/history/{conv_id}?before_seq=0&limit=50",
        stack.http
    ))
    .header("Authorization", &auth(&alice_tok))
    .call()
    .unwrap()
    .body_mut()
    .read_json()
    .unwrap();
    let messages = page["messages"].as_array().expect("messages");
    assert!(
        messages
            .iter()
            .any(|m| m["kind"] == "e2ee.dm" && m["payload"]["body"] == "opaque-ciphertext-blob"),
        "secret ciphertext not stored as e2ee.dm: {page}"
    );
    assert!(
        messages.iter().any(|m| m["kind"] == "msg.merge"),
        "merge forward card not in history: {page}"
    );
    let _ = bob_client;
}
