//! #684 3B-1c（资金域）：会话唯一归属地在 Rust 侧，资金动作经桥走认证 HTTP。
//!
//! 旧 `wallet.*` 粗粒度桥（`wallet.balance.get` / `wallet.ledger.page` /
//! `wallet.transfer` / `wallet.redpacket.*`）已随 `/api/wallet` 单式账本栈删除，
//! 统一由 `commerce_router` 透传到 `POST /api/v1/commerce/actions/*`
//! （`balance.get` / `statement.page` / `transfer.prepare→create→accept` /
//! `redpacket.create→claim→get`）。本文件逐条钉住的口径不变：
//! 1. 没登录 → `UNAUTHENTICATED`，且**一个字节都不发**（死端口判别：真发了请求
//!    会先撞上 `OFFLINE`，拿到 `OFFLINE` 就是闸门失效的实锤）；
//! 2. 服务端 401/403/404 → 如实的 `UNAUTHENTICATED`/`FORBIDDEN`/`VALIDATION`，
//!    不是 `{"data":null}`；
//! 3. 桥是薄透传：服务端少给字段时**不兜成看起来像成功的空载荷**（原样透传，
//!    不伪造 `available.minor`/`amount`）；
//! 4. 幂等键：同一把键重试只落一笔；换键是另一笔；没键服务端如实拒绝（桥不替
//!    调用方编键）；
//! 5. Bearer 只出 Rust：任何 action 的返回值里都找不到它；
//! 6. 旧 `wallet.*` 动作已退场：不在契约目录、无桥臂，调用即 `NOT_IMPLEMENTED`。
//!
//! 全程真服务端栈（`support::stack_with_commerce()`，与 `core_bridge_e2e.rs` 同一
//! 夹具）。只有两条用例用自建的 axum 小服务：一条证明**凭据真的挂上了头**，一条
//! 证明**服务端少给字段时桥不会兜成假成功**。

use serde_json::{json, Value};
use tauri::Manager as _;
use wxlike_platform::AccountSessions;
use wxlike_ui_lib::core_bridge::{
    capabilities, dispatch, CoreRequest, CoreState, IMPLEMENTED_ACTIONS, STUBBED_ACTIONS,
};
use wxlike_ui_lib::AppState;

mod support;

use crate::support::stack_with_commerce;

type MockApp = tauri::App<tauri::test::MockRuntime>;
type MockHandle = tauri::AppHandle<tauri::test::MockRuntime>;

fn request(action: &str, params: Value, idem: Option<&str>) -> CoreRequest {
    CoreRequest {
        action_id: action.to_string(),
        request_id: format!("g01-293-{action}"),
        idempotency_key: idem.map(str::to_string),
        params,
    }
}

fn boot() -> (MockApp, MockHandle) {
    let app = tauri::test::mock_app();
    app.manage(CoreState::new());
    let handle = app.handle().clone();
    (app, handle)
}

/// 一条 core_dispatch → JSON 信封。与其余桥测试同样在独立 OS 线程里跑：ureq 是
/// 阻塞的，不能占住要等 axum/服务端应答的那条 worker。
fn call_with(app: &MockHandle, action: &str, params: Value, idem: Option<&str>) -> Value {
    let handle = app.clone();
    let req = request(action, params, idem);
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let core = handle.state::<CoreState>();
        serde_json::to_value(dispatch(&handle, &state, &core, req)).unwrap()
    })
    .join()
    .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn call(app: &MockHandle, action: &str, params: Value) -> Value {
    call_with(app, action, params, None)
}

fn ok_data<'a>(reply: &'a Value, what: &str) -> &'a Value {
    assert_eq!(reply["ok"], json!(true), "{what} 必须成功，实际：{reply}");
    let data = reply
        .get("data")
        .unwrap_or_else(|| panic!("{what} 的成功信封必须带 data：{reply}"));
    assert!(
        !data.is_null(),
        "{what} 成功时 data 不许是 null（那与失败没区别）：{reply}"
    );
    data
}

/// 失败信封：`ok:false` + 指定错误码 + **没有** `data`。
/// `{"data": null}` 这种"看着像成功"的形状正是本卡要消灭的东西。
fn error<'a>(reply: &'a Value, what: &str, want: &str) -> &'a Value {
    assert_eq!(
        reply["ok"],
        json!(false),
        "{what} 必须失败，不许伪造成功：{reply}"
    );
    assert!(
        reply.get("data").is_none(),
        "{what} 失败时不许带 data 字段（UI 会把 null 当空载荷）：{reply}"
    );
    let err = &reply["error"];
    assert_eq!(err["code"], json!(want), "{what} 的错误码不对：{reply}");
    assert!(
        !err["message"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .is_empty(),
        "{what} 的失败要带上服务端说了什么，不能只给个码：{reply}"
    );
    err
}

fn register(state: &AppState, name: &str) -> String {
    let reply = state
        .register(name, "pw")
        .unwrap_or_else(|e| panic!("{name} 注册失败：{e}"));
    reply["user_id"]
        .as_str()
        .unwrap_or_else(|| panic!("注册响应没有 user_id：{reply}"))
        .to_string()
}

/// 已注册的 AppState + 桥句柄，并在服务端给它的 commerce 钱包沙箱注资。
///
/// `Commerce::sandbox_credit` 是服务端的入账口（不是桥的），所以"余额读得到"证明的是
/// 桥读的是真账本，不是自己算的。资金动作只走 HTTP 控制面，不需要连 hub。
async fn signed_in(
    http: &str,
    commerce: &wxlike_commerce::Commerce,
    name: &str,
    fund: i64,
) -> (MockApp, MockHandle, String) {
    let (app, handle) = boot();
    let state = AppState::new(http);
    let user_id = register(&state, name);
    if fund > 0 {
        commerce
            .sandbox_credit(
                &user_id,
                wxlike_commerce::Money::from_minor(fund, wxlike_commerce::Currency::CNY),
                &format!("fixture-{name}"),
            )
            .await
            .unwrap_or_else(|e| panic!("{name} 沙箱注资失败：{e}"));
    }
    app.manage(state);
    (app, handle, user_id)
}

/// 桥读到的余额（total，整数分）。失败即 panic——用例要的是"读得到真实数字"。
fn balance_of(handle: &MockHandle) -> i64 {
    let reply = call(handle, "commerce.balance.get", json!({"currency": "CNY"}));
    let data = ok_data(&reply, "余额");
    data["total"]["minor"]
        .as_str()
        .unwrap_or_else(|| panic!("data.total.minor 缺失/非字符串：{data}"))
        .parse()
        .unwrap_or_else(|_| panic!("data.total.minor 非整数：{data}"))
}

/// 桥读到的流水页 items（`commerce.statement.page`）。
fn statement_items(handle: &MockHandle) -> Vec<Value> {
    let reply = call(
        handle,
        "commerce.statement.page",
        json!({"currency": "CNY", "limit": 100}),
    );
    let page = ok_data(&reply, "流水");
    page["items"].as_array().cloned().unwrap_or_default()
}

/// 经桥走完整转账两步：prepare → create（带幂等键）→ 收款人 accept。
/// 返回 create 的 `data.transfer`。
fn commerce_transfer(
    alice: &MockHandle,
    bob: &MockHandle,
    payee_id: &str,
    minor: i64,
    memo: &str,
    idem: &str,
) -> Value {
    let prepared = ok_data(
        &call(
            alice,
            "commerce.transfer.prepare",
            json!({
                "payee_id": payee_id,
                "amount": {"minor": minor.to_string(), "currency": "CNY"},
                "memo": memo,
            }),
        ),
        "transfer.prepare",
    )
    .clone();
    let draft = prepared["draft"].clone();
    let confirmation_token = draft["confirmation_token"].as_str().unwrap().to_string();
    let created = ok_data(
        &call_with(
            alice,
            "commerce.transfer.create",
            json!({
                "draft": draft,
                "confirmation_token": confirmation_token,
                "idempotency_key": idem,
            }),
            Some(idem),
        ),
        "transfer.create",
    )
    .clone();
    let transfer_id = created["transfer"]["transfer_id"]
        .as_str()
        .unwrap()
        .to_string();
    let accepted = ok_data(
        &call(
            bob,
            "commerce.transfer.accept",
            json!({"transfer_id": transfer_id}),
        ),
        "transfer.accept",
    )
    .clone();
    assert_eq!(accepted["transfer"]["status"], json!("accepted"));
    created
}

/// 用桥句柄里托管的 AppState 建群（commerce 红包要求真实群成员）。
fn create_group(handle: &MockHandle, name: &str, members: &[String]) -> String {
    let state = handle.state::<AppState>();
    state
        .groups_create(name, members)
        .unwrap_or_else(|e| panic!("建群失败：{e}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unauthenticated_commerce_calls_never_touch_the_network() {
    let (app, handle) = boot();
    // 死端口：请求真发出去会先得到 OFFLINE，所以拿到 OFFLINE == "闸门失效"。
    app.manage(AppState::new("http://127.0.0.1:1"));

    let cases: Vec<(&str, Value)> = vec![
        ("commerce.balance.get", json!({"currency": "CNY"})),
        (
            "commerce.statement.page",
            json!({"currency": "CNY", "limit": 10}),
        ),
        (
            "commerce.transfer.prepare",
            json!({"payee_id": "u_bob", "amount": {"minor": "100", "currency": "CNY"}}),
        ),
        (
            "commerce.transfer.create",
            json!({"draft": {}, "confirmation_token": "x", "idempotency_key": "k"}),
        ),
        (
            "commerce.redpacket.create",
            json!({"conversation_id": "g1", "amount": {"minor": "400", "currency": "CNY"}, "count": 2}),
        ),
        ("commerce.redpacket.get", json!({"packet_id": "deadbeef"})),
        ("commerce.redpacket.claim", json!({"packet_id": "deadbeef"})),
    ];
    for (action, params) in cases {
        let reply = call(&handle, action, params);
        let err = error(&reply, action, "UNAUTHENTICATED");
        assert!(
            !err["retryable"].as_bool().unwrap_or(true),
            "{action}：没登录不是\"重试一下\"能解决的：{reply}"
        );
        assert!(
            !err["message"]
                .as_str()
                .unwrap_or_default()
                .contains("传输失败"),
            "{action} 必须没发出任何请求（OFFLINE/传输失败都算发了）：{reply}"
        );
    }
}

/// 只认 `Authorization: Bearer …` 的小服务：桥能读到它给的数据，本身就是
/// "凭据确实挂上了头"的证据（#293 的缺陷正是那些请求**没有**这个头）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_request_actually_carries_the_bearer_token() {
    let base = bearer_gate_server().await;
    let (app, handle) = boot();
    let state = AppState::new(&base);
    state.set_auth_token("gate-token-1");
    app.manage(state);

    assert_eq!(
        balance_of(&handle),
        4_321,
        "带凭据的请求要被门卫放行（门卫只在收到 Bearer 头时才回余额）"
    );

    // 同一个服务、同一份代码，把凭据抽掉就再也读不到那份数据：
    // 桥在发请求之前就拦住，报 UNAUTHENTICATED 而不是"余额 0"。
    let (bare_app, bare_handle) = boot();
    bare_app.manage(AppState::new(&base));
    let reply = call(
        &bare_handle,
        "commerce.balance.get",
        json!({"currency": "CNY"}),
    );
    error(&reply, "不带凭据的余额", "UNAUTHENTICATED");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revoked_session_surfaces_as_error_not_empty_payload() {
    let (http, _quic, platform, commerce) = stack_with_commerce().await;
    let (_app, handle, alice_id) = signed_in(&http, &commerce, "r_alice", 5_000).await;
    assert_eq!(
        balance_of(&handle),
        5_000,
        "夹具注资要能在桥里读到（alice={alice_id}）"
    );

    // 服务端撤销这条凭据：桥里的 token 还在，但服务端不再认。
    let token = handle
        .state::<AppState>()
        .auth_token()
        .expect("登录后要有凭据");
    platform.revoke_session(&token).await.unwrap();

    let reply = call(&handle, "commerce.balance.get", json!({"currency": "CNY"}));
    error(&reply, "撤销凭据后的余额", "UNAUTHENTICATED");
    error(
        &call(
            &handle,
            "commerce.statement.page",
            json!({"currency": "CNY", "limit": 10}),
        ),
        "撤销凭据后的流水",
        "UNAUTHENTICATED",
    );
    error(
        &call_with(
            &handle,
            "commerce.transfer.prepare",
            json!({"payee_id": alice_id, "amount": {"minor": "100", "currency": "CNY"}}),
            Some("r-key"),
        ),
        "撤销凭据后的转账",
        "UNAUTHENTICATED",
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn server_forbidden_surfaces_as_forbidden() {
    let (http, _quic, _platform, commerce) = stack_with_commerce().await;
    let (_app, handle, _alice_id) = signed_in(&http, &commerce, "f_alice", 5_000).await;
    let bob = AppState::new(&http);
    let bob_id = register(&bob, "f_bob");
    let carol = AppState::new(&http);
    let carol_id = register(&carol, "f_carol");
    // bob 与 carol 建一个 alice 不在其中的群：alice 既不是群主也不是成员。
    let foreign = bob.groups_create("foreign-group", &[carol_id]).unwrap();

    let before = balance_of(&handle);
    let reply = call_with(
        &handle,
        "commerce.redpacket.create",
        json!({
            "conversation_id": foreign,
            "amount": {"minor": "400", "currency": "CNY"},
            "count": 2,
            "memo": "往别人的群发红包",
            "idempotency_key": "f-forbidden",
        }),
        Some("f-forbidden"),
    );
    let err = error(&reply, "往别人的群发红包", "FORBIDDEN");
    assert!(
        !err["retryable"].as_bool().unwrap_or(true),
        "403 不是重试能解决的问题：{reply}"
    );
    // 被拒的写操作一分钱都不许动（服务端在扣款之前就挡掉了）。
    assert_eq!(balance_of(&handle), before, "FORBIDDEN 的红包不许已经扣款");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn balance_statement_and_transfer_are_the_real_thing() {
    let (http, _quic, _platform, commerce) = stack_with_commerce().await;
    let (alice_app, alice, alice_id) = signed_in(&http, &commerce, "b_alice", 5_000).await;
    let (bob_app, bob, bob_id) = signed_in(&http, &commerce, "b_bob", 0).await;

    assert_eq!(balance_of(&alice), 5_000, "alice 有注资");
    assert_eq!(
        balance_of(&bob),
        0,
        "bob 没被注资，余额就是 0（这是服务端给的，不是桥兜出来的）"
    );

    let created = commerce_transfer(&alice, &bob, &bob_id, 1_200, "AA 制", "t-once");
    assert!(
        !created["transfer"]["transfer_id"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "转账要带回 transfer_id：{created}"
    );

    assert_eq!(balance_of(&alice), 3_800, "alice 扣了 1200");
    assert_eq!(balance_of(&bob), 1_200, "bob 收了 1200");

    // 流水走真实 statement.page：items 带 entry_id/amount/memo/created_at。
    let alice_items = statement_items(&alice);
    assert!(
        alice_items.len() >= 2,
        "注资 + 转账至少两条流水：{alice_items:?}"
    );
    let has_transfer = alice_items.iter().any(|item| {
        let memo = item["memo"].as_str().unwrap_or("");
        let minor: i64 = item["amount"]["minor"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        memo.contains("AA") || minor.abs() == 1_200
    });
    assert!(
        has_transfer,
        "alice 流水应含 1200 转账（memo/金额）：{alice_items:?}"
    );
    for item in &alice_items {
        assert!(
            item["entry_id"].as_str().is_some_and(|s| !s.is_empty()),
            "流水条目要有 entry_id：{item}"
        );
        assert!(
            item["amount"]["minor"].as_str().is_some(),
            "流水条目要有 amount.minor：{item}"
        );
        assert!(
            item["created_at"].as_i64().is_some_and(|ts| ts > 0),
            "流水条目要有毫秒时间戳 created_at：{item}"
        );
    }
    let bob_items = statement_items(&bob);
    assert!(!bob_items.is_empty(), "bob 那边要有转入流水：{bob_items:?}");
    let _ = (alice_app, bob_app, alice_id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn idempotency_key_dedupes_a_retry_and_absence_is_honest() {
    let (http, _quic, _platform, commerce) = stack_with_commerce().await;
    let (app, alice, _alice_id) = signed_in(&http, &commerce, "i_alice", 5_000).await;
    let (bob_app, bob, bob_id) = signed_in(&http, &commerce, "i_bob", 0).await;

    // 同一把键：prepare 一次，create 重放两次必须返回同一笔，只落一次账。
    let prepared = ok_data(
        &call(
            &alice,
            "commerce.transfer.prepare",
            json!({
                "payee_id": bob_id,
                "amount": {"minor": "300", "currency": "CNY"},
                "memo": "同一笔",
            }),
        ),
        "prepare",
    )
    .clone();
    let draft = prepared["draft"].clone();
    let token = draft["confirmation_token"].as_str().unwrap().to_string();
    let create_body = |key: &str| {
        json!({
            "draft": draft.clone(),
            "confirmation_token": token.clone(),
            "idempotency_key": key,
        })
    };
    let first = ok_data(
        &call_with(
            &alice,
            "commerce.transfer.create",
            create_body("same-key"),
            Some("same-key"),
        ),
        "第一次转账",
    )
    .clone();
    let retry = ok_data(
        &call_with(
            &alice,
            "commerce.transfer.create",
            create_body("same-key"),
            Some("same-key"),
        ),
        "重放同一把键",
    )
    .clone();
    assert_eq!(
        first, retry,
        "同一把幂等键必须重放第一次的结果：{first} {retry}"
    );
    let transfer_id = first["transfer"]["transfer_id"]
        .as_str()
        .unwrap()
        .to_string();
    let _ = ok_data(
        &call(
            &bob,
            "commerce.transfer.accept",
            json!({"transfer_id": transfer_id}),
        ),
        "accept",
    );
    assert_eq!(balance_of(&alice), 4_700, "重放不许扣两次");
    let after_first = statement_items(&alice);
    assert_eq!(after_first.len(), 2, "注资 + 一笔转账：{after_first:?}");

    // 换一把键 = 另一笔钱（服务端按 (键, 请求指纹) 判重，不是按金额）。
    commerce_transfer(&alice, &bob, &bob_id, 300, "另一笔", "other-key");
    assert_eq!(balance_of(&alice), 4_400, "换键要真的再扣一次");

    // 没给键：服务端 create 如实拒绝（400 → 桥 VALIDATION），不替调用方编键。
    let prepared2 = ok_data(
        &call(
            &alice,
            "commerce.transfer.prepare",
            json!({
                "payee_id": bob_id,
                "amount": {"minor": "100", "currency": "CNY"},
                "memo": "无键一",
            }),
        ),
        "prepare2",
    )
    .clone();
    let draft2 = prepared2["draft"].clone();
    let token2 = draft2["confirmation_token"].as_str().unwrap().to_string();
    let reply = call(
        &alice,
        "commerce.transfer.create",
        json!({"draft": draft2, "confirmation_token": token2}),
    );
    error(&reply, "无键转账", "VALIDATION");
    assert_eq!(balance_of(&alice), 4_400, "无键转账不许落账");
    assert_eq!(
        statement_items(&alice).len(),
        3,
        "只有注资 + 同键 1 + 换键 1 三笔"
    );
    let _ = (app, bob_app);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redpacket_create_read_claim_round_trip() {
    let (http, _quic, _platform, commerce) = stack_with_commerce().await;
    let (alice_app, alice, alice_id) = signed_in(&http, &commerce, "p_alice", 5_000).await;
    let (bob_app, bob, bob_id) = signed_in(&http, &commerce, "p_bob", 0).await;
    // 会话外的第三个人：也走桥，好证明"读不到"是桥如实报的错，不是没登录。
    let (carol_app, carol, _carol_id) = signed_in(&http, &commerce, "p_carol", 0).await;
    // commerce 红包必须绑定真实群成员（#636 无会话回退包已禁）。
    let group_id = create_group(&alice, "红包群", &[bob_id.clone()]);

    let created = ok_data(
        &call_with(
            &alice,
            "commerce.redpacket.create",
            json!({
                "conversation_id": group_id,
                "amount": {"minor": "400", "currency": "CNY"},
                "count": 2,
                "memo": "开工大吉",
                "idempotency_key": "rp-1",
            }),
            Some("rp-1"),
        ),
        "发红包",
    )
    .clone();
    let id = created["packet_id"]
        .as_str()
        .unwrap_or_else(|| panic!("发红包要带回 packet_id：{created}"))
        .to_string();

    let record = ok_data(
        &call(&alice, "commerce.redpacket.get", json!({"packet_id": &id})),
        "读红包",
    )
    .clone();
    assert_eq!(record["total"]["minor"], json!("400"), "{record}");
    assert_eq!(record["count"], json!(2));
    assert_eq!(record["status"], json!("active"));
    assert_eq!(record["sender_id"], json!(alice_id));
    assert!(
        record["claims"].as_array().unwrap().is_empty(),
        "刚发出时还没人领：{record}"
    );
    assert_eq!(balance_of(&alice), 4_600, "发出去的包要进 escrow");

    // bob 领一份。
    let before = balance_of(&bob);
    let claimed = ok_data(
        &call_with(
            &bob,
            "commerce.redpacket.claim",
            json!({"packet_id": &id}),
            Some("claim-1"),
        ),
        "领红包",
    )
    .clone();
    let share: i64 = claimed["amount"]["minor"]
        .as_str()
        .unwrap_or_else(|| panic!("领取要带回这份金额：{claimed}"))
        .parse()
        .unwrap();
    assert!(share > 0 && share <= 400, "份额不合理：{claimed}");
    assert_eq!(balance_of(&bob), before + share, "领到的钱要进账");

    // 同一个人第二次领：commerce 服务端按"一人一份"幂等返回首次份额（不重复出钱）。
    let repeat = ok_data(
        &call_with(
            &bob,
            "commerce.redpacket.claim",
            json!({"packet_id": &id}),
            Some("claim-2"),
        ),
        "重复领取",
    )
    .clone();
    assert_eq!(
        repeat["amount"]["minor"],
        json!(share.to_string()),
        "同一用户重试返回首次份额：{repeat}"
    );
    assert_eq!(balance_of(&bob), before + share, "重复领取不许再给钱");

    // 发红包的人自己领 → 服务端 403（作者已付过钱）。
    error(
        &call(
            &alice,
            "commerce.redpacket.claim",
            json!({"packet_id": &id}),
        ),
        "作者自己领红包",
        "FORBIDDEN",
    );

    // 会话外的人读不到：commerce 服务端权威回 Forbidden（403），桥如实归 FORBIDDEN。
    error(
        &call(&carol, "commerce.redpacket.get", json!({"packet_id": &id})),
        "陌生人读红包",
        "FORBIDDEN",
    );

    let after = ok_data(
        &call(
            &alice,
            "commerce.redpacket.get",
            json!({"packet_id": id.as_str()}),
        ),
        "领取后读红包",
    )
    .clone();
    assert_eq!(
        after["claims"].as_array().unwrap().len(),
        1,
        "已领笔数要推进：{after}"
    );
    let _ = (alice_app, bob_app, carol_app);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bridge_passes_server_payload_through_without_fabrication() {
    // 新 commerce 桥是薄透传：服务端 200 但缺字段时，桥原样返回，绝不兜成
    // `available.minor=0` 之类的假余额/假份额（旧 wallet 桥的字段校验已随栈删除）。
    let (app, handle, base) = lying_server().await;
    let state = AppState::new(&base);
    state.set_auth_token("lying-token");
    app.manage(state);

    // 200 + 缺 balance 字段：data 原样是 {"nothing":1}，不许伪造 total/available。
    let reply = call(&handle, "commerce.balance.get", json!({"currency": "CNY"}));
    assert_eq!(reply["ok"], json!(true), "透传成功信封：{reply}");
    let data = &reply["data"];
    assert_eq!(data["nothing"], json!(1));
    assert!(data["total"].is_null(), "不许伪造 total：{reply}");
    assert!(data["available"].is_null(), "不许伪造 available：{reply}");

    // 200 + 流水页缺 items：原样透传，不编空页。
    let page = call(
        &handle,
        "commerce.statement.page",
        json!({"currency": "CNY"}),
    );
    assert_eq!(page["ok"], json!(true), "流水透传：{page}");
    assert!(
        page["data"]["entries"].is_array(),
        "服务端给什么就透什么：{page}"
    );
    assert!(page["data"]["items"].is_null(), "不许伪造 items：{page}");

    // 200 + 非 JSON 体：reply_json 包成 {"error": 原文} 透传，不 panic、不假装成功载荷。
    let non_json = call_with(
        &handle,
        "commerce.transfer.create",
        json!({"draft": {}, "confirmation_token": "x", "idempotency_key": "lying-key"}),
        Some("lying-key"),
    );
    assert_eq!(
        non_json["ok"],
        json!(true),
        "200 非 JSON 也走透传：{non_json}"
    );
    assert!(
        non_json["data"]["error"]
            .as_str()
            .unwrap_or_default()
            .contains("not json"),
        "原文要被包进 error 字段：{non_json}"
    );

    // 领取响应里没有 amount：原样透传，不许编一个份额。
    let empty = call(
        &handle,
        "commerce.redpacket.claim",
        json!({"packet_id": "deadbeef"}),
    );
    assert_eq!(empty["ok"], json!(true), "领取透传：{empty}");
    assert!(
        empty["data"]["amount"].is_null(),
        "不许伪造 amount：{empty}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn money_writes_refuse_malformed_params_and_move_nothing() {
    let (http, _quic, _platform, commerce) = stack_with_commerce().await;
    let (_app, handle, alice_id) = signed_in(&http, &commerce, "m_alice", 5_000).await;
    let before = balance_of(&handle);
    let before_items = statement_items(&handle).len();

    // 空/畸形 id、非正金额、错误类型、缺必填字段：全部在服务端参数校验阶段被拒
    // （400 → 桥 VALIDATION），且一分钱都不许动、流水不许增加。
    let cases: Vec<(&str, Value)> = vec![
        (
            "commerce.transfer.prepare",
            json!({"amount": {"minor": "100", "currency": "CNY"}}),
        ),
        (
            "commerce.transfer.prepare",
            json!({"payee_id": "", "amount": {"minor": "100", "currency": "CNY"}}),
        ),
        (
            "commerce.transfer.prepare",
            json!({"payee_id": "bob admin", "amount": {"minor": "100", "currency": "CNY"}}),
        ),
        (
            "commerce.transfer.prepare",
            json!({"payee_id": "../admin user", "amount": {"minor": "100", "currency": "CNY"}}),
        ),
        (
            "commerce.transfer.prepare",
            json!({"payee_id": "bob", "amount": {"minor": "0", "currency": "CNY"}}),
        ),
        (
            "commerce.transfer.prepare",
            json!({"payee_id": "bob", "amount": {"minor": "-50", "currency": "CNY"}}),
        ),
        (
            "commerce.transfer.prepare",
            json!({"payee_id": "bob", "amount": 100}),
        ),
        (
            "commerce.redpacket.create",
            json!({"idempotency_key": "m-bad-rp", "amount": {"minor": "400", "currency": "CNY"}, "count": 2}),
        ),
        (
            "commerce.redpacket.create",
            json!({"idempotency_key": "m-bad-rp", "conversation_id": "g1", "amount": {"minor": "400", "currency": "CNY"}, "count": 0}),
        ),
        (
            "commerce.redpacket.create",
            json!({"idempotency_key": "m-bad-rp", "conversation_id": "g1", "amount": {"minor": "400", "currency": "CNY"}, "count": -1}),
        ),
        (
            "commerce.redpacket.create",
            json!({"idempotency_key": "m-bad-rp", "conversation_id": "g1", "amount": {"minor": "400", "currency": "CNY"}, "count": "2"}),
        ),
        ("commerce.redpacket.get", json!({})),
        ("commerce.redpacket.get", json!({"packet_id": "../x"})),
        ("commerce.redpacket.get", json!({"packet_id": ""})),
        ("commerce.redpacket.claim", json!({"packet_id": "a b"})),
        ("commerce.redpacket.claim", json!({"packet_id": "x#y"})),
    ];
    for (action, params) in cases {
        let reply = call(&handle, action, params);
        error(&reply, &format!("{action} 的畸形参数"), "VALIDATION");
    }
    assert_eq!(balance_of(&handle), before, "被拒的写操作一分钱都不许动");
    assert_eq!(
        statement_items(&handle).len(),
        before_items,
        "被拒的写操作不许产生流水"
    );
    let _ = alice_id;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bearer_token_never_crosses_the_bridge() {
    let (http, _quic, _platform, commerce) = stack_with_commerce().await;
    let (_app, handle, _alice_id) = signed_in(&http, &commerce, "t_alice", 5_000).await;
    let bob = AppState::new(&http);
    let bob_id = register(&bob, "t_bob");
    let token = handle
        .state::<AppState>()
        .auth_token()
        .expect("登录后要有凭据");
    assert!(!token.is_empty(), "夹具凭据不该是空串");

    let mut seen = vec![
        call(&handle, "commerce.balance.get", json!({"currency": "CNY"})),
        call(
            &handle,
            "commerce.statement.page",
            json!({"currency": "CNY", "limit": 5}),
        ),
        call(
            &handle,
            "commerce.redpacket.create",
            json!({"conversation_id": "g1", "amount": {"minor": "200", "currency": "CNY"}, "count": 1}),
        ),
        call_with(
            &handle,
            "commerce.transfer.prepare",
            json!({"payee_id": bob_id, "amount": {"minor": "100", "currency": "CNY"}}),
            Some("t-token"),
        ),
        // 失败信封也不许把凭据回出去（服务端原话里也不该有它）。
        call(
            &handle,
            "commerce.redpacket.get",
            json!({"packet_id": "nope-not-here"}),
        ),
        capabilities(&CoreState::new()),
    ];
    // 旧 wallet 动作已退场：调用即 NOT_IMPLEMENTED（unrouted），信封同样不得带凭据。
    seen.push(
        error(
            &call(&handle, "wallet.redpacket.list", json!({})),
            "旧 wallet 列表（已退场）",
            "NOT_IMPLEMENTED",
        )
        .clone(),
    );
    for reply in seen {
        let text = reply.to_string();
        assert!(
            !text.contains(&token),
            "凭据不许跨过桥（会直接进 webview）：{text}"
        );
        assert!(
            !text.contains("Bearer"),
            "桥不该把鉴权头本身回给 UI：{text}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn old_wallet_actions_are_retired_and_absent_from_catalog() {
    let (http, _quic, _platform, commerce) = stack_with_commerce().await;
    let (app, handle, _alice_id) = signed_in(&http, &commerce, "l_alice", 5_000).await;

    // 旧 wallet.* 动作既不在 IMPLEMENTED 也不在 STUBBED（契约源已删、生成物已重生成）。
    for action in [
        "wallet.balance.get",
        "wallet.ledger.page",
        "wallet.transfer",
        "wallet.redpacket.create",
        "wallet.redpacket.get",
        "wallet.redpacket.claim",
        "wallet.redpacket.list",
    ] {
        assert!(
            !IMPLEMENTED_ACTIONS.contains(&action),
            "{action} 已随 #684 退场，不许留在 IMPLEMENTED_ACTIONS"
        );
        assert!(
            !STUBBED_ACTIONS.contains(&action),
            "{action} 已随 #684 退场，不许留在 STUBBED_ACTIONS"
        );
    }

    // 桥里也没有 wallet 臂：调用旧动作一律 NOT_IMPLEMENTED（unrouted），不是空列表/假成功。
    for action in [
        "wallet.balance.get",
        "wallet.ledger.page",
        "wallet.transfer",
        "wallet.redpacket.create",
        "wallet.redpacket.get",
        "wallet.redpacket.claim",
        "wallet.redpacket.list",
    ] {
        let reply = call(&handle, action, json!({}));
        error(
            &reply,
            &format!("旧动作 {action} 必须无桥臂"),
            "NOT_IMPLEMENTED",
        );
    }

    // 存活的 commerce 资金动作必须在目录里，UI 才能发现。
    for action in [
        "commerce.balance.get",
        "commerce.statement.page",
        "commerce.transfer.prepare",
        "commerce.transfer.create",
        "commerce.redpacket.create",
        "commerce.redpacket.claim",
        "commerce.reconcile.run",
    ] {
        assert!(
            IMPLEMENTED_ACTIONS.contains(&action),
            "{action} 是真实现了的，必须让 UI 能发现"
        );
    }
    let _ = app;
}

// ---------------------------------------------------------------------------
// 自建小服务：一条证"头挂上了"，一条证"缺字段不兜底"
// ---------------------------------------------------------------------------

/// 只认 Bearer 的门卫：不带 `Authorization: Bearer …` 一律 401；带了就回 commerce 余额形状。
async fn bearer_gate_server() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = axum::Router::new().route(
        "/api/v1/commerce/actions/balance.get",
        axum::routing::post(|headers: axum::http::HeaderMap| async move {
            let bearer = headers
                .get(axum::http::header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("Bearer ") && v.len() > "Bearer ".len());
            if !bearer {
                return (
                    axum::http::StatusCode::UNAUTHORIZED,
                    r#"{"error":"missing bearer token"}"#.to_string(),
                );
            }
            (
                axum::http::StatusCode::OK,
                r#"{"currency":"CNY","total":{"minor":"4321","currency":"CNY"},"available":{"minor":"4321","currency":"CNY"},"locked":{"minor":"0","currency":"CNY"}}"#.to_string(),
            )
        }),
    );
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{addr}")
}

/// 说谎的服务端：200 + 缺字段 / 200 + 非 JSON 体（commerce 桥薄透传，不做字段兜底）。
async fn lying_server() -> (MockApp, MockHandle, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = axum::Router::new()
        .route(
            "/api/v1/commerce/actions/balance.get",
            axum::routing::post(|| async { r#"{"nothing":1}"# }),
        )
        .route(
            "/api/v1/commerce/actions/statement.page",
            axum::routing::post(|| async {
                r#"{"entries":[{"id":1}],"cursor":1,"has_more":false}"#
            }),
        )
        .route(
            "/api/v1/commerce/actions/transfer.create",
            axum::routing::post(|| async { "not json at all" }),
        )
        .route(
            "/api/v1/commerce/actions/redpacket.claim",
            axum::routing::post(|| async { r#"{"entries":[]}"# }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let (app, handle) = boot();
    (app, handle, format!("http://{addr}"))
}
