//! ledger_auth：由 wallet.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[tokio::test]
async fn ledger_is_paginated_by_cursor() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, _bt) = signup(&app, "bob").await;
    st.fund(&alice, 1_000, "test funding").unwrap();
    for _ in 0..6 {
        topup(&app, &at, &bob, 10).await;
    }

    let (status, page) = call(
        &app,
        req("GET", "/api/wallet/ledger?since=0&limit=3", None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rows = page["entries"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "limit respected");
    assert_eq!(page["has_more"].as_bool(), Some(true));
    // ascending: the cursor is the newest id seen so far
    let ids: Vec<i64> = rows.iter().map(|r| r["id"].as_i64().unwrap()).collect();
    assert_eq!(
        ids,
        {
            let mut sorted = ids.clone();
            sorted.sort_unstable();
            sorted
        },
        "rows come back in ascending id order"
    );
    let cursor = *ids.last().unwrap();

    // the next page continues above the cursor with no overlap
    let (_, next) = call(
        &app,
        req(
            "GET",
            &format!("/api/wallet/ledger?since={cursor}&limit=3"),
            None,
            Some(&at),
        ),
    )
    .await;
    let nrows = next["entries"].as_array().unwrap();
    assert_eq!(nrows.len(), 3);
    assert!(
        nrows.iter().all(|r| r["id"].as_i64().unwrap() > cursor),
        "strictly newer than the cursor"
    );

    // walking the whole way yields every row exactly once
    let mut seen = std::collections::HashSet::new();
    let mut since = 0i64;
    for _ in 0..10 {
        let (_, page) = call(
            &app,
            req(
                "GET",
                &format!("/api/wallet/ledger?since={since}&limit=2"),
                None,
                Some(&at),
            ),
        )
        .await;
        let rows = page["entries"].as_array().unwrap();
        if rows.is_empty() {
            break;
        }
        for r in rows {
            let id = r["id"].as_i64().unwrap();
            assert!(seen.insert(id), "row {id} delivered twice");
            since = since.max(id);
        }
    }
    assert_eq!(seen.len(), 7, "1 funding + 6 transfers");
    assert_eq!(
        ledger_rows(&app, &at).await.len(),
        7,
        "and the default page shows all of them"
    );
}

#[tokio::test]
async fn wallet_endpoints_require_auth() {
    let (_st, _rec) = scene().await;
    let app = app(state());
    for (method, path) in [
        ("POST", "/api/wallet/transfer"),
        ("POST", "/api/wallet/redpacket"),
        ("POST", "/api/wallet/redpacket/ffffffffffffffff/claim"),
        ("GET", "/api/wallet/balance"),
        ("GET", "/api/wallet/ledger"),
    ] {
        let body = match method {
            "POST" if path.ends_with("transfer") => Some(json!({"to_uid": "x", "amount": 1})),
            "POST" if path.ends_with("redpacket") => Some(json!({"amount": 1, "count": 1})),
            _ => None,
        };
        let (status, _) = call(&app, req(method, path, body, None)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

#[tokio::test]
async fn domain_layer_rejects_bad_inputs() {
    let (st, _rec) = scene().await;
    let alice = st.register("alice", "pw").unwrap();
    let bob = st.register("bob", "pw").unwrap();
    st.fund(&alice, 100, "seed").unwrap();

    // amounts
    assert!(st.fund("nouser00000000", 10, "x").is_err(), "unknown user");
    assert!(st.fund(&alice, 0, "x").is_err());
    assert!(st.fund(&alice, -5, "x").is_err());
    // ids
    assert!(st.transfer(&alice, "../../etc/passwd", 1, "").is_err());
    assert!(
        st.transfer(&alice, &bob, 1_000_000, "").is_err(),
        "over balance"
    );
    assert!(st.transfer(&bob, &alice, 1, "").is_err(), "bob has nothing");
    assert_eq!(st.wallet_balance(&alice).unwrap(), 100);
    assert_eq!(
        st.wallet_balance(&bob).unwrap(),
        0,
        "wallet-less user reads zero"
    );
    // packet without a conversation falls back to its own id
    let id = st.create_redpacket(&alice, 10, 2, "", None).unwrap();
    let packet = st.redpacket(&id).unwrap().unwrap();
    assert_eq!(packet.conv_id, id, "documented fallback");
    assert_eq!(st.redpacket("nosuchid00000000").unwrap(), None);
}

#[tokio::test]
async fn every_wallet_action_emits_a_custom_message_in_the_right_conversation() {
    let (st, rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    st.fund(&alice, 1_000, "test funding").unwrap();
    // 红包要发进发送者可读的真实会话（authz，审计第 5 轮）：建两人的群
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": "wallet-scene", "member_ids": [bob.clone()]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create group: {body}");
    let conv = body["group_id"].as_str().unwrap().to_string();
    rec.take();

    topup(&app, &at, &bob, 100).await;
    let transfer_event = rec.take().pop().expect("one message per transfer");
    assert_eq!(
        transfer_event.conv_id,
        wxlike_platform::direct_conv_id(&alice, &bob),
        "a transfer rides the DM conversation"
    );
    assert_eq!(transfer_event.to, vec![bob.clone()]);

    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 20, "count": 2, "conv_id": conv})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["redpacket_id"].as_str().unwrap().to_string();
    let packet_event = rec.take().pop().expect("packet announcement");
    assert_eq!(
        packet_event.conv_id, conv,
        "posted into the conversation it names"
    );

    call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            None,
            Some(&bt),
        ),
    )
    .await;
    let claim_event = rec.take().pop().expect("claim announcement");
    assert_eq!(
        claim_event.conv_id, conv,
        "the claim rides the same conversation"
    );
    assert_eq!(claim_event.sender, bob);

    let kinds = [transfer_event, packet_event, claim_event]
        .iter()
        .filter_map(|e| match &e.body {
            MsgBody::Custom { kind, .. } => Some(kind.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec![
            "wallet.transfer",
            "wallet.redpacket",
            "wallet.redpacket.claim"
        ]
    );
    // funding is a domain-only seam: no HTTP endpoint, no announcement
    assert_eq!(st.money_supply().unwrap(), 1_000);
}
