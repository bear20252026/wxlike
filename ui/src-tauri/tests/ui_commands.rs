//! WP-11 command-layer tests against a REAL in-process stack (platform HTTP +
//! SQLite + commerce). Mocks are banned at this boundary by the task book; these
//! tests drive the same `AppState` methods the Tauri commands call.
//!
//! 入站消息/回执/typing/秘密聊天的收发走共享核心 `Session` 事件订阅，不再由桌面
//! 旧 QUIC 泵投递；对应的旧 QUIC 收发 e2e 已随旧实现删除，待 Session 事件监听
//! 接线后在 mock AppHandle 上重写。

use std::sync::Arc;

use wxlike_platform::Platform;
use wxlike_ui_lib::AppState;

/// Boots a fresh real server stack per test: platform HTTP + message storage.
async fn stack() -> (String, std::net::SocketAddr, Arc<Platform>) {
    let (http, quic, platform, _commerce) = stack_with_commerce().await;
    (http, quic, platform)
}

/// 同 [`stack`]，额外返回 commerce 域句柄：资金守恒测试用它做沙箱注资
/// （`sandbox_credit`，真实复式分录）；资金动作本身仍走真实 HTTP 动作面。
async fn stack_with_commerce() -> (
    String,
    std::net::SocketAddr,
    Arc<Platform>,
    Arc<wxlike_commerce::Commerce>,
) {
    let stack = wxlike_server::start_stack(wxlike_server::StackOptions::test_in_memory())
        .await
        .unwrap();
    (
        format!("http://{}", stack.http_addr),
        stack.quic_addr,
        stack.platform.clone(),
        stack.commerce.clone(),
    )
}

/// 经真实 HTTP 调 commerce 动作面（`POST /api/v1/commerce/actions/<action>`），
/// 返回 `(HTTP status, JSON body)`。4xx/5xx 不 panic，交给调用方断言稳定错误标签
/// （与 `server/tests/commerce_actions.rs` 同口径）；传输层错误才 panic。
fn commerce_action(
    http: &str,
    token: &str,
    action: &str,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    let url = format!("{http}/api/v1/commerce/actions/{action}");
    // 4xx/5xx 是业务断言的一部分（如超额转账被拒），让 ureq 把它们作为正常响应
    // 返回；只有真正的传输层错误才 panic（与 bridge_files_auth 的 Agent 配置一致）。
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into();
    let mut resp = agent
        .post(&url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .send_json(body)
        .unwrap_or_else(|err| panic!("commerce action {action} transport error: {err}"));
    let status = resp.status().as_u16();
    let value = resp
        .body_mut()
        .read_json()
        .unwrap_or(serde_json::Value::Null);
    (status, value)
}

/// 读 `balance.get` 的 `total`/`available`/`locked` minor 字符串为 i64。
fn balance_minor(http: &str, token: &str, field: &str) -> i64 {
    let (status, body) = commerce_action(
        http,
        token,
        "balance.get",
        serde_json::json!({"currency": "CNY"}),
    );
    assert_eq!(status, 200, "balance.get: {body}");
    body[field]["minor"]
        .as_str()
        .unwrap_or_else(|| panic!("balance.get 缺 {field}.minor: {body}"))
        .parse()
        .unwrap()
}

/// Distinct usernames per test would matter only on a shared platform; kept
/// so tests stay copy-pasteable if the stack ever becomes shared again.
fn who_name(base: &str) -> String {
    base.to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auth_register_login_and_profile() {
    let (http, _quic, _platform) = stack().await;
    let state = AppState::new(&http);

    let reply = state.register(&who_name("alice"), "s3cret").unwrap();
    assert!(!reply["token"].as_str().unwrap().is_empty());
    assert_eq!(reply["user_id"].as_str().unwrap().len(), 16);

    let me = state.me().unwrap();
    assert_eq!(me["name"], serde_json::json!(who_name("alice")));

    // wrong password is refused and leaves no session behind
    let fresh = AppState::new(&http);
    let err = fresh.login(&who_name("alice"), "wrong").unwrap_err();
    assert!(
        err.contains("401") || err.to_lowercase().contains("unauthorized"),
        "{err}"
    );

    // profile round trip through the command layer
    state
        .update_profile(Some(&who_name("alice2")), None, Some("hi there"))
        .unwrap();
    let me = state.me().unwrap();
    assert_eq!(me["name"], serde_json::json!(who_name("alice2")));
    assert_eq!(me["signature"], "hi there");

    // duplicate registration is a conflict the UI can show. The profile was
    // renamed to alice2 above, so THAT is the live (taken) name now.
    let other = AppState::new(&http);
    let err = other.register(&who_name("alice2"), "x").unwrap_err();
    assert!(
        err.contains("409") || err.contains("already exists"),
        "{err}"
    );
    // and the freed name is registrable again (the old row was renamed)
    let third = AppState::new(&http);
    third.register(&who_name("alice"), "pw").unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn friend_request_accept_flow() {
    let (http, _quic, _platform) = stack().await;
    let alice = AppState::new(&http);
    let bob = AppState::new(&http);
    let bob_id = bob.register(&who_name("bob"), "pw").unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    alice.register(&who_name("alice"), "pw").unwrap();

    // alice applies; bob sees the incoming request and accepts
    alice.friend_request(&bob_id, "加个好友？").unwrap();
    let incoming = bob.friend_requests_incoming().unwrap();
    let arr = incoming.as_array().cloned().unwrap_or_default();
    assert_eq!(arr.len(), 1, "request lands in bob's inbox: {incoming}");
    let req_id = arr[0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        arr[0]["from_uid"].as_str().unwrap(),
        alice.user_id().unwrap()
    );

    bob.friend_accept(&req_id).unwrap();
    let list = alice.friends().unwrap();
    let arr = list.as_array().cloned().unwrap_or_default();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["friend_id"].as_str().unwrap(), bob_id);

    // and the friendship is mutual
    let list = bob.friends().unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);

    // duplicate requests are rejected (409) instead of spamming
    let err = alice.friend_request(&bob_id, "again").unwrap_err();
    assert!(
        err.contains("409") || err.contains("already exists"),
        "{err}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn group_create_list_and_info() {
    let (http, _quic, _platform) = stack().await;
    let alice = AppState::new(&http);
    let bob = AppState::new(&http);
    let bob_id = bob.register(&who_name("bob"), "pw").unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    let carol_id = AppState::new(&http)
        .register(&who_name("carol"), "pw")
        .unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    alice.register(&who_name("alice"), "pw").unwrap();
    alice.friend_request(&bob_id, "").unwrap();
    let req = bob.friend_requests_incoming().unwrap().as_array().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    bob.friend_accept(&req).unwrap();
    alice.friend_request(&carol_id, "").unwrap();
    let carol = AppState::new(&http);
    carol.login(&who_name("carol"), "pw").unwrap();
    let req = carol
        .friend_requests_incoming()
        .unwrap()
        .as_array()
        .unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    carol.friend_accept(&req).unwrap();

    let group_id = alice
        .groups_create("三人行", &[bob_id.clone(), carol_id.clone()])
        .unwrap();
    assert_eq!(
        group_id.len(),
        16,
        "group ids are 16-hex like user ids: {group_id}"
    );

    let mine = alice.groups_mine().unwrap();
    assert!(mine.to_string().contains(&group_id), "{mine}");

    let info = alice.group_info(&group_id).unwrap();
    let members = info["members"].as_array().cloned().unwrap_or_default();
    assert_eq!(members.len(), 3, "creator + two invitees: {info}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wallet_transfer_redpacket_conservation() {
    // #684 3B-1c：旧 AppState wallet_* 直连 /api/wallet 已删，资金守恒改经
    // commerce 动作面（真实 HTTP + 沙箱注资）驱动；断言强度与旧测试一致。
    let (http, _quic, _platform, commerce) = stack_with_commerce().await;
    let alice = AppState::new(&http);
    let bob = AppState::new(&http);
    let bob_id = bob.register(&who_name("bob"), "pw").unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    let alice_id = alice.register(&who_name("alice"), "pw").unwrap()["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    let alice_tok = alice.auth_token().unwrap();
    let bob_tok = bob.auth_token().unwrap();

    // 沙箱注资（与 server/tests/commerce_actions.rs 同一 seam：真实复式分录）。
    commerce
        .sandbox_credit(
            &alice_id,
            wxlike_commerce::Money::from_minor(100_000, wxlike_commerce::Currency::CNY),
            "ui-conservation-fund",
        )
        .await
        .expect("sandbox fund alice");
    assert_eq!(balance_minor(&http, &alice_tok, "total"), 100_000);

    // 转账两步：prepare（无副作用，回 confirmation_token）→ create（冻结）→
    // 收款人 accept（escrow 入账）。
    let (st, prepared) = commerce_action(
        &http,
        &alice_tok,
        "transfer.prepare",
        serde_json::json!({"payee_id": bob_id, "amount": "300.00", "memo": "午饭"}),
    );
    assert_eq!(st, 200, "transfer.prepare: {prepared}");
    let draft = prepared["draft"].clone();
    let confirmation_token = draft["confirmation_token"].as_str().unwrap().to_string();
    let (st, created) = commerce_action(
        &http,
        &alice_tok,
        "transfer.create",
        serde_json::json!({
            "draft": draft,
            "confirmation_token": confirmation_token,
            "idempotency_key": "ui-conservation-1",
        }),
    );
    assert_eq!(st, 200, "transfer.create: {created}");
    let transfer_id = created["transfer"]["transfer_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, accepted) = commerce_action(
        &http,
        &bob_tok,
        "transfer.accept",
        serde_json::json!({"transfer_id": transfer_id}),
    );
    assert_eq!(st, 200, "transfer.accept: {accepted}");
    assert_eq!(balance_minor(&http, &alice_tok, "total"), 70_000);
    assert_eq!(balance_minor(&http, &bob_tok, "total"), 30_000);

    // 流水：注资 + 转账必须落 statement.page（旧测试只看余额，这里补流水断言）。
    let (st, statement) = commerce_action(
        &http,
        &alice_tok,
        "statement.page",
        serde_json::json!({"currency": "CNY", "limit": 50}),
    );
    assert_eq!(st, 200, "statement.page: {statement}");
    assert!(
        !statement["items"].as_array().unwrap().is_empty(),
        "注资/转账应产生流水: {statement}"
    );

    // 红包：commerce 红包必须绑定真实群成员（#636 无会话回退包已禁第三方领取）。
    let group_id = alice
        .groups_create("手气红包群", &[bob_id.clone()])
        .unwrap();
    let (st, rp) = commerce_action(
        &http,
        &alice_tok,
        "redpacket.create",
        serde_json::json!({
            "conversation_id": group_id,
            "amount": "200.00",
            "count": 2,
            "idempotency_key": "ui-conservation-rp",
        }),
    );
    assert_eq!(st, 200, "redpacket.create: {rp}");
    let packet_id = rp["packet_id"].as_str().unwrap().to_string();
    // 创建即 wallet→escrow 划出 20000 分，发送方余额 70000-20000=50000。
    assert_eq!(balance_minor(&http, &alice_tok, "total"), 50_000);

    let (st, claimed_resp) = commerce_action(
        &http,
        &bob_tok,
        "redpacket.claim",
        serde_json::json!({"packet_id": packet_id}),
    );
    assert_eq!(st, 200, "redpacket.claim: {claimed_resp}");
    let claimed: i64 = claimed_resp["amount"]["minor"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        (1..=19_999).contains(&claimed),
        "20000 分两份，随机一份应在 1..=19999: {claimed}"
    );
    assert_eq!(balance_minor(&http, &bob_tok, "total"), 30_000 + claimed);

    // 守恒：alice 钱包 + bob 钱包 + 红包 escrow 未领剩余 == 初始注资 100000。
    let frozen = 20_000 - claimed;
    let total = balance_minor(&http, &alice_tok, "total")
        + balance_minor(&http, &bob_tok, "total")
        + frozen;
    assert_eq!(total, 100_000);

    // 超额转账被拒且干净回滚：prepare 无副作用；create 余额不足(409)或超额(400)。
    let (st, prepared2) = commerce_action(
        &http,
        &alice_tok,
        "transfer.prepare",
        serde_json::json!({"payee_id": bob_id, "amount": "9999.00", "memo": "豪"}),
    );
    if st == 200 {
        let draft2 = prepared2["draft"].clone();
        let token2 = draft2["confirmation_token"].as_str().unwrap().to_string();
        let (cst, err) = commerce_action(
            &http,
            &alice_tok,
            "transfer.create",
            serde_json::json!({
                "draft": draft2,
                "confirmation_token": token2,
                "idempotency_key": "ui-conservation-2",
            }),
        );
        assert!(
            cst == 409 || cst == 400,
            "超额/余额不足应被拒: status={cst} body={err}"
        );
        let label = err["error"].as_str().unwrap_or("");
        assert!(
            label == "INSUFFICIENT_FUNDS" || label == "AMOUNT_TOO_LARGE",
            "应回稳定错误标签: {err}"
        );
    } else {
        assert!(
            st == 400 || st == 409,
            "prepare 阶段超额也应拒绝: status={st} body={prepared2}"
        );
    }
    assert_eq!(
        balance_minor(&http, &alice_tok, "total"),
        50_000,
        "拒绝后余额必须回滚干净"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn media_upload_download_roundtrip() {
    let (http, _quic, _platform) = stack().await;
    let state = AppState::new(&http);
    state.register(&who_name("alice"), "pw").unwrap();

    // 4 KiB of pseudo-random bytes: the object store is content-addressed,
    // so the returned id must be the sha256 of exactly these bytes
    let mut bytes = vec![0u8; 4096];
    let mut seed = 0x9E3779B9u32;
    for b in &mut bytes {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *b = (seed >> 24) as u8;
    }

    // 归属会话必须是自己的（#14：不能把附件挂到别人的会话上）
    let conv = wxlike_ui_lib::direct_conv_id(&state.user_id().unwrap(), "peer-0000000000");
    let up = state
        .upload_media(
            bytes.clone(),
            "application/octet-stream",
            None,
            Some(&conv),
            false,
        )
        .unwrap();
    let media_id = up["media_id"].as_str().unwrap().to_string();
    assert_eq!(up["size"].as_i64().unwrap(), 4096);

    let blob = state.download_media(&media_id, false).unwrap();
    let decoded =
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &blob.base64).unwrap();
    assert_eq!(decoded, bytes, "download returns exactly what was uploaded");
    assert_eq!(blob.content_type, "application/octet-stream");

    // content addressing dedups: the same bytes, uploaded again, same id
    let again = state
        .upload_media(
            bytes.clone(),
            "application/octet-stream",
            None,
            Some(&conv),
            false,
        )
        .unwrap();
    assert_eq!(again["media_id"].as_str().unwrap(), media_id);

    // unknown ids fail with a message, not a panic
    let err = state.download_media("does-not-exist", false).unwrap_err();
    assert!(err.contains("not found"), "{err}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conversation_ids_are_deterministic() {
    assert_eq!(
        wxlike_ui_lib::direct_conv_id("b", "a"),
        wxlike_ui_lib::direct_conv_id("a", "b"),
        "both sides compute the same 1:1 conversation id"
    );
    assert!(wxlike_ui_lib::direct_conv_id("a", "b").starts_with("d-"));
}
