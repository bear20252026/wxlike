//! 历史三端点（单条读取 / 撤回 / 转发）的 `msg_id` 入参校验端到端。
//!
//! 收敛到 `parse_msg_id_hex` 后，三处必须保持同一契约：
//! * 非 hex 字符 → 400（`must be hex`）；
//! * 合法 hex 但不是 16 字节（32 字符）→ 400（`must be 16 bytes`）；
//! * 形状合法但库里没有 → 404（证明校验通过后才进存储查询，不会把合法 id 误拒）。
//!
//! 这些断言直接守在被收敛的三个 handler 上：若某一处退回手写校验、删掉长度检查
//! 或把合法 id 一律拒掉，本测试会红。

use std::time::Duration;

use serde_json::json;
use wxlike_core::Envelope;
use wxlike_server::{start_stack, StackOptions};
use wxlike_transport_client::Client;

struct TestStack {
    http: String,
    quic: std::net::SocketAddr,
}

async fn boot() -> TestStack {
    let stack = start_stack(StackOptions::test_in_memory()).await.unwrap();
    let t = TestStack {
        http: format!("http://{}", stack.http_addr),
        quic: stack.quic_addr,
    };
    // 保留 stack 到测试结束（HTTP 任务随进程测试生命周期）。
    std::mem::forget(stack);
    t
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

async fn connect(stack: &TestStack, user_id: &str) -> Client {
    Client::connect(stack.quic, "localhost", user_id)
        .await
        .unwrap()
}

async fn befriend(stack: &TestStack, _a: &str, a_tok: &str, b: &str, b_tok: &str) {
    ureq::post(&format!("{}/api/friends/requests", stack.http))
        .header("Authorization", &format!("Bearer {a_tok}"))
        .send_json(serde_json::json!({"to_user_id": b, "message": ""}))
        .unwrap();
    let incoming: serde_json::Value =
        ureq::get(&format!("{}/api/friends/requests/incoming", stack.http))
            .header("Authorization", &format!("Bearer {b_tok}"))
            .call()
            .unwrap()
            .body_mut()
            .read_json()
            .unwrap();
    let id = incoming[0]["id"].as_str().unwrap().to_string();
    ureq::post(&format!("{}/api/friends/requests/{id}/accept", stack.http))
        .header("Authorization", &format!("Bearer {b_tok}"))
        .send_empty()
        .unwrap();
}

async fn send_text(client: &Client, conv_id: &str, to: Vec<String>, text: &str) {
    let env = Envelope::direct(conv_id, client.user_id.clone(), to, 0, text);
    client.send(&env).await.unwrap();
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(500)).await;
}

fn get_status(base: &str, path: &str, token: Option<&str>) -> u16 {
    let mut req = ureq::get(&format!("{base}{path}"));
    if let Some(t) = token {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    match req.call() {
        Ok(r) => r.status().as_u16(),
        Err(ureq::Error::StatusCode(code)) => code,
        Err(e) => panic!("transport error: {e}"),
    }
}

fn post_status(base: &str, path: &str, token: Option<&str>, body: serde_json::Value) -> u16 {
    let mut req = ureq::post(&format!("{base}{path}"));
    if let Some(t) = token {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    match req.send_json(body) {
        Ok(r) => r.status().as_u16(),
        Err(ureq::Error::StatusCode(code)) => code,
        Err(e) => panic!("transport error: {e}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malformed_msg_id_rejected_at_history_endpoints() {
    let stack = boot().await;
    let (alice, alice_tok) = register(&stack, "msgid-alice");
    let (bob, bob_tok) = register(&stack, "msgid-bob");
    let conv_id = wxlike_platform::direct_conv_id(&alice, &bob);

    let alice_c = connect(&stack, &alice_tok).await;
    befriend(&stack, &alice, &alice_tok, &bob, &bob_tok).await;
    send_text(&alice_c, &conv_id, vec![bob.clone()], "seed").await;
    settle().await;

    let non_hex = "zzzz-not-hex";
    // 16 个 hex 字符 = 8 字节，不满足 16 字节定长 MsgId。
    let short_hex = "0123456789abcdef";
    // 32 个 hex 字符 = 16 字节，形状合法但库中不存在。
    let valid_missing = "0123456789abcdef0123456789abcdef";

    // GET /api/conv/{conv}/msg/{msg_id}
    assert_eq!(
        get_status(
            &stack.http,
            &format!("/api/conv/{conv_id}/msg/{non_hex}"),
            Some(&alice_tok)
        ),
        400,
        "非 hex msg_id 必须 400"
    );
    assert_eq!(
        get_status(
            &stack.http,
            &format!("/api/conv/{conv_id}/msg/{short_hex}"),
            Some(&alice_tok)
        ),
        400,
        "短 hex msg_id 必须 400"
    );
    assert_eq!(
        get_status(
            &stack.http,
            &format!("/api/conv/{conv_id}/msg/{valid_missing}"),
            Some(&alice_tok)
        ),
        404,
        "合法但不存在的 msg_id 应过校验后 404"
    );

    // POST /api/conv/{conv}/recall
    let recall = |mid: &str| {
        post_status(
            &stack.http,
            &format!("/api/conv/{conv_id}/recall"),
            Some(&alice_tok),
            json!({"msg_id": mid}),
        )
    };
    assert_eq!(recall(non_hex), 400, "recall 非 hex 必须 400");
    assert_eq!(recall(short_hex), 400, "recall 短 hex 必须 400");
    assert_eq!(recall(valid_missing), 404, "recall 合法但不存在应 404");

    // POST /api/conv/{conv}/forward（from/to 同为该直聊，访问校验通过后才到格式校验）
    let forward = |mid: &str| {
        post_status(
            &stack.http,
            &format!("/api/conv/{conv_id}/forward"),
            Some(&alice_tok),
            json!({
                "from_conv": conv_id,
                "to_conv": conv_id,
                "msg_id": mid,
                "idempotency_key": format!("fwd-{mid}"),
            }),
        )
    };
    assert_eq!(forward(non_hex), 400, "forward 非 hex 必须 400");
    assert_eq!(forward(short_hex), 400, "forward 短 hex 必须 400");
    assert_eq!(forward(valid_missing), 404, "forward 合法但不存在应 404");
}
