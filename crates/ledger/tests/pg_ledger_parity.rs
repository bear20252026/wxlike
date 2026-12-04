//! G00-04 账本 SQLite↔PostgreSQL 语义 parity 测试（真实 PG19，禁止假执行器）。
//!
//! 运行：
//! ```sh
//! WXLIKE_TEST_PG_URL='postgresql://postgres:postgres@127.0.0.1:5432/postgres' \
//!   cargo test -p wxlike-ledger --test pg_ledger_parity -- --nocapture
//! ```
//! 未设置 `WXLIKE_TEST_PG_URL` 时直接 return（与 `crates/platform/tests/**` 一致，
//! 本地/CI 无 PG 时跳过）。设置后真连 5432，在自建临时 schema 中建 `ledger_*`
//! 表，跑完 `DROP SCHEMA ... CASCADE`，绝不触碰别人的库/schema。
//!
//! 同一套业务脚本（充值/消费/余额不足/重复幂等/锁额/捕获/释放/日结/对账）分别在
//! SQLite 临时文件库与 PG 临时 schema 上执行，断言余额、分录条数、借贷守恒、
//! 幂等结果、日结校验完全一致。并发双写不超发、重复幂等键只落一笔单独验证。

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use wxlike_ledger::{init_schema, LedgerError, PgLedgerRepo, SqliteLedgerRepo};
use wxlike_persistence::{
    LedgerApplyOutcome, LedgerClosingReport, LedgerPostingInput, LedgerPostingLine, LedgerRepo,
};

const NOW: i64 = 1_700_000_000_000;
const DAY: &str = "2026-12-04";
const DAY_START: i64 = 1_700_000_000_000;
const DAY_END: i64 = 1_700_000_001_000;

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn post_req(key: &str, kind: &str, memo: &str, lines: &[(&str, i64)]) -> LedgerPostingInput {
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

fn err_tag(e: &LedgerError) -> &'static str {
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
struct KeySnap {
    key: String,
    tx_id: String,
    outcome: String,
    entries: Vec<(i64, String, i64)>,
}

#[derive(Debug, PartialEq)]
struct HoldSnap {
    key: String,
    status: String,
    amount: i64,
    journal_id: Option<String>,
}

#[derive(Debug, PartialEq)]
struct ClosingSnap {
    day: String,
    currency: String,
    debits: i64,
    credits: i64,
    entry_count: i64,
    locked: i64,
    balance_total: i64,
    checksum: String,
    closed_at: i64,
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
struct Snap {
    balances: Vec<(String, i64, i64, i64)>,
    keys: Vec<KeySnap>,
    holds: Vec<HoldSnap>,
    closings: Vec<ClosingSnap>,
    closing_balances: Vec<(String, i64)>,
    alice_statement: Vec<(String, i64, String, i64)>,
    conservation: bool,
    verify_journals_ok: bool,
    insufficient_tag: String,
    idem_conflict_tag: String,
    hold_conflict_tag: String,
    closing_conflict_tag: String,
    pay_bad_absent: bool,
}

/// 同一套业务脚本，SQLite 与 PG 各跑一遍。
fn run_script<R: LedgerRepo<Error = LedgerError>>(repo: &R) -> Result<Snap, LedgerError> {
    // 1) 开户（含幂等）。
    for (name, kind) in [("rev", "revenue"), ("alice", "wallet"), ("bob", "wallet")] {
        repo.create_account(name, kind, "CNY", "virtual", "owner", NOW)?;
    }
    repo.create_account("rev", "revenue", "CNY", "virtual", "owner", NOW)?;

    // 2) 充值：rev 借记 1,000,000，alice 贷记。
    let fund = post_req(
        "fund-1",
        "deposit",
        "充值",
        &[("rev", -1_000_000), ("alice", 1_000_000)],
    );
    repo.post_checked(&fund, NOW)?;

    // 3) 消费：alice → bob 30,000。
    let pay = post_req(
        "pay-1",
        "payment",
        "消费",
        &[("alice", -30_000), ("bob", 30_000)],
    );
    repo.post_checked(&pay, NOW)?;

    // 4) 余额不足：alice 借 9,999,999，必须被拒且不落分录。
    let bad = post_req(
        "pay-bad",
        "payment",
        "超额",
        &[("alice", -9_999_999), ("bob", 9_999_999)],
    );
    let insufficient_tag = match repo.post_checked(&bad, NOW) {
        Err(e) => err_tag(&e).to_string(),
        Ok(_) => panic!("余额不足必须拒绝"),
    };
    let pay_bad_absent = repo.transaction_by_key("pay-bad")?.is_none();

    // 5) 重复幂等键：同参重放 → Replayed；同键异参 → 冲突。
    let replay = repo.post_checked(&pay, NOW)?;
    assert_eq!(replay.outcome, LedgerApplyOutcome::Replayed);
    let mut changed = pay.clone();
    changed.lines[0].amount_minor = -30_001;
    changed.lines[1].amount_minor = 30_001;
    let idem_conflict_tag = match repo.post_checked(&changed, NOW) {
        Err(e) => err_tag(&e).to_string(),
        Ok(_) => panic!("同键异参必须报幂等冲突"),
    };

    // 6) 锁额：alice 冻结 20,000；同键同参幂等；同键异参冲突。
    let hold1 = repo.hold("hold-1", "alice", 20_000, "CNY", NOW)?;
    assert_eq!(hold1.status, "held");
    let hold1_dup = repo.hold("hold-1", "alice", 20_000, "CNY", NOW)?;
    assert_eq!(hold1_dup.status, "held");
    let hold_conflict_tag = match repo.hold("hold-1", "alice", 20_001, "CNY", NOW) {
        Err(e) => err_tag(&e).to_string(),
        Ok(_) => panic!("同锁键异参必须冲突"),
    };

    // 7) 释放 hold-1。
    repo.release_hold("hold-1", NOW)?;

    // 8) 再次锁额并捕获：hold-2 20,000 → 正式分录 alice -20,000 / bob +20,000。
    let hold2 = repo.hold("hold-2", "alice", 20_000, "CNY", NOW)?;
    assert_eq!(hold2.status, "held");
    let cap = post_req(
        "cap-1",
        "capture",
        "捕获",
        &[("alice", -20_000), ("bob", 20_000)],
    );
    let cap_tx = repo.capture_hold("hold-2", &cap, NOW)?;
    assert_eq!(cap_tx.business_key, "cap-1");

    // 9) 流水（alice）。
    let statement = repo.statement("alice", None, 200)?;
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
    let conservation = repo.total_sum_is_zero()?;
    repo.verify_journals()?;

    // 11) 日结：写快照 → 重复同参幂等 → 改区间冲突 → 复核 → 余额快照。
    let closings = repo.close_range(DAY, DAY_START, DAY_END, NOW)?;
    assert_eq!(closings.len(), 1);
    let closings_again = repo.close_range(DAY, DAY_START, DAY_END, NOW)?;
    assert_eq!(closings_again, closings);
    let closing_conflict_tag = match repo.close_range(DAY, DAY_START, DAY_END + 1, NOW) {
        Err(e) => err_tag(&e).to_string(),
        Ok(_) => panic!("改日结区间必须冲突"),
    };
    repo.verify_closing(DAY)?;
    let closing_balances = repo.closing_balances(DAY, "CNY")?;

    // 12) 汇总快照（余额/冻结/可用 + 每笔交易 + 锁额 + 日结）。
    let mut balances = Vec::new();
    for account in ["rev", "alice", "bob"] {
        let b = repo.balance_minor(account)?;
        let l = repo.locked_minor(account)?;
        let a = repo.available_minor(account)?;
        balances.push((account.to_string(), b, l, a));
    }

    let mut keys = Vec::new();
    for key in ["fund-1", "pay-1", "cap-1"] {
        let tx = repo.transaction_by_key(key)?.expect("交易应存在");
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
        repo.hold("hold-1", "alice", 20_000, "CNY", NOW)?,
        repo.hold("hold-2", "alice", 20_000, "CNY", NOW)?,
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

fn setup_pg(url: &str) -> (PgLedgerRepo, String) {
    let schema = format!("wxlike_ledger_parity_{}_{}", std::process::id(), nanos());
    let sep = if url.contains('?') { '&' } else { '?' };
    let pg_url = format!("{url}{sep}options=-csearch_path%3D{schema}");
    let pg = PgLedgerRepo::open(&pg_url).expect("真实连接 PG19 并建池");
    pg.block_on(async {
        sqlx::query(&format!("CREATE SCHEMA {schema}"))
            .execute(pg.pool())
            .await
    })
    .expect("create temp schema");
    pg.init_schema().expect("init ledger schema in temp schema");
    (pg, schema)
}

fn teardown_pg(pg: &PgLedgerRepo, schema: &str) {
    let _ = pg.block_on(async {
        sqlx::query(&format!("DROP SCHEMA {schema} CASCADE"))
            .execute(pg.pool())
            .await
    });
}

#[test]
fn pg_ledger_sqlite_pg_parity() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG parity（本地无 PG）");
        return;
    };

    // ---- SQLite 临时文件库 ----
    let sqlite_path = std::env::temp_dir().join(format!(
        "wxlike_ledger_parity_{}_{}.db",
        std::process::id(),
        nanos()
    ));
    let conn = Connection::open(&sqlite_path).expect("open sqlite temp file");
    init_schema(&conn).expect("init sqlite schema");
    let sqlite_repo = SqliteLedgerRepo::new(&conn);
    let sqlite_snap = run_script(&sqlite_repo).expect("sqlite script");
    drop(conn);
    let _ = std::fs::remove_file(&sqlite_path);
    let _ = std::fs::remove_file(format!("{}.wal", sqlite_path.display()));
    let _ = std::fs::remove_file(format!("{}.shm", sqlite_path.display()));

    // ---- PG 临时 schema（真实 5432）----
    let (pg, schema) = setup_pg(&url);
    let version: String = pg
        .block_on(async {
            sqlx::query_scalar("select version()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("select version()");
    let db: String = pg
        .block_on(async {
            sqlx::query_scalar("select current_database()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("current_database()");
    let current_schema: String = pg
        .block_on(async {
            sqlx::query_scalar("select current_schema()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("current_schema()");
    eprintln!("PG 连接证据: version={version} db={db} schema={current_schema}");
    assert!(
        version.contains("PostgreSQL 19"),
        "必须连到 PG19，实际: {version}"
    );

    let pg_snap = run_script(&pg).expect("pg script");

    // ---- 逐字段 parity ----
    assert_eq!(sqlite_snap, pg_snap, "SQLite 与 PG 业务快照必须完全一致");

    // 关键语义的显式断言（不依赖快照对比也能证明口径）。
    let alice = sqlite_snap
        .balances
        .iter()
        .find(|(a, _, _, _)| a == "alice")
        .unwrap();
    assert_eq!(
        alice.1, 950_000,
        "alice 已入账余额 = 1,000,000 - 30,000 - 20,000"
    );
    assert_eq!(alice.2, 0, "捕获后无冻结");
    assert_eq!(alice.3, 950_000);
    assert!(sqlite_snap.conservation);
    assert!(sqlite_snap.verify_journals_ok);
    assert!(sqlite_snap.pay_bad_absent, "余额不足的分录不得落库");
    assert_eq!(sqlite_snap.insufficient_tag, "insufficient");
    assert_eq!(sqlite_snap.idem_conflict_tag, "idem_conflict");
    assert_eq!(sqlite_snap.hold_conflict_tag, "idem_conflict");
    assert_eq!(sqlite_snap.closing_conflict_tag, "closing_conflict");
    assert_eq!(sqlite_snap.closings.len(), 1);
    assert_eq!(
        sqlite_snap.closings[0].debits,
        sqlite_snap.closings[0].credits
    );
    assert_eq!(sqlite_snap.closings[0].balance_total, 0);

    teardown_pg(&pg, &schema);
}

#[test]
fn pg_ledger_concurrency_no_overissue_and_idempotent() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 并发测试");
        return;
    };
    let (pg, schema) = setup_pg(&url);

    // 账户：conc 仅 1,000 分，20 个线程各借 100 → 恰好 10 笔成功，绝不超发。
    pg.create_account("rev", "revenue", "CNY", "virtual", "", NOW)
        .unwrap();
    pg.create_account("conc", "wallet", "CNY", "virtual", "", NOW)
        .unwrap();
    pg.create_account("sink", "wallet", "CNY", "virtual", "", NOW)
        .unwrap();
    pg.post_checked(
        &post_req(
            "conc-fund",
            "deposit",
            "fund",
            &[("conc", 1_000), ("rev", -1_000)],
        ),
        NOW,
    )
    .unwrap();

    let mut ok = 0usize;
    let mut insufficient = 0usize;
    std::thread::scope(|s| {
        let mut handles = Vec::new();
        for i in 0..20 {
            let pg = pg.clone();
            handles.push(s.spawn(move || {
                let req = post_req(
                    &format!("conc-pay-{i}"),
                    "payment",
                    "并发消费",
                    &[("conc", -100), ("sink", 100)],
                );
                pg.post_checked(&req, NOW)
            }));
        }
        for h in handles {
            match h.join().unwrap() {
                Ok(_) => ok += 1,
                Err(LedgerError::InsufficientFunds(..)) => insufficient += 1,
                Err(e) => panic!("并发双写出现非预期错误: {e:?}"),
            }
        }
    });
    assert_eq!(ok, 10, "恰好 10 笔成功");
    assert_eq!(insufficient, 10, "其余 10 笔余额不足");
    assert_eq!(
        pg.balance_minor("conc").unwrap(),
        0,
        "余额必须为 0，不得为负"
    );
    assert!(pg.available_minor("conc").unwrap() >= 0);

    // 同一幂等键 10 线程并发：只落一笔（2 条分录），其余 Replayed。
    pg.create_account("dup", "wallet", "CNY", "virtual", "", NOW)
        .unwrap();
    pg.post_checked(
        &post_req(
            "dup-fund",
            "deposit",
            "fund",
            &[("dup", 1_000_000), ("rev", -1_000_000)],
        ),
        NOW,
    )
    .unwrap();
    let mut applied = 0usize;
    let mut replayed = 0usize;
    std::thread::scope(|s| {
        let mut handles = Vec::new();
        for _ in 0..10 {
            let pg = pg.clone();
            handles.push(s.spawn(move || {
                let req = post_req(
                    "dup-key",
                    "payment",
                    "并发幂等",
                    &[("dup", -100), ("sink", 100)],
                );
                pg.post_checked(&req, NOW)
            }));
        }
        for h in handles {
            match h.join().unwrap().unwrap().outcome {
                LedgerApplyOutcome::Applied => applied += 1,
                LedgerApplyOutcome::Replayed => replayed += 1,
            }
        }
    });
    assert_eq!(applied, 1, "并发同键只允许一笔 Applied");
    assert_eq!(replayed, 9, "其余 9 笔 Replayed");
    let tx = pg
        .transaction_by_key("dup-key")
        .unwrap()
        .expect("幂等交易存在");
    assert_eq!(tx.entries.len(), 2, "只落一笔交易的两条分录");
    assert_eq!(pg.balance_minor("dup").unwrap(), 999_900, "只扣一次 100");

    teardown_pg(&pg, &schema);
}
