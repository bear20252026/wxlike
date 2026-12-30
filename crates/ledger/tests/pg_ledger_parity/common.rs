//! `pg_ledger_parity` 的共享夹具与业务脚本。
//!
//! 真实 PG19 parity 的入口在 `parity.rs`，并发双写在 `concurrency.rs`；
//! 这里只放两边共用的常量、快照类型、业务脚本和临时 schema 生命周期。
//! 仓储端口 [`wxlike_ledger::LedgerRepo`] 已统一为 async，脚本与夹具均在
//! `#[tokio::test]` 上下文内 `.await`。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_ledger::{LedgerError, LedgerRepo, PgLedgerRepo};
use wxlike_persistence::{
    LedgerApplyOutcome, LedgerClosingReport, LedgerPostingInput, LedgerPostingLine,
};

pub(crate) const NOW: i64 = 1_700_000_000_000;
pub(crate) const DAY: &str = "2026-12-04";
pub(crate) const DAY_START: i64 = 1_700_000_000_000;
pub(crate) const DAY_END: i64 = 1_700_000_001_000;

pub(crate) fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub(crate) fn post_req(
    key: &str,
    kind: &str,
    memo: &str,
    lines: &[(&str, i64)],
) -> LedgerPostingInput {
    LedgerPostingInput {
        business_key: key.to_string(),
        kind: kind.to_string(),
        currency: "CNY".to_string(),
        memo: memo.to_string(),
        asset: None,
        metadata: Vec::new(),
        lines: lines
            .iter()
            .map(|(account, amount)| LedgerPostingLine {
                account: (*account).to_string(),
                amount_minor: *amount,
            })
            .collect(),
    }
}

pub(crate) fn err_tag(e: &LedgerError) -> &'static str {
    match e {
        LedgerError::InsufficientFunds(..) => "insufficient",
        LedgerError::IdempotencyConflict => "idem_conflict",
        LedgerError::ClosingConflict(..) => "closing_conflict",
        LedgerError::HoldAlreadyCaptured(..) => "hold_captured",
        LedgerError::UnknownHold(..) => "unknown_hold",
        LedgerError::DuplicateAccount(..) => "duplicate_account",
        _ => "other",
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct KeySnap {
    pub(crate) key: String,
    pub(crate) tx_id: String,
    pub(crate) outcome: String,
    pub(crate) entries: Vec<(i64, String, i64)>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct HoldSnap {
    pub(crate) key: String,
    pub(crate) status: String,
    pub(crate) amount: i64,
    pub(crate) journal_id: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct ClosingSnap {
    pub(crate) day: String,
    pub(crate) currency: String,
    pub(crate) debits: i64,
    pub(crate) credits: i64,
    pub(crate) entry_count: i64,
    pub(crate) locked: i64,
    pub(crate) balance_total: i64,
    pub(crate) checksum: String,
    pub(crate) closed_at: i64,
}

#[rustfmt::skip]
impl From<LedgerClosingReport> for ClosingSnap {
    fn from(r: LedgerClosingReport) -> Self {
        Self { day: r.day, currency: r.currency, debits: r.debits, credits: r.credits,
               entry_count: r.entry_count, locked: r.locked, balance_total: r.balance_total,
               checksum: r.checksum, closed_at: r.closed_at }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Snap {
    pub(crate) balances: Vec<(String, i64, i64, i64)>,
    pub(crate) keys: Vec<KeySnap>,
    pub(crate) holds: Vec<HoldSnap>,
    pub(crate) closings: Vec<ClosingSnap>,
    pub(crate) closing_balances: Vec<(String, i64)>,
    pub(crate) alice_statement: Vec<(String, i64, String, i64)>,
    pub(crate) conservation: bool,
    pub(crate) verify_journals_ok: bool,
    pub(crate) insufficient_tag: String,
    pub(crate) idem_conflict_tag: String,
    pub(crate) hold_conflict_tag: String,
    pub(crate) closing_conflict_tag: String,
    pub(crate) pay_bad_absent: bool,
}

/// 同一套业务脚本，SQLite 与 PG 各跑一遍（async 端口，逐方法 `.await`）。
pub(crate) async fn run_script<R: LedgerRepo>(repo: &R) -> Result<Snap, LedgerError> {
    // 1) 开户（含幂等）。
    for (name, kind) in [("rev", "revenue"), ("alice", "wallet"), ("bob", "wallet")] {
        repo.create_account(name, kind, "CNY", "virtual", "owner", NOW)
            .await?;
    }
    repo.create_account("rev", "revenue", "CNY", "virtual", "owner", NOW)
        .await?;
    assert!(matches!(
        repo.create_account("rev", "wallet", "CNY", "virtual", "owner", NOW)
            .await,
        Err(LedgerError::DuplicateAccount(_))
    ));

    // 2) 充值：rev 借记 1,000,000，alice 贷记。
    let fund = post_req(
        "fund-1",
        "deposit",
        "充值",
        &[("rev", -1_000_000), ("alice", 1_000_000)],
    );
    repo.post_checked(&fund, NOW).await?;

    // 3) 消费：alice → bob 30,000。
    let pay = post_req(
        "pay-1",
        "payment",
        "消费",
        &[("alice", -30_000), ("bob", 30_000)],
    );
    repo.post_checked(&pay, NOW).await?;

    // 4) 余额不足：alice 借 9,999,999，必须被拒且不落分录。
    let bad = post_req(
        "pay-bad",
        "payment",
        "超额",
        &[("alice", -9_999_999), ("bob", 9_999_999)],
    );
    let insufficient_tag = match repo.post_checked(&bad, NOW).await {
        Err(e) => err_tag(&e).to_string(),
        Ok(_) => panic!("余额不足必须拒绝"),
    };
    let pay_bad_absent = repo.transaction_by_key("pay-bad").await?.is_none();

    // 5) 重复幂等键：同参重放 → Replayed；同键异参 → 冲突。
    let replay = repo.post_checked(&pay, NOW).await?;
    assert_eq!(replay.outcome, LedgerApplyOutcome::Replayed);
    let mut changed = pay.clone();
    changed.lines[0].amount_minor = -30_001;
    changed.lines[1].amount_minor = 30_001;
    let idem_conflict_tag = match repo.post_checked(&changed, NOW).await {
        Err(e) => err_tag(&e).to_string(),
        Ok(_) => panic!("同键异参必须报幂等冲突"),
    };

    // 6) 锁额：alice 冻结 20,000；同键同参幂等；同键异参冲突。
    let hold1 = repo.hold("hold-1", "alice", 20_000, "CNY", NOW).await?;
    assert_eq!(hold1.status, "held");
    let hold1_dup = repo.hold("hold-1", "alice", 20_000, "CNY", NOW).await?;
    assert_eq!(hold1_dup.status, "held");
    let hold_conflict_tag = match repo.hold("hold-1", "alice", 20_001, "CNY", NOW).await {
        Err(e) => err_tag(&e).to_string(),
        Ok(_) => panic!("同锁键异参必须冲突"),
    };

    // 7) 释放 hold-1。
    repo.release_hold("hold-1", NOW).await?;

    // 8) 再次锁额并捕获：hold-2 20,000 → 正式分录 alice -20,000 / bob +20,000。
    let hold2 = repo.hold("hold-2", "alice", 20_000, "CNY", NOW).await?;
    assert_eq!(hold2.status, "held");
    let cap = post_req(
        "cap-1",
        "capture",
        "捕获",
        &[("alice", -20_000), ("bob", 20_000)],
    );
    let cap_tx = repo.capture_hold("hold-2", &cap, NOW).await?;
    assert_eq!(cap_tx.business_key, "cap-1");

    // 9) 流水（alice）。
    let statement = repo.statement("alice", None, 200).await?;
    let alice_statement: Vec<(String, i64, String, i64)> = statement
        .items
        .iter()
        .map(|e| {
            (
                e.journal_id.clone(),
                e.seq,
                e.account.clone(),
                e.amount_minor,
            )
        })
        .collect();

    // 10) 守恒与借贷校验。
    let conservation = repo.total_sum_is_zero().await?;
    repo.verify_journals().await?;

    // 11) 日结：写快照 → 重复同参幂等 → 改区间冲突 → 复核 → 余额快照。
    let closings = repo.close_range(DAY, DAY_START, DAY_END, NOW).await?;
    assert_eq!(closings.len(), 1);
    let closings_again = repo.close_range(DAY, DAY_START, DAY_END, NOW).await?;
    assert_eq!(closings_again, closings);
    let closing_conflict_tag = match repo.close_range(DAY, DAY_START, DAY_END + 1, NOW).await {
        Err(e) => err_tag(&e).to_string(),
        Ok(_) => panic!("改日结区间必须冲突"),
    };
    repo.verify_closing(DAY).await?;
    // 已关账区间拒绝补记（SQLite 与 PG 同口径）；拒绝不得改变快照。
    let after_close = post_req(
        "pay-after-close",
        "payment",
        "关账后补记",
        &[("alice", -1), ("bob", 1)],
    );
    assert!(
        matches!(
            repo.post_checked(&after_close, NOW).await,
            Err(LedgerError::ClosingConflict(..))
        ),
        "已关账期间的新记账必须拒绝"
    );
    let closing_balances = repo.closing_balances(DAY, "CNY").await?;

    assert_eq!(repo.closings(DAY).await?.len(), 1);

    // 12) 汇总快照（余额/冻结/可用 + 每笔交易 + 锁额 + 日结）。
    assert!(repo.load_account("alice").await?.is_some());
    let mut balances = Vec::new();
    for account in ["rev", "alice", "bob"] {
        let b = repo.balance_minor(account).await?;
        let l = repo.locked_minor(account).await?;
        let a = repo.available_minor(account).await?;
        balances.push((account.to_string(), b, l, a));
    }

    assert!(repo.stored_request_digest("fund-1").await?.is_some());
    let mut keys = Vec::new();
    for key in ["fund-1", "pay-1", "cap-1"] {
        let tx = repo.transaction_by_key(key).await?.expect("交易应存在");
        keys.push(KeySnap {
            key: key.to_string(),
            tx_id: tx.id,
            outcome: if key == "pay-1" {
                "applied_or_replayed".into()
            } else {
                "applied".into()
            },
            entries: tx
                .entries
                .iter()
                .map(|e| (e.seq, e.account.clone(), e.amount_minor))
                .collect(),
        });
    }

    #[rustfmt::skip]
    let holds: Vec<HoldSnap> = vec![
        repo.hold("hold-1", "alice", 20_000, "CNY", NOW).await?,
        repo.hold("hold-2", "alice", 20_000, "CNY", NOW).await?,
    ]
    .into_iter()
    .map(|h| HoldSnap { key: h.business_key, status: h.status, amount: h.amount_minor,
                        journal_id: h.journal_id })
    .collect();

    let closings_snap: Vec<ClosingSnap> = closings.into_iter().map(ClosingSnap::from).collect();
    let closing_balances_snap: Vec<(String, i64)> = closing_balances
        .into_iter()
        .map(|b| (b.account, b.balance_minor))
        .collect();

    Ok(Snap {
        balances,
        keys,
        holds,
        closings: closings_snap,
        closing_balances: closing_balances_snap,
        alice_statement,
        conservation,
        verify_journals_ok: true,
        insufficient_tag,
        idem_conflict_tag,
        hold_conflict_tag,
        closing_conflict_tag,
        pay_bad_absent,
    })
}

pub(crate) async fn setup_pg(url: &str) -> (PgLedgerRepo, String) {
    let schema = format!("wxlike_ledger_parity_{}_{}", std::process::id(), nanos());
    let sep = if url.contains('?') { '&' } else { '?' };
    let pg_url = format!("{url}{sep}options=-csearch_path%3D{schema}");
    let pg = PgLedgerRepo::open(&pg_url)
        .await
        .expect("真实连接 PG19 并建池");
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(pg.pool())
        .await
        .expect("create temp schema");
    pg.init_schema()
        .await
        .expect("init ledger schema in temp schema");
    (pg, schema)
}

pub(crate) async fn teardown_pg(pg: &PgLedgerRepo, schema: &str) {
    let _ = sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(pg.pool())
        .await;
}
