//! #684 Stage 3B-1d：`wxlike_ledger::pg_tx` 外部事务内联 API 的 PG-only 测试。
//!
//! 验证调用方持有同一个 `sqlx::Transaction` 时：
//! 1. create_account → post_checked → balance/locked → hold → capture_hold 全部在
//!    同一事务内可见，调用方 commit 后账本持久化；
//! 2. 事务内幂等重放（post/hold/capture）直接返回 Replayed/既有行，不回滚外层
//!    事务，后续写入仍能继续并随 commit 落库；
//! 3. 调用方 rollback 后，开户/记账/锁额全部回滚（transaction_by_key、余额、
//!    账户、锁额行数均为空）。
//!
//! 与 `parity.rs` 一样 gated 在 `WXLIKE_TEST_PG_URL`；未设置时直接 return，
//! 命名以 `postgres_` 开头以便 CI 按 filter 选择。

use wxlike_ledger::pg_tx;
use wxlike_ledger::{
    request_digest, request_digest_hex, Asset, Currency, LedgerError, Metadata, PostingLine,
    PostingRequest,
};
use wxlike_persistence::{LedgerApplyOutcome, LedgerPostingInput, LedgerRepo};

use crate::common::{post_req, setup_pg, teardown_pg, NOW};

/// 用与 `PgLedgerRepo::post_checked` 相同的构造/摘要管道计算请求摘要，
/// 保证测试传给 `pg_tx::post_checked` 的 digest 与库内冻结摘要一致。
fn post_digest(req: &LedgerPostingInput) -> String {
    let currency = Currency::parse(&req.currency).expect("test currency");
    let lines = req
        .lines
        .iter()
        .map(|l| PostingLine {
            account: l.account.clone(),
            amount: l.amount_minor,
        })
        .collect();
    let mut model =
        PostingRequest::new(req.business_key.clone(), req.kind.clone(), currency, lines)
            .with_memo(req.memo.clone());
    if let Some(asset) = &req.asset {
        model = model.with_asset(Asset::parse(asset).expect("test asset"));
    }
    if !req.metadata.is_empty() {
        model =
            model.with_metadata(Metadata::from_pairs(req.metadata.clone()).expect("test metadata"));
    }
    request_digest(&model).expect("test digest")
}

#[test]
fn pg_ledger_external_tx_inline_commit_and_rollback() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 pg_tx 外部事务测试（本地无 PG）");
        return;
    };

    let (pg, schema) = setup_pg(&url);

    // ---- 提交路径：同一外层事务内完成开户/记账/锁额/捕获，commit 后可见 ----
    pg.block_on(async {
        let mut tx = pg.pool().begin().await.expect("begin commit tx");

        pg_tx::create_account(
            &mut tx, "ext-rev", "revenue", "CNY", "virtual", "owner", NOW,
        )
        .await
        .expect("create ext-rev");
        pg_tx::create_account(
            &mut tx,
            "ext-alice",
            "wallet",
            "CNY",
            "virtual",
            "owner",
            NOW,
        )
        .await
        .expect("create ext-alice");
        // 同参幂等开户。
        pg_tx::create_account(
            &mut tx, "ext-rev", "revenue", "CNY", "virtual", "owner", NOW,
        )
        .await
        .expect("idempotent create account");
        // 异参开户必须冲突，且不影响外层事务继续使用。
        assert!(
            matches!(
                pg_tx::create_account(&mut tx, "ext-rev", "wallet", "CNY", "virtual", "owner", NOW)
                    .await,
                Err(LedgerError::DuplicateAccount(_))
            ),
            "异参开户必须 DuplicateAccount"
        );

        let fund = post_req(
            "ext-fund-1",
            "deposit",
            "外部事务充值",
            &[("ext-rev", -1_000_000), ("ext-alice", 1_000_000)],
        );
        let fund_digest = post_digest(&fund);
        let report = pg_tx::post_checked(&mut tx, &fund, NOW, &fund_digest)
            .await
            .expect("post fund");
        assert_eq!(report.outcome, LedgerApplyOutcome::Applied);

        // 同事务内幂等重放：必须直接返回 Replayed，不得回滚外层事务。
        let replay = pg_tx::post_checked(&mut tx, &fund, NOW, &fund_digest)
            .await
            .expect("fund replay");
        assert_eq!(replay.outcome, LedgerApplyOutcome::Replayed);
        assert_eq!(replay.transaction.business_key, "ext-fund-1");

        // 事务内余额/冻结读取（含不存在账户的 None 口径）。
        assert_eq!(
            pg_tx::balance_minor(&mut tx, "ext-alice")
                .await
                .expect("bal"),
            Some(1_000_000)
        );
        assert_eq!(
            pg_tx::locked_minor(&mut tx, "ext-alice")
                .await
                .expect("locked"),
            Some(0)
        );
        assert_eq!(
            pg_tx::balance_minor(&mut tx, "ext-missing")
                .await
                .expect("missing bal"),
            None
        );
        assert!(!pg_tx::account_exists(&mut tx, "ext-missing")
            .await
            .expect("exists"));

        // 锁额 + 同键重放（重放不得回滚外层事务）。
        let hold_digest = request_digest_hex(&["hold", "ext-alice", "CNY", "100000"]);
        let hold = pg_tx::hold(
            &mut tx,
            "ext-hold-1",
            "ext-alice",
            100_000,
            "CNY",
            NOW,
            &hold_digest,
        )
        .await
        .expect("hold");
        assert_eq!(hold.status, "held");
        let hold_again = pg_tx::hold(
            &mut tx,
            "ext-hold-1",
            "ext-alice",
            100_000,
            "CNY",
            NOW,
            &hold_digest,
        )
        .await
        .expect("hold replay");
        assert_eq!(hold_again.status, "held");
        assert_eq!(
            pg_tx::locked_minor(&mut tx, "ext-alice")
                .await
                .expect("locked after hold"),
            Some(100_000)
        );

        // 解冻 + 重复解冻幂等（覆盖 release_hold_on 的 held→released 与
        // released 幂等两条路径，且不误回滚外层事务）。
        let rel_digest = request_digest_hex(&["hold", "ext-alice", "CNY", "1000"]);
        pg_tx::hold(
            &mut tx,
            "ext-hold-rel",
            "ext-alice",
            1_000,
            "CNY",
            NOW,
            &rel_digest,
        )
        .await
        .expect("hold for release");
        pg_tx::release_hold(&mut tx, "ext-hold-rel", NOW)
            .await
            .expect("release hold");
        pg_tx::release_hold(&mut tx, "ext-hold-rel", NOW)
            .await
            .expect("release hold idempotent");
        assert_eq!(
            pg_tx::locked_minor(&mut tx, "ext-alice")
                .await
                .expect("locked after release"),
            Some(100_000)
        );

        // 捕获：ext-alice 借记 100,000，ext-rev 贷记 100,000。
        let cap = post_req(
            "ext-cap-1",
            "capture",
            "外部事务捕获",
            &[("ext-alice", -100_000), ("ext-rev", 100_000)],
        );
        let cap_digest = post_digest(&cap);
        let cap_tx = pg_tx::capture_hold(&mut tx, "ext-hold-1", &cap, NOW, &cap_digest)
            .await
            .expect("capture");
        assert_eq!(cap_tx.business_key, "ext-cap-1");

        // 捕获幂等重放：同键同参返回既有交易，不回滚外层事务。
        let cap_replay = pg_tx::capture_hold(&mut tx, "ext-hold-1", &cap, NOW, &cap_digest)
            .await
            .expect("capture replay");
        assert_eq!(cap_replay.business_key, "ext-cap-1");

        assert_eq!(
            pg_tx::locked_minor(&mut tx, "ext-alice")
                .await
                .expect("locked after capture"),
            Some(0)
        );
        assert_eq!(
            pg_tx::balance_minor(&mut tx, "ext-alice")
                .await
                .expect("bal after capture"),
            Some(900_000)
        );

        // 流水/守恒校验在同一事务快照内可读。
        let page = pg_tx::statement(&mut tx, "ext-alice", None, 100)
            .await
            .expect("statement");
        assert!(
            page.items.iter().any(|e| e.journal_id == cap_tx.id),
            "流水应包含捕获分录"
        );
        pg_tx::verify_journals(&mut tx)
            .await
            .expect("verify journals");
        assert!(pg_tx::total_sum_is_zero(&mut tx).await.expect("sum zero"));

        tx.commit().await.expect("commit outer tx");
        Ok::<(), LedgerError>(())
    })
    .expect("commit-phase block_on");

    // commit 后用独立连接（同步 trait 仓储）验证持久化。
    assert_eq!(
        pg.balance_minor("ext-alice").expect("committed balance"),
        900_000
    );
    assert_eq!(pg.locked_minor("ext-alice").expect("committed locked"), 0);
    assert!(pg.transaction_by_key("ext-fund-1").expect("q").is_some());
    assert!(pg.transaction_by_key("ext-cap-1").expect("q").is_some());
    assert!(pg.load_account("ext-rev").expect("q").is_some());
    let committed_statement = pg.statement("ext-alice", None, 100).expect("statement");
    assert!(committed_statement
        .items
        .iter()
        .any(|e| e.account == "ext-alice" && e.amount_minor == -100_000));

    // ---- 回滚路径：post 之后 rollback，开户/记账/锁额全部消失 ----
    pg.block_on(async {
        let mut tx = pg.pool().begin().await.expect("begin rollback tx");

        pg_tx::create_account(
            &mut tx,
            "ext-rb-rev",
            "revenue",
            "CNY",
            "virtual",
            "owner",
            NOW,
        )
        .await
        .expect("create rb-rev");
        pg_tx::create_account(
            &mut tx,
            "ext-rb-alice",
            "wallet",
            "CNY",
            "virtual",
            "owner",
            NOW,
        )
        .await
        .expect("create rb-alice");

        let fund = post_req(
            "ext-rb-fund",
            "deposit",
            "回滚充值",
            &[("ext-rb-rev", -1_000_000), ("ext-rb-alice", 1_000_000)],
        );
        let fund_digest = post_digest(&fund);
        let report = pg_tx::post_checked(&mut tx, &fund, NOW, &fund_digest)
            .await
            .expect("rb post");
        assert_eq!(report.outcome, LedgerApplyOutcome::Applied);
        assert_eq!(
            pg_tx::balance_minor(&mut tx, "ext-rb-alice")
                .await
                .expect("rb tx bal"),
            Some(1_000_000),
            "回滚前事务内应可见未提交写入"
        );

        let hold_digest = request_digest_hex(&["hold", "ext-rb-alice", "CNY", "50000"]);
        pg_tx::hold(
            &mut tx,
            "ext-rb-hold",
            "ext-rb-alice",
            50_000,
            "CNY",
            NOW,
            &hold_digest,
        )
        .await
        .expect("rb hold");
        assert_eq!(
            pg_tx::locked_minor(&mut tx, "ext-rb-alice")
                .await
                .expect("rb tx locked"),
            Some(50_000)
        );

        tx.rollback().await.expect("rollback outer tx");
        Ok::<(), LedgerError>(())
    })
    .expect("rollback-phase block_on");

    // 回滚后独立连接：账户/交易/锁额均不存在。
    assert!(
        pg.load_account("ext-rb-rev").expect("q").is_none(),
        "回滚后 ext-rb-rev 必须不存在"
    );
    assert!(
        pg.load_account("ext-rb-alice").expect("q").is_none(),
        "回滚后 ext-rb-alice 必须不存在"
    );
    assert!(
        pg.transaction_by_key("ext-rb-fund").expect("q").is_none(),
        "回滚后 ext-rb-fund 交易必须不存在"
    );

    pg.block_on(async {
        let mut conn = pg.pool().acquire().await.expect("acquire verify conn");
        assert_eq!(
            pg_tx::balance_minor(&mut conn, "ext-rb-alice")
                .await
                .expect("rb bal"),
            None,
            "回滚后余额应为 None（账户不存在，不隐式开户）"
        );
        assert_eq!(
            pg_tx::locked_minor(&mut conn, "ext-rb-alice")
                .await
                .expect("rb locked"),
            None
        );
        assert!(!pg_tx::account_exists(&mut conn, "ext-rb-rev")
            .await
            .expect("rb exists"));
        let hold_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM ledger_holds WHERE business_key = $1")
                .bind("ext-rb-hold")
                .fetch_one(&mut *conn)
                .await
                .expect("count rb holds");
        assert_eq!(hold_count, 0, "回滚后锁额行必须不存在");
        Ok::<(), LedgerError>(())
    })
    .expect("post-rollback verify block_on");

    teardown_pg(&pg, &schema);
}
