//! transfer：由 wallet.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[tokio::test]
async fn transfer_moves_money_and_writes_two_ledger_rows() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    st.fund(&alice, 1_000, "test funding").unwrap();

    let id = topup(&app, &at, &bob, 300).await;
    assert_eq!(balance_of(&app, &at).await, 700);
    assert_eq!(balance_of(&app, &bt).await, 300);
    // nothing else in the system changed
    assert_eq!(st.money_supply().unwrap(), 1_000);

    let arows = ledger_rows(&app, &at).await;
    let brows = ledger_rows(&app, &bt).await;
    assert_eq!(arows.len(), 2, "fund_in + transfer_out");
    // selected by kind, not position: the ledger is returned oldest first
    let by_kind = |rows: &[serde_json::Value], k: &str| -> serde_json::Value {
        rows.iter()
            .find(|r| r["kind"].as_str() == Some(k))
            .cloned()
            .unwrap_or_else(|| panic!("no {k} row in {rows:?}"))
    };
    let out = by_kind(&arows, "transfer_out");
    assert_eq!(out["amount"].as_i64(), Some(300));
    assert_eq!(out["counterparty"].as_str().unwrap(), bob);
    assert_eq!(out["ref_id"].as_str().unwrap(), id);
    assert_eq!(by_kind(&arows, "fund_in")["amount"].as_i64(), Some(1_000));
    assert_eq!(brows.len(), 1);
    assert_eq!(brows[0]["kind"].as_str().unwrap(), "transfer_in");
    assert_eq!(brows[0]["counterparty"].as_str().unwrap(), alice);
    // both rows share one ref_id: the two halves of one exchange
    assert_eq!(brows[0]["ref_id"].as_str().unwrap(), id);
}

/// A1: the soul test. 100 concurrent transfers of 1 unit each.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn one_hundred_concurrent_transfers_conserve_the_total() {
    let st = state();
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, _bt) = signup(&app, "bob").await;
    st.fund(&alice, 500, "test funding").unwrap();

    // 100 笔并发走**库层**直调（`Platform::transfer`）：HTTP 面自审计第 5 轮
    // 起把 `POST /api/wallet/transfer` 挂进了 Send 写闸门（默认窗口 20 笔就
    // 限流），再从这里打 HTTP 只能测到 429。守恒不变式属于账本，不属于
    // 传输层——HTTP 形状与幂等另有用例（transfers_over_http / idempotency_*）。
    let tasks: Vec<_> = (0..100)
        .map(|_| {
            let st = st.clone();
            let alice = alice.clone();
            let bob = bob.clone();
            tokio::task::spawn_blocking(move || st.transfer(&alice, &bob, 1, ""))
        })
        .collect();

    let results = futures_util::future::join_all(tasks).await;
    let oks = results.iter().filter(|r| matches!(r, Ok(Ok(_)))).count();
    let panics = results.iter().filter(|r| r.is_err()).count();
    assert_eq!(panics, 0, "no task may panic");
    assert_eq!(oks, 100, "every transfer succeeded: {oks}");

    // balance decreased by exactly 100
    assert_eq!(balance_of(&app, &at).await, 400);
    // and exactly 100 transfer_out rows — none lost, none duplicated
    let outs: Vec<_> = ledger_rows(&app, &at)
        .await
        .into_iter()
        .filter(|r| r["kind"].as_str() == Some("transfer_out"))
        .collect();
    assert_eq!(outs.len(), 100, "exactly 100 ledger entries");

    let ins: Vec<_> = ledger_rows(&app, &{
        // fetch bob's ledger with a fresh login
        let (_, body) = call(
            &app,
            req(
                "POST",
                "/api/login",
                Some(json!({"name": "bob", "password": "pw"})),
                None,
            ),
        )
        .await;
        body["token"].as_str().unwrap().to_string()
    })
    .await
    .into_iter()
    .filter(|r| r["kind"].as_str() == Some("transfer_in"))
    .collect();
    assert_eq!(ins.len(), 100, "recipient side has 100 matching rows");
    assert_eq!(
        st.money_supply().unwrap(),
        500,
        "money is neither created nor destroyed"
    );
}

#[tokio::test]
async fn insufficient_balance_rolls_back_with_no_ledger() {
    let (st, rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    st.fund(&alice, 50, "test funding").unwrap();

    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/transfer",
            Some(json!({"to_uid": bob, "amount": 51})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(balance_of(&app, &at).await, 50, "sender untouched");
    assert_eq!(balance_of(&app, &bt).await, 0, "recipient untouched");
    assert_eq!(
        ledger_rows(&app, &at)
            .await
            .iter()
            .filter(|r| r["kind"].as_str() == Some("transfer_out"))
            .count(),
        0,
        "a failed transfer writes no flow"
    );
    assert_eq!(st.money_supply().unwrap(), 50);
    assert_eq!(rec.count(), 0, "nothing announced for a failed transfer");
}

#[tokio::test]
async fn non_positive_amounts_are_refused() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    st.fund(&alice, 1_000, "test funding").unwrap();

    for amount in [0, -1, -9_999] {
        let (status, _) = call(
            &app,
            req(
                "POST",
                "/api/wallet/transfer",
                Some(json!({"to_uid": &bob, "amount": amount})),
                Some(&at),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "amount {amount}");
    }
    assert_eq!(balance_of(&app, &at).await, 1_000);
}

#[tokio::test]
async fn transfer_to_unknown_user_or_self_is_refused() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    st.fund(&alice, 1_000, "test funding").unwrap();

    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/wallet/transfer",
            Some(json!({"to_uid": "ffffffffffffffff", "amount": 10})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown recipient");

    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/wallet/transfer",
            Some(json!({"to_uid": alice, "amount": 10})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "self transfer");

    assert_eq!(
        balance_of(&app, &at).await,
        1_000,
        "neither attempt moved money"
    );
    assert_eq!(
        ledger_rows(&app, &at).await.len(),
        1,
        "only the funding row"
    );
}
