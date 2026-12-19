//! redpacket：由 wallet.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[tokio::test]
async fn redpacket_freezes_the_full_total_at_creation() {
    let (st, rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    st.fund(&alice, 1_000, "test funding").unwrap();
    rec.take();

    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 200, "count": 4, "memo": "新年快乐"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["redpacket_id"].as_str().unwrap().to_string();

    // frozen: the whole 200 left the sender immediately
    assert_eq!(balance_of(&app, &at).await, 800);
    let packet = st.redpacket(&id).unwrap().unwrap();
    assert_eq!(packet.total, 200);
    assert_eq!(packet.count, 4);
    assert_eq!(packet.claimed, 0);
    assert_eq!(packet.claimed_total, 0);
    assert_eq!(packet.status, "open");
    assert_eq!(
        packet.expire_at,
        packet.created_at + wxlike_platform::REDPACKET_TTL_MS as i64
    );
    assert_eq!(
        st.money_supply().unwrap(),
        1_000,
        "frozen money still exists"
    );

    // announcement carries the Custom payload
    let events = rec.take();
    assert_eq!(events.len(), 1);
    match &events[0].body {
        MsgBody::Custom { kind, payload } => {
            assert_eq!(kind, "wallet.redpacket");
            assert_eq!(payload["redpacket_id"], id.as_str());
        }
        other => panic!("expected Custom, got {other:?}"),
    }
}

#[tokio::test]
async fn non_member_claim_is_forbidden_over_http() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_carol, ct) = signup(&app, "carol").await;
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);
    st.fund(&alice, 1_000, "test funding").unwrap();

    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 100, "count": 1, "conv_id": conv})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["redpacket_id"].as_str().unwrap().to_string();

    // 非成员即使拿到红包 id 也必须 403；不能占名额、不能拿钱。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            None,
            Some(&ct),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let packet = st.redpacket(&id).unwrap().unwrap();
    assert_eq!(packet.claimed, 0);
    assert_eq!(packet.claimed_total, 0);

    // 会话成员仍可领。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// #636 P1：旧无 `conv_id` 回退包（HTTP 创建后 `conv_id` 落为红包自身 id）对第三方
/// 领取必须 403；名额/金额不动。发送者自领另由 `claimable` 自领禁令拦截，未领余额
/// 由过期 sweep 退回（领域层另有存量 `conv_id=''` 与全额退款测试）。
#[tokio::test]
async fn legacy_standalone_packet_claim_is_forbidden_over_http() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;
    st.fund(&alice, 1_000, "test funding").unwrap();

    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 100, "count": 1})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["redpacket_id"].as_str().unwrap().to_string();

    // 第三方（bob）即使拿到红包 id 也不能领。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let packet = st.redpacket(&id).unwrap().unwrap();
    assert_eq!(packet.claimed, 0);
    assert_eq!(packet.claimed_total, 0);
}

/// A1: 3 shares, 5 claimers — exactly 3 succeed and the total is conserved.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn exactly_count_claims_succeed_and_the_total_is_conserved() {
    let st = state();
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    // five claimers, none of them the sender (the owner may not grab their own
    // packet, which is asserted separately)
    let mut tokens = Vec::new();
    let mut claim_uids = Vec::new();
    for i in 1..=5 {
        let (uid, tk) = signup(&app, &format!("claim{i}")).await;
        claim_uids.push(uid);
        tokens.push(tk);
    }
    st.fund(&alice, 1_000, "test funding").unwrap();

    // #636 P1：无 conv 的旧回退包不再对第三方开放领取；并发守恒用例改在真实群
    // 会话内进行（5 名领取者均为群成员）。
    let (gstatus, gbody) = call(
        &app,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": "claim-group", "member_ids": claim_uids})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(gstatus, StatusCode::OK, "create group: {gbody}");
    let conv = gbody["group_id"].as_str().unwrap().to_string();

    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 100, "count": 3, "conv_id": conv})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = body["redpacket_id"].as_str().unwrap().to_string();

    // five people grab three shares, concurrently
    let tasks: Vec<_> = tokens
        .iter()
        .map(|tk| {
            let app = app.clone();
            let tk = tk.clone();
            let id = id.clone();
            tokio::spawn(async move {
                call(
                    &app,
                    req(
                        "POST",
                        &format!("/api/wallet/redpacket/{id}/claim"),
                        None,
                        Some(&tk),
                    ),
                )
                .await
            })
        })
        .collect();
    let results = futures_util::future::join_all(tasks).await;

    let mut gained: Vec<i64> = Vec::new();
    let mut refused = 0;
    for r in results {
        let (status, body) = r.unwrap();
        if status == StatusCode::OK {
            gained.push(body["amount"].as_i64().unwrap());
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "overflow claim: {body}");
            refused += 1;
        }
    }
    assert_eq!(gained.len(), 3, "exactly three claims succeed");
    assert_eq!(refused, 2, "the other two are told it is empty");

    // every share is positive and the shares sum to the frozen total
    assert!(gained.iter().all(|g| *g > 0), "no zero shares");
    assert_eq!(gained.iter().sum::<i64>(), 100, "total conserved exactly");

    let packet = st.redpacket(&id).unwrap().unwrap();
    assert_eq!(packet.claimed, 3);
    assert_eq!(packet.claimed_total, 100);
    assert_eq!(packet.status, "finished", "auto-closes when empty");
    assert_eq!(balance_of(&app, &at).await, 900, "sender already paid out");
    assert_eq!(st.money_supply().unwrap(), 1_000, "system total unchanged");
}

#[tokio::test]
async fn claiming_twice_is_refused_and_creates_no_flow() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);
    st.fund(&alice, 500, "test funding").unwrap();

    let (_, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 60, "count": 2, "conv_id": conv})),
            Some(&at),
        ),
    )
    .await;
    let id = body["redpacket_id"].as_str().unwrap().to_string();

    let (status, first) = call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let share = first["amount"].as_i64().unwrap();

    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "one share per person");
    assert_eq!(balance_of(&app, &bt).await, share, "not credited twice");
    assert_eq!(
        ledger_rows(&app, &bt)
            .await
            .iter()
            .filter(|r| r["kind"].as_str() == Some("redpacket_in"))
            .count(),
        1,
        "one ledger row"
    );
}

#[tokio::test]
async fn expired_packet_refunds_the_remainder() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);
    st.fund(&alice, 1_000, "test funding").unwrap();

    let (_, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 300, "count": 3, "conv_id": conv})),
            Some(&at),
        ),
    )
    .await;
    let id = body["redpacket_id"].as_str().unwrap().to_string();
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

    let claimed = st.redpacket(&id).unwrap().unwrap().claimed_total;
    assert!(claimed > 0 && claimed < 300, "one of three shares claimed");

    // A1 asserts the refund path without waiting a day: force the deadline past
    {
        let c = st.db().lock().expect("db lock");
        c.execute(
            "UPDATE redpackets SET expire_at = ?1 WHERE id = ?2",
            rusqlite::params![1i64, id],
        )
        .unwrap();
    }
    let swept = st.sweep_expired_redpackets().unwrap();
    assert_eq!(swept, 1);

    let packet = st.redpacket(&id).unwrap().unwrap();
    assert_eq!(packet.status, "expired");
    assert_eq!(
        balance_of(&app, &at).await,
        1_000 - 300 + (300 - claimed),
        "unclaimed remainder returned"
    );
    let refunds: Vec<_> = ledger_rows(&app, &at)
        .await
        .into_iter()
        .filter(|r| r["kind"].as_str() == Some("redpacket_refund"))
        .collect();
    assert_eq!(refunds.len(), 1, "the refund is itself a ledger row");
    assert_eq!(refunds[0]["amount"].as_i64(), Some(300 - claimed));
    assert_eq!(refunds[0]["ref_id"].as_str().unwrap(), id);

    // a second sweep changes nothing
    assert_eq!(st.sweep_expired_redpackets().unwrap(), 0);
    assert_eq!(
        st.money_supply().unwrap(),
        1_000,
        "conservation holds through refund"
    );

    // and an expired packet refuses further claims
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn packet_sizes_that_cannot_be_split_are_refused() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    st.fund(&alice, 1_000, "test funding").unwrap();

    // 5 units across 7 people would need fractional shares
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 5, "count": 7})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    for (amount, count) in [(100i64, 0i64), (100, -1), (0, 1), (-5, 2)] {
        let (status, _) = call(
            &app,
            req(
                "POST",
                "/api/wallet/redpacket",
                Some(json!({"amount": amount, "count": count})),
                Some(&at),
            ),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "amount {amount} count {count}"
        );
    }
    assert_eq!(balance_of(&app, &at).await, 1_000, "nothing was frozen");
}

#[tokio::test]
async fn claim_identity_comes_from_the_token_not_the_body() {
    // A2: forging another claimer must not be possible
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, _ct) = signup(&app, "carol").await;
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);
    st.fund(&alice, 1_000, "test funding").unwrap();

    let (_, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 10, "count": 2, "conv_id": conv})),
            Some(&at),
        ),
    )
    .await;
    let id = body["redpacket_id"].as_str().unwrap().to_string();

    // bob claims, naming carol in the body
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            Some(json!({"user_id": carol, "by": carol})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let packet = st.redpacket(&id).unwrap().unwrap();
    let claimers: Vec<String> = {
        let c = st.db().lock().expect("db lock");
        let raw: String = c
            .query_row(
                "SELECT claimers FROM redpackets WHERE id = ?1",
                rusqlite::params![id],
                |r| r.get(0),
            )
            .unwrap();
        serde_json::from_str(&raw).unwrap()
    };
    assert_eq!(claimers, vec![bob.clone()], "the caller is the claimer");
    // shares are drawn randomly, so assert the invariants rather than a value
    let share = {
        let c = st.db().lock().expect("db lock");
        c.query_row(
            "SELECT claimed_total FROM redpackets WHERE id = ?1",
            rusqlite::params![id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert!(
        (1..=9).contains(&share),
        "share {share} leaves >=1 for the last claimer"
    );
    assert_eq!(
        balance_of(&app, &bt).await,
        share,
        "bob holds exactly his share"
    );
    assert_eq!(
        balance_of(&app, &{
            let (_, body) = call(
                &app,
                req(
                    "POST",
                    "/api/login",
                    Some(json!({"name": "carol", "password": "pw"})),
                    None,
                ),
            )
            .await;
            body["token"].as_str().unwrap().to_string()
        })
        .await,
        0,
        "carol got nothing"
    );
    assert_eq!(packet.claimed, 1);
}

#[tokio::test]
async fn claiming_unknown_or_finished_packet_is_refused() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, ct) = signup(&app, "carol").await;
    st.fund(&alice, 1_000, "test funding").unwrap();

    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket/deadbeef00000000/claim",
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown packet");

    // 领完/重复领取用例改在真实群会话内进行（bob、carol 均为成员）。
    let (gstatus, gbody) = call(
        &app,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": "finished-group", "member_ids": [bob.clone(), carol.clone()]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(gstatus, StatusCode::OK, "create group: {gbody}");
    let conv = gbody["group_id"].as_str().unwrap().to_string();

    let (_, body) = call(
        &app,
        req(
            "POST",
            "/api/wallet/redpacket",
            Some(json!({"amount": 4, "count": 2, "conv_id": conv})),
            Some(&at),
        ),
    )
    .await;
    let id = body["redpacket_id"].as_str().unwrap().to_string();
    for tk in [&bt, &ct] {
        let (status, _) = call(
            &app,
            req(
                "POST",
                &format!("/api/wallet/redpacket/{id}/claim"),
                None,
                Some(tk),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/wallet/redpacket/{id}/claim"),
            None,
            Some(&alice_token(&app, &at).await),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "exhausted: {body}");

    // the third claimer created no ledger row at all
    assert_eq!(
        ledger_rows(&app, &alice_token(&app, &at).await)
            .await
            .iter()
            .filter(|r| r["kind"].as_str() == Some("redpacket_in"))
            .count(),
        0
    );
    assert_eq!(st.money_supply().unwrap(), 1_000);
}
