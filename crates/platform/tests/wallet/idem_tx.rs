//! P0 资金幂等回归：幂等占位与扣款/发红包并入**同一事务**。
//!
//! 覆盖：
//! * 并发 32 次同 `(user,key)` 转账只扣一次（其余 Replay/409）；
//! * 扣款后、提交前故障注入 → 事务回滚（余额/占位/账本全不变），重试只扣一次；
//! * 红包同构（并发只冻结一次、崩溃回滚后重试只冻结一次）；
//! * 同键异参 → Conflict（HTTP 409），不动钱。
//!
//! 这些用例走库层直调（`WalletLedger::transfer_idem` /
//! `create_redpacket_idem`），与 `one_hundred_concurrent_transfers_*` 同理：
//! HTTP 面有 Send 写闸门，并发守恒属于账本不变式；HTTP 形状由
//! `idempotency.rs` 与本文件末尾的漂移用例覆盖。

use super::*;

/// 并发 N=32 次同键转账：恰好 1 次 Done，其余全部 Replay，总扣款=单笔金额。
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_same_key_transfer_debits_once() {
    let st = state();
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice_conc_idem").await;
    let (bob, _) = signup(&app, "bob_conc_idem").await;
    st.fund(&alice, 10_000, "test").unwrap();

    let tasks: Vec<_> = (0..32)
        .map(|_| {
            let st = st.clone();
            let alice = alice.clone();
            let bob = bob.clone();
            tokio::task::spawn_blocking(move || {
                st.transfer_idem(&alice, &bob, 100, "rent", "conc-key", "conc-hash")
            })
        })
        .collect();
    let results = futures_util::future::join_all(tasks).await;

    let mut done = 0usize;
    let mut replay = 0usize;
    let mut errors = 0usize;
    let mut done_id: Option<String> = None;
    let mut replay_ids: Vec<String> = Vec::new();
    for joined in results {
        let outcome = joined.expect("no task may panic");
        match outcome {
            Ok(WalletIdemOutcome::Done(id)) => {
                done += 1;
                done_id = Some(id);
            }
            Ok(WalletIdemOutcome::Replay(value)) => {
                replay += 1;
                replay_ids.push(
                    value["transfer_id"]
                        .as_str()
                        .expect("replay carries transfer_id")
                        .to_string(),
                );
            }
            Err(_) => errors += 1,
        }
    }
    assert_eq!(done, 1, "exactly one request executes: {done}");
    assert_eq!(replay, 31, "the rest replay the first response: {replay}");
    assert_eq!(errors, 0, "no 409/error under SQLite serialization");
    let expected = done_id.expect("one done id");
    assert!(
        replay_ids.iter().all(|id| id == &expected),
        "all replays return the first transfer id {expected}: {replay_ids:?}"
    );

    assert_eq!(st.wallet_balance(&alice).unwrap(), 9_900);
    assert_eq!(st.wallet_balance(&bob).unwrap(), 100);

    let outs = ledger_rows(&app, &at)
        .await
        .into_iter()
        .filter(|r| r["kind"].as_str() == Some("transfer_out"))
        .count();
    assert_eq!(outs, 1, "exactly one transfer_out ledger row");

    let conn = st.db().lock().expect("db lock");
    let done_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM wallet_idem WHERE user_id = ?1 AND key = ?2 AND state = 'done'",
            rusqlite::params![alice, "conc-key"],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(done_rows, 1, "one committed done placeholder");
}

/// 崩溃注入：扣款后、提交前失败 → 整笔回滚；重试同键同参成功且只扣一次。
#[tokio::test]
async fn crash_after_debit_rolls_back_and_retry_debits_once() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice_crash_idem").await;
    let (bob, _) = signup(&app, "bob_crash_idem").await;
    st.fund(&alice, 1_000, "test").unwrap();

    // 打开故障点：扣款成功后返回 Err，事务回滚。
    st.fault_inject_after_debit(true);
    let crashed = st.transfer_idem(&alice, &bob, 100, "rent", "crash-key", "crash-hash");
    assert!(crashed.is_err(), "fault injection must abort the transaction");
    st.fault_inject_after_debit(false);

    // 回滚断言：余额未变、占位行消失、无 transfer_out 账本。
    assert_eq!(st.wallet_balance(&alice).unwrap(), 1_000);
    assert_eq!(st.wallet_balance(&bob).unwrap(), 0);
    {
        let conn = st.db().lock().expect("db lock");
        let idem_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM wallet_idem WHERE user_id = ?1 AND key = ?2",
                rusqlite::params![alice, "crash-key"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(idem_rows, 0, "rolled-back claim must not persist");
    }
    let outs = ledger_rows(&app, &at)
        .await
        .into_iter()
        .filter(|r| r["kind"].as_str() == Some("transfer_out"))
        .count();
    assert_eq!(outs, 0, "no ledger row after rollback");

    // 重试同键同参：Fresh（占位已随回滚消失）→ 成功，只扣一次。
    let first = st
        .transfer_idem(&alice, &bob, 100, "rent", "crash-key", "crash-hash")
        .unwrap();
    let id = match first {
        WalletIdemOutcome::Done(id) => id,
        WalletIdemOutcome::Replay(_) => panic!("retry after crash must execute, not replay"),
    };
    assert_eq!(st.wallet_balance(&alice).unwrap(), 900);
    assert_eq!(st.wallet_balance(&bob).unwrap(), 100);

    // 再重试：命中 done → Replay，不再扣款。
    let second = st
        .transfer_idem(&alice, &bob, 100, "rent", "crash-key", "crash-hash")
        .unwrap();
    match second {
        WalletIdemOutcome::Replay(value) => {
            assert_eq!(value["transfer_id"].as_str(), Some(id.as_str()));
        }
        WalletIdemOutcome::Done(_) => panic!("second retry must replay"),
    }
    assert_eq!(st.wallet_balance(&alice).unwrap(), 900);
    let outs = ledger_rows(&app, &at)
        .await
        .into_iter()
        .filter(|r| r["kind"].as_str() == Some("transfer_out"))
        .count();
    assert_eq!(outs, 1, "retry debits exactly once");
}

/// 红包同构：并发 32 次同键只冻结一次。
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn concurrent_same_key_redpacket_freezes_once() {
    let st = state();
    let app = app(st.clone());
    let (alice, _at) = signup(&app, "alice_conc_rp").await;
    let (bob, _) = signup(&app, "bob_conc_rp").await;
    st.fund(&alice, 10_000, "test").unwrap();
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);

    let tasks: Vec<_> = (0..32)
        .map(|_| {
            let st = st.clone();
            let alice = alice.clone();
            let conv = conv.clone();
            tokio::task::spawn_blocking(move || {
                st.create_redpacket_idem(
                    &alice,
                    100,
                    1,
                    "包",
                    Some(&conv),
                    "rp-conc-key",
                    "rp-conc-hash",
                )
            })
        })
        .collect();
    let results = futures_util::future::join_all(tasks).await;

    let mut done = 0usize;
    let mut replay = 0usize;
    let mut errors = 0usize;
    let mut done_id: Option<String> = None;
    let mut replay_ids: Vec<String> = Vec::new();
    for joined in results {
        let outcome = joined.expect("no task may panic");
        match outcome {
            Ok(WalletIdemOutcome::Done(id)) => {
                done += 1;
                done_id = Some(id);
            }
            Ok(WalletIdemOutcome::Replay(value)) => {
                replay += 1;
                replay_ids.push(
                    value["redpacket_id"]
                        .as_str()
                        .expect("replay carries redpacket_id")
                        .to_string(),
                );
            }
            Err(_) => errors += 1,
        }
    }
    assert_eq!(done, 1, "exactly one redpacket executes: {done}");
    assert_eq!(replay, 31, "the rest replay: {replay}");
    assert_eq!(errors, 0);
    let expected = done_id.expect("one done id");
    assert!(
        replay_ids.iter().all(|id| id == &expected),
        "all replays return the first redpacket id {expected}: {replay_ids:?}"
    );

    assert_eq!(st.wallet_balance(&alice).unwrap(), 9_900);
    let conn = st.db().lock().expect("db lock");
    let rp_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM redpackets WHERE from_uid = ?1",
            rusqlite::params![alice],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rp_rows, 1, "exactly one redpacket row");
    let idem_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM wallet_idem WHERE user_id = ?1 AND key = ?2 AND state = 'done'",
            rusqlite::params![alice, "rp-conc-key"],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(idem_rows, 1);
}

/// 红包崩溃注入：冻结扣款后、提交前失败 → 回滚；重试只冻结一次。
#[tokio::test]
async fn crash_after_redpacket_debit_rolls_back_and_retry_freezes_once() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, _at) = signup(&app, "alice_crash_rp").await;
    let (bob, _) = signup(&app, "bob_crash_rp").await;
    st.fund(&alice, 1_000, "test").unwrap();
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);

    st.fault_inject_after_debit(true);
    let crashed = st.create_redpacket_idem(
        &alice,
        100,
        1,
        "包",
        Some(&conv),
        "rp-crash-key",
        "rp-crash-hash",
    );
    assert!(crashed.is_err(), "fault injection must abort the tx");
    st.fault_inject_after_debit(false);

    assert_eq!(st.wallet_balance(&alice).unwrap(), 1_000);
    {
        let conn = st.db().lock().expect("db lock");
        let idem_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM wallet_idem WHERE user_id = ?1 AND key = ?2",
                rusqlite::params![alice, "rp-crash-key"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(idem_rows, 0, "rolled-back claim must vanish");
        let rp_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM redpackets WHERE from_uid = ?1",
                rusqlite::params![alice],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rp_rows, 0, "no redpacket row after rollback");
    }

    let first = st
        .create_redpacket_idem(
            &alice,
            100,
            1,
            "包",
            Some(&conv),
            "rp-crash-key",
            "rp-crash-hash",
        )
        .unwrap();
    let id = match first {
        WalletIdemOutcome::Done(id) => id,
        WalletIdemOutcome::Replay(_) => panic!("retry after crash must execute"),
    };
    assert_eq!(st.wallet_balance(&alice).unwrap(), 900);

    let second = st
        .create_redpacket_idem(
            &alice,
            100,
            1,
            "包",
            Some(&conv),
            "rp-crash-key",
            "rp-crash-hash",
        )
        .unwrap();
    match second {
        WalletIdemOutcome::Replay(value) => {
            assert_eq!(value["redpacket_id"].as_str(), Some(id.as_str()));
        }
        WalletIdemOutcome::Done(_) => panic!("second retry must replay"),
    }
    assert_eq!(st.wallet_balance(&alice).unwrap(), 900);
}

/// 同键异参（转账/红包）在域层直接 Conflict，且一分钱都不动。
#[tokio::test]
async fn same_key_different_hash_conflicts_without_moving_money() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, _at) = signup(&app, "alice_drift").await;
    let (bob, _) = signup(&app, "bob_drift").await;
    st.fund(&alice, 1_000, "test").unwrap();
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);

    let first = st
        .transfer_idem(&alice, &bob, 100, "rent", "drift-key", "hash-1")
        .unwrap();
    assert!(matches!(first, WalletIdemOutcome::Done(_)));
    let drifted = st.transfer_idem(&alice, &bob, 200, "rent", "drift-key", "hash-2");
    assert!(
        matches!(drifted, Err(wxlike_platform::PlatformError::Conflict(_))),
        "param drift must be Conflict: {drifted:?}"
    );
    assert_eq!(st.wallet_balance(&alice).unwrap(), 900);

    let rp_first = st
        .create_redpacket_idem(&alice, 100, 1, "包", Some(&conv), "rp-drift-key", "hash-1")
        .unwrap();
    assert!(matches!(rp_first, WalletIdemOutcome::Done(_)));
    let rp_drift = st.create_redpacket_idem(
        &alice,
        200,
        1,
        "包",
        Some(&conv),
        "rp-drift-key",
        "hash-2",
    );
    assert!(
        matches!(rp_drift, Err(wxlike_platform::PlatformError::Conflict(_))),
        "redpacket param drift must be Conflict: {rp_drift:?}"
    );
    // 转账 100 + 红包 100 各扣一次，漂移请求未再扣款。
    assert_eq!(st.wallet_balance(&alice).unwrap(), 800);
}

/// HTTP 面：红包同键异参返回 409，且不冻结第二笔。
#[tokio::test]
async fn redpacket_param_drift_over_http_returns_409() {
    let (st, _rec) = scene().await;
    let app = app(st.clone());
    let (alice, at) = signup(&app, "alice_rp_drift_http").await;
    let (bob, _) = signup(&app, "bob_rp_drift_http").await;
    st.fund(&alice, 1_000, "test").unwrap();
    let conv = wxlike_platform::direct_conv_id(&alice, &bob);

    let (s1, b1) = post_with_header(
        &app,
        "/api/wallet/redpacket",
        json!({"amount": 100, "count": 1, "conv_id": conv}),
        &at,
        ("Idempotency-Key", "rp-http-drift"),
    )
    .await;
    assert_eq!(s1, StatusCode::OK, "{b1}");

    let (s2, b2) = post_with_header(
        &app,
        "/api/wallet/redpacket",
        json!({"amount": 200, "count": 1, "conv_id": conv}),
        &at,
        ("Idempotency-Key", "rp-http-drift"),
    )
    .await;
    assert_eq!(s2, StatusCode::CONFLICT, "{b2}");
    assert_eq!(st.wallet_balance(&alice).unwrap(), 900, "drift must not freeze money");
}
