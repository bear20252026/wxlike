//! P0 会话内搜索端到端：`GET /api/conv/{conv}/search`。
//!
//! 验收点：成员命中（seq/msg_id/snippet）、非成员 403、未登录 401、
//! 空 q 400、超长 q 400、服务端 keyset 分页（before_seq 不重不漏）。
//! 不做跨会话搜索：非成员连会话都搜不到。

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
    // 保留 stack 到测试结束（HTTP 任务随进程测试生命周期）。
    std::mem::forget(stack);
    t
}

fn register(stack: &TestStack, name: &str) -> (String, String) {
    register_at(&stack.http, name)
}

fn register_at(http: &str, name: &str) -> (String, String) {
    let reply: serde_json::Value = ureq::post(&format!("{http}/api/register"))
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

fn get_json(base: &str, path: &str, token: Option<&str>) -> (u16, serde_json::Value) {
    let mut req = ureq::get(&format!("{base}{path}"));
    if let Some(t) = token {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    match req.call() {
        Ok(mut r) => (r.status().as_u16(), r.body_mut().read_json().unwrap()),
        Err(ureq::Error::StatusCode(code)) => (code, serde_json::json!(null)),
        Err(e) => panic!("transport error: {e}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn member_search_returns_paginated_hits_and_denies_outsiders() {
    let stack = boot().await;
    let (alice, alice_tok) = register(&stack, "convsearch-alice");
    let (bob, bob_tok) = register(&stack, "convsearch-bob");
    let (_mallory, mallory_tok) = register(&stack, "convsearch-mallory");
    let conv_id = wxlike_platform::direct_conv_id(&alice, &bob);

    let alice_c = connect(&stack, &alice_tok).await;
    let bob_c = connect(&stack, &bob_tok).await;
    befriend(&stack, &alice, &alice_tok, &bob, &bob_tok).await;
    let _ = bob_c;

    // 一条普通命中 + 5 条分页专用消息。
    send_text(&alice_c, &conv_id, vec![bob.clone()], "pineapple express").await;
    for i in 0..5 {
        send_text(
            &alice_c,
            &conv_id,
            vec![bob.clone()],
            &format!("pagekw message {i}"),
        )
        .await;
    }
    settle().await;

    // 成员命中：字段齐全。
    let (status, body) = get_json(
        &stack.http,
        &format!("/api/conv/{conv_id}/search?q=pineapple"),
        Some(&alice_tok),
    );
    assert_eq!(status, 200, "{body}");
    let items = body["items"].as_array().unwrap();
    assert!(!items.is_empty(), "应命中 pineapple：{body}");
    let hit = &items[0];
    assert!(hit["seq"].is_i64());
    assert!(hit["msg_id"].as_str().unwrap().len() >= 16);
    assert_eq!(hit["sender"], alice);
    assert!(
        hit["snippet"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("pineapple"),
        "摘要片段应包含命中词：{hit}"
    );

    // 非成员 → 403（不能搜别人的会话）。
    let (status, _) = get_json(
        &stack.http,
        &format!("/api/conv/{conv_id}/search?q=pineapple"),
        Some(&mallory_tok),
    );
    assert_eq!(status, 403);

    // 未登录 → 401。
    let (status, _) = get_json(
        &stack.http,
        &format!("/api/conv/{conv_id}/search?q=pineapple"),
        None,
    );
    assert_eq!(status, 401);

    // 空 q → 400。
    let (status, _) = get_json(
        &stack.http,
        &format!("/api/conv/{conv_id}/search?q="),
        Some(&alice_tok),
    );
    assert_eq!(status, 400);

    // 超长 q → 400（明确拒绝，不静默截断）。
    let long_q = "a".repeat(257);
    let (status, _) = get_json(
        &stack.http,
        &format!("/api/conv/{conv_id}/search?q={long_q}"),
        Some(&alice_tok),
    );
    assert_eq!(status, 400);

    // 分页：limit=2，跟随 next_before_seq 收集全部 5 条 pagekw，不重不漏。
    let mut seen = std::collections::HashSet::new();
    let mut cursor: Option<i64> = None;
    let mut pages = 0;
    loop {
        let path = match cursor {
            Some(c) => format!("/api/conv/{conv_id}/search?q=pagekw&limit=2&before_seq={c}"),
            None => format!("/api/conv/{conv_id}/search?q=pagekw&limit=2"),
        };
        let (status, body) = get_json(&stack.http, &path, Some(&alice_tok));
        assert_eq!(status, 200, "{body}");
        let items = body["items"].as_array().unwrap();
        for it in items {
            let seq = it["seq"].as_i64().unwrap();
            assert!(seen.insert(seq), "分页重复返回 seq={seq}");
        }
        pages += 1;
        if body["has_more"].as_bool().unwrap_or(false) {
            cursor = Some(body["next_before_seq"].as_i64().unwrap());
            assert!(pages <= 10, "分页不应无限循环");
        } else {
            assert!(body["next_before_seq"].is_null());
            break;
        }
    }
    assert_eq!(seen.len(), 5, "5 条 pagekw 全部命中且不重复：{seen:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn search_requires_existing_conv_membership() {
    let stack = boot().await;
    let (alice, alice_tok) = register(&stack, "convsearch2-alice");
    let (_bob, _bob_tok) = register(&stack, "convsearch2-bob");
    let (mallory, mallory_tok) = register(&stack, "convsearch2-mallory");
    // 一个 alice 与 bob 的会话 id，但 mallory 不是成员。
    let conv_id = wxlike_platform::direct_conv_id(&alice, "convsearch2-bob");

    let (status, _) = get_json(
        &stack.http,
        &format!("/api/conv/{conv_id}/search?q=anything"),
        Some(&mallory_tok),
    );
    assert_eq!(status, 403, "非成员即使会话存在也必须 403");

    // 不存在的会话 id 同样 403（不泄露存在性）。
    let fake = wxlike_platform::direct_conv_id(&mallory, "nobody");
    let (status, _) = get_json(
        &stack.http,
        &format!("/api/conv/{fake}/search?q=anything"),
        Some(&alice_tok),
    );
    assert_eq!(status, 403);
}

/// #679 负向回归（handler 级，锁住 conv_search::search 的真实接线）：
/// 平台存储层读取 `secret_state` 失败时，`GET /api/conv/{conv}/search`
/// 必须 fail-closed 返回 500，绝不能沿用旧表达式
/// `.map(|s| s.ttl_ms).unwrap_or(0)` 把故障伪装成 ttl=0 后返回 200。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secret_state_storage_failure_is_fail_closed_500() {
    let stack = start_stack(StackOptions::test_in_memory()).await.unwrap();
    let http = format!("http://{}", stack.http_addr);
    let (alice, alice_tok) = register_at(&http, "convsearch-fault-alice");
    let (bob, _bob_tok) = register_at(&http, "convsearch-fault-bob");
    let conv_id = wxlike_platform::direct_conv_id(&alice, &bob);

    // 模拟平台存储故障：删掉秘密会话设置表，secret_state() 查询即返回 Err。
    stack
        .platform
        .db()
        .blocking(|conn| {
            conn.execute_batch("DROP TABLE secret_settings")?;
            Ok(())
        })
        .await
        .expect("drop secret_settings to simulate storage failure");

    let response = ureq::get(&format!("{http}/api/conv/{conv_id}/search?q=anything"))
        .header("Authorization", &format!("Bearer {alice_tok}"))
        .call();
    match response {
        Ok(resp) => panic!("expected 500 fail-closed, got {}", resp.status()),
        Err(ureq::Error::StatusCode(code)) => {
            assert_eq!(code, 500, "secret_state 存储故障必须 fail-closed 上抛 500");
        }
        Err(err) => panic!("transport error: {err}"),
    }
    stack.shutdown(Duration::from_secs(2)).await;
}
