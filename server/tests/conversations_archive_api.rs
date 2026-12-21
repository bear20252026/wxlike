//! P0 会话归档端到端：`POST /api/conv/{conv}/archive` + `GET /api/conversations`。
//!
//! 验收点（归档必须在**服务端列表**生效，不是前端过滤）：
//! * 默认列表不含已归档；`?archived=1` 只看归档；`?include_archived=1` 全量；
//! * 归档按用户维度隔离：alice 归档不影响 bob 的默认列表；
//! * 非成员归档 403；未登录 401。

use std::time::Duration;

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

fn get_list(base: &str, token: &str, query: &str) -> (u16, serde_json::Value) {
    let path = if query.is_empty() {
        "/api/conversations".to_string()
    } else {
        format!("/api/conversations?{query}")
    };
    match ureq::get(&format!("{base}{path}"))
        .header("Authorization", &format!("Bearer {token}"))
        .call()
    {
        Ok(mut r) => (r.status().as_u16(), r.body_mut().read_json().unwrap()),
        Err(ureq::Error::StatusCode(code)) => (code, serde_json::json!(null)),
        Err(e) => panic!("transport error: {e}"),
    }
}

fn post_archive(base: &str, token: &str, conv: &str, archived: bool) -> (u16, serde_json::Value) {
    match ureq::post(&format!("{base}/api/conv/{conv}/archive"))
        .header("Authorization", &format!("Bearer {token}"))
        .send_json(serde_json::json!({"archived": archived}))
    {
        Ok(mut r) => (r.status().as_u16(), r.body_mut().read_json().unwrap()),
        Err(ureq::Error::StatusCode(code)) => (code, serde_json::json!(null)),
        Err(e) => panic!("transport error: {e}"),
    }
}

fn list_contains(body: &serde_json::Value, conv: &str) -> bool {
    body["conversations"]
        .as_array()
        .map(|a| a.iter().any(|c| c["conv_id"] == conv))
        .unwrap_or(false)
}

/// 信箱投影异步镜像，轮询直到会话出现在默认列表。
async fn wait_list_contains(base: &str, token: &str, conv: &str) {
    for _ in 0..100 {
        let (status, body) = get_list(base, token, "");
        if status == 200 && list_contains(&body, conv) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("conversation {conv} never appeared in default list");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn archive_filters_server_side_and_is_per_user() {
    let stack = boot().await;
    let (alice, alice_tok) = register(&stack, "arch-alice");
    let (bob, bob_tok) = register(&stack, "arch-bob");
    let (_carol, carol_tok) = register(&stack, "arch-carol");
    let conv_id = wxlike_platform::direct_conv_id(&alice, &bob);

    let alice_c = connect(&stack, &alice_tok).await;
    let bob_c = connect(&stack, &bob_tok).await;
    befriend(&stack, &alice, &alice_tok, &bob, &bob_tok).await;
    let _ = bob_c;
    send_text(&alice_c, &conv_id, vec![bob.clone()], "hello archive").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    wait_list_contains(&stack.http, &alice_tok, &conv_id).await;

    // alice 归档。
    let (status, body) = post_archive(&stack.http, &alice_tok, &conv_id, true);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["archived"], true);

    // 默认列表不含。
    let (status, body) = get_list(&stack.http, &alice_tok, "");
    assert_eq!(status, 200, "{body}");
    assert!(
        !list_contains(&body, &conv_id),
        "默认列表必须排除已归档会话"
    );

    // ?archived=1 只看归档。
    let (status, body) = get_list(&stack.http, &alice_tok, "archived=1");
    assert_eq!(status, 200, "{body}");
    assert!(list_contains(&body, &conv_id), "archived=1 应包含归档会话");

    // ?include_archived=1 全量。
    let (status, body) = get_list(&stack.http, &alice_tok, "include_archived=1");
    assert_eq!(status, 200, "{body}");
    assert!(
        list_contains(&body, &conv_id),
        "include_archived=1 应全量返回"
    );

    // 跨用户隔离：bob 的默认列表仍包含该会话（bob 未归档）。
    let (status, body) = get_list(&stack.http, &bob_tok, "");
    assert_eq!(status, 200, "{body}");
    assert!(
        list_contains(&body, &conv_id),
        "alice 的归档不得影响 bob 的默认列表"
    );

    // alice 取消归档后默认列表恢复。
    let (status, body) = post_archive(&stack.http, &alice_tok, &conv_id, false);
    assert_eq!(status, 200, "{body}");
    let (_, body) = get_list(&stack.http, &alice_tok, "");
    assert!(list_contains(&body, &conv_id), "取消归档后应回到默认列表");

    // 非成员 carol 不能归档 alice↔bob 会话 → 403。
    let (status, _) = post_archive(&stack.http, &carol_tok, &conv_id, true);
    assert_eq!(status, 403);

    // 未登录归档 → 401。
    let (status, _) = post_archive(&stack.http, "", &conv_id, true);
    assert_eq!(status, 401);
}
