//! `hold` / `release_hold` / `capture_hold` 的 PG 异步编排。
//!
//! 锁额状态机（held → released/captured）用条件 UPDATE 做 CAS；幂等重放与
//! 账户/币种/借记校验拆成独立小函数，保证每个函数 ≤60 行、认知点 ≤20。

use sqlx::postgres::PgPool;
use sqlx::Row;
use wxlike_persistence::{LedgerHoldRow, LedgerPostingInput, LedgerTransactionRow};

use crate::{LedgerError, Result};

use super::helpers::balance_sum;
use super::helpers::check_debit_availability;
use super::helpers::ensure_period_open;
use super::helpers::hold_row_from;
use super::helpers::insert_entries;
use super::helpers::insert_journal;
use super::helpers::journal_id;
use super::helpers::load_account_meta;
use super::helpers::load_transaction_by_key;
use super::helpers::locked_sum;
use super::helpers::prepare_debits;
use super::posting::replay_same_journal;

const HOLD_SELECT: &str = "SELECT account, amount_minor, currency, status, journal_id, \
     created_at, updated_at, request_digest FROM ledger_holds WHERE business_key = $1";

/// 锁额行的可捕获字段（capture 只需要账户/金额/币种/状态）。
struct CapturableHold {
    account: String,
    amount: i64,
    currency: String,
}

async fn fetch_hold_row(
    conn: &mut sqlx::PgConnection,
    key: &str,
) -> Result<Option<sqlx::postgres::PgRow>> {
    Ok(sqlx::query(HOLD_SELECT)
        .bind(key)
        .fetch_optional(conn)
        .await?)
}

async fn load_hold_row(conn: &mut sqlx::PgConnection, key: &str) -> Result<LedgerHoldRow> {
    let row = sqlx::query(HOLD_SELECT).bind(key).fetch_one(conn).await?;
    hold_row_from(&row, key)
}

/// 同键摘要一致则重放既有锁额；摘要冲突报错；不存在返回 `None`。
async fn replay_hold_if_same(
    conn: &mut sqlx::PgConnection,
    key: &str,
    digest: &str,
) -> Result<Option<LedgerHoldRow>> {
    let Some(row) = fetch_hold_row(conn, key).await? else {
        return Ok(None);
    };
    let existing_digest: String = row.get(7);
    if existing_digest != digest {
        return Err(LedgerError::IdempotencyConflict);
    }
    Ok(Some(hold_row_from(&row, key)?))
}

/// 锁账户行、校验币种与可用余额（booked - locked ≥ 冻结额）。
async fn lock_hold_account(
    conn: &mut sqlx::PgConnection,
    account: &str,
    currency: &str,
    amount_minor: i64,
) -> Result<()> {
    sqlx::query("SELECT 1 FROM ledger_accounts WHERE name = $1 FOR UPDATE")
        .bind(account)
        .execute(&mut *conn)
        .await?;
    let meta = load_account_meta(conn, account)
        .await?
        .ok_or_else(|| LedgerError::UnknownAccount(account.to_string()))?;
    if meta.currency != currency {
        return Err(LedgerError::CurrencyMismatch {
            left: wxlike_types::Currency::parse(&meta.currency)?,
            right: wxlike_types::Currency::parse(currency)?,
        });
    }
    let booked = balance_sum(conn, account).await?;
    let held = locked_sum(conn, account).await?;
    let available = booked
        .checked_sub(held)
        .ok_or(LedgerError::VolumeOverflow {
            account: account.to_string(),
            current: booked,
            amount: -held,
        })?;
    if available < amount_minor {
        return Err(LedgerError::InsufficientFunds(
            account.to_string(),
            available,
        ));
    }
    Ok(())
}

async fn insert_hold(
    conn: &mut sqlx::PgConnection,
    key: &str,
    account: &str,
    amount_minor: i64,
    currency: &str,
    digest: &str,
    now_ms: i64,
) -> Result<u64> {
    Ok(sqlx::query(
        "INSERT INTO ledger_holds
            (business_key, account, amount_minor, currency, status, request_digest, created_at, updated_at)
         VALUES ($1, $2, $3, $4, 'held', $5, $6, $6)
         ON CONFLICT (business_key) DO NOTHING",
    )
    .bind(key)
    .bind(account)
    .bind(amount_minor)
    .bind(currency)
    .bind(digest)
    .bind(now_ms)
    .execute(&mut *conn)
    .await?
    .rows_affected())
}

/// `hold` 事务体（不 own 事务）：幂等重放 → 锁账户校验 → 插入（冲突回查）。
/// 调用方负责 begin/commit/rollback；重放路径直接返回既有锁额，不回滚外层事务。
///
/// 返回 `(锁额行, inserted)`：`inserted == true` 表示本事务成功插入新锁额，
/// 仓储包装器应 commit；`false` 表示幂等重放/冲突回查（无成功写入），仓储
/// 包装器沿用旧实现显式 rollback。外部事务 API 丢弃该标记，由调用方决定提交。
pub(crate) async fn hold_on(
    conn: &mut sqlx::PgConnection,
    key: &str,
    account: &str,
    amount_minor: i64,
    currency: &str,
    now_ms: i64,
    digest: &str,
) -> Result<(LedgerHoldRow, bool)> {
    if let Some(row) = replay_hold_if_same(conn, key, digest).await? {
        return Ok((row, false));
    }
    lock_hold_account(conn, account, currency, amount_minor).await?;
    let affected = insert_hold(conn, key, account, amount_minor, currency, digest, now_ms).await?;
    if affected == 0 {
        let row = replay_hold_if_same(conn, key, digest)
            .await?
            .ok_or(LedgerError::IdempotencyConflict)?;
        return Ok((row, false));
    }
    let row = load_hold_row(conn, key).await?;
    Ok((row, true))
}

/// `hold` 仓储入口：自开事务；新锁额提交，幂等重放沿用旧实现显式 rollback；
/// 出错时 `tx` drop 自动回滚。
pub(super) async fn hold_async(
    pool: &PgPool,
    key: &str,
    account: &str,
    amount_minor: i64,
    currency: &str,
    now_ms: i64,
    digest: &str,
) -> Result<LedgerHoldRow> {
    let mut tx = pool.begin().await?;
    let (out, inserted) = hold_on(
        &mut tx,
        key,
        account,
        amount_minor,
        currency,
        now_ms,
        digest,
    )
    .await?;
    if inserted {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    Ok(out)
}

async fn hold_status(conn: &mut sqlx::PgConnection, key: &str) -> Result<String> {
    sqlx::query("SELECT status FROM ledger_holds WHERE business_key = $1")
        .bind(key)
        .fetch_optional(conn)
        .await?
        .map(|row| row.get::<String, _>(0))
        .ok_or_else(|| LedgerError::UnknownHold(key.to_string()))
}

/// `held` 状态的 CAS 翻转；并发抢先时回查最新状态并按 released/captured 分流。
async fn release_held(conn: &mut sqlx::PgConnection, key: &str, now_ms: i64) -> Result<()> {
    let affected = sqlx::query(
        "UPDATE ledger_holds SET status = 'released', updated_at = $1
         WHERE business_key = $2 AND status = 'held'",
    )
    .bind(now_ms)
    .bind(key)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if affected == 1 {
        return Ok(());
    }
    match hold_status(conn, key).await?.as_str() {
        "released" => Ok(()),
        "captured" => Err(LedgerError::HoldAlreadyCaptured(key.to_string())),
        _ => Err(LedgerError::BadInput("invalid hold status")),
    }
}

/// `release_hold` 事务体（不 own 事务）：released 幂等、captured 报错、held 走 CAS。
/// 调用方负责 begin/commit/rollback；released 幂等路径不写库。
///
/// 返回 `changed`：`true` 表示本事务完成 held→released CAS，仓储包装器应
/// commit；`false` 表示重复 released 幂等无写入，仓储包装器沿用旧实现显式
/// rollback。外部事务 API 丢弃该标记。
pub(crate) async fn release_hold_on(
    conn: &mut sqlx::PgConnection,
    key: &str,
    now_ms: i64,
) -> Result<bool> {
    let status = hold_status(conn, key).await?;
    match status.as_str() {
        "released" => Ok(false),
        "captured" => Err(LedgerError::HoldAlreadyCaptured(key.to_string())),
        "held" => {
            release_held(conn, key, now_ms).await?;
            Ok(true)
        }
        _ => Err(LedgerError::BadInput("invalid hold status")),
    }
}

/// `release_hold` 仓储入口：自开事务；CAS 翻转提交，重复 released 沿用旧实现
/// 显式 rollback；出错时 `tx` drop 自动回滚。
pub(super) async fn release_hold_async(pool: &PgPool, key: &str, now_ms: i64) -> Result<()> {
    let mut tx = pool.begin().await?;
    let changed = release_hold_on(&mut tx, key, now_ms).await?;
    if changed {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    Ok(())
}

async fn load_capturable_hold(
    conn: &mut sqlx::PgConnection,
    hold_key: &str,
) -> Result<CapturableHold> {
    let row = sqlx::query(HOLD_SELECT)
        .bind(hold_key)
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| LedgerError::UnknownHold(hold_key.to_string()))?;
    let status: String = row.get(3);
    match status.as_str() {
        "captured" => return Err(LedgerError::HoldAlreadyCaptured(hold_key.to_string())),
        "released" => return Err(LedgerError::HoldReleased(hold_key.to_string())),
        "held" => {}
        _ => return Err(LedgerError::BadInput("invalid hold status")),
    }
    Ok(CapturableHold {
        account: row.get(0),
        amount: row.get(1),
        currency: row.get(2),
    })
}

fn validate_capture_debit(hold: &CapturableHold, req: &LedgerPostingInput) -> Result<()> {
    if req.currency != hold.currency {
        return Err(LedgerError::CurrencyMismatch {
            left: wxlike_types::Currency::parse(&hold.currency)?,
            right: wxlike_types::Currency::parse(&req.currency)?,
        });
    }
    // 与 SQLite `store::hold::require_capture_line` 对齐：汇总该账户全部匹配行，
    // 拒绝同账户贷方/零行，净额必须恰为 `-hold.amount`，防 `[debit -100,
    // credit +100]` 净额 0 被首行命中误放行。
    let mut net = 0i64;
    let mut matched = 0usize;
    for line in req.lines.iter().filter(|l| l.account == hold.account) {
        if line.amount_minor >= 0 {
            return Err(LedgerError::BadInput("capture must debit the held amount"));
        }
        net = net
            .checked_add(line.amount_minor)
            .ok_or(LedgerError::Overflow)?;
        matched += 1;
    }
    if matched == 0 {
        return Err(LedgerError::BadInput("capture must debit the held amount"));
    }
    let expected = hold.amount.checked_neg().ok_or(LedgerError::Overflow)?;
    if net != expected {
        return Err(LedgerError::BadInput("capture must debit the held amount"));
    }
    Ok(())
}

/// held → captured 的 CAS 翻转；返回受影响行数（1=本事务抢到，0=并发抢先）。
async fn cas_capture_hold(
    conn: &mut sqlx::PgConnection,
    hold_key: &str,
    journal_id: &str,
    now_ms: i64,
) -> Result<u64> {
    let affected = sqlx::query(
        "UPDATE ledger_holds SET status = 'captured', journal_id = $1, updated_at = $2
         WHERE business_key = $3 AND status = 'held'",
    )
    .bind(journal_id)
    .bind(now_ms)
    .bind(hold_key)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    Ok(affected)
}

/// CAS 落败（hold 已被并发翻转）后的终态分流：同键同 journal 已捕获则回读
/// 既有交易幂等重放；已释放报 HoldReleased；其余报 HoldAlreadyCaptured。
///
/// 命中已捕获 journal 时必须再校验请求摘要（#669 #8）：同一 `hold_key` +
/// 同一 `business_key` 但金额/分录不同（digest 不一致）属于同键异参，
/// 不得被误判为幂等重放而返回别人的交易。
async fn replay_after_cas_lost(
    conn: &mut sqlx::PgConnection,
    hold_key: &str,
    jid: &str,
    business_key: &str,
    digest: &str,
) -> Result<LedgerTransactionRow> {
    let existing = load_hold_row(conn, hold_key).await?;
    if existing.status == "captured" && existing.journal_id.as_deref() == Some(jid) {
        return replay_same_journal(conn, business_key, digest)
            .await?
            .ok_or(LedgerError::IdempotencyConflict);
    }
    if existing.status == "released" {
        return Err(LedgerError::HoldReleased(hold_key.to_string()));
    }
    Err(LedgerError::HoldAlreadyCaptured(hold_key.to_string()))
}

/// 正式 journal 插入撞唯一键（并发同键捕获）时，回读既有交易做幂等重放。
async fn replay_after_journal_conflict(
    conn: &mut sqlx::PgConnection,
    business_key: &str,
    digest: &str,
) -> Result<LedgerTransactionRow> {
    replay_same_journal(conn, business_key, digest)
        .await?
        .ok_or(LedgerError::IdempotencyConflict)
}

/// 写入正式分录并回读刚插入的交易；回读缺失属于内部一致性错误，显式报错。
async fn insert_and_load_capture(
    conn: &mut sqlx::PgConnection,
    req: &LedgerPostingInput,
    now_ms: i64,
) -> Result<LedgerTransactionRow> {
    insert_entries(conn, req, now_ms).await?;
    load_transaction_by_key(conn, &req.business_key)
        .await?
        .ok_or(LedgerError::BadInput("journal just inserted"))
}

/// `capture_hold` 事务体（不 own 事务）：幂等重放 → 锁额状态/借记校验 → CAS →
/// 写正式分录。调用方负责 begin/commit/rollback；重放/冲突回查路径直接返回
/// 既有交易，**不**回滚外层事务（外部事务调用方可能还要在同一事务内继续写
/// commerce_* 表）。
///
/// 返回 `(交易, applied)`：`applied == true` 表示本事务完成 CAS + 正式分录写入，
/// 仓储包装器应 commit；`false` 表示幂等重放/并发冲突回查（含 CAS 落败与
/// journal 唯一键冲突回查），仓储包装器沿用旧实现显式 rollback（journal 冲突
/// 路径会一并撤销本事务已成功的 hold CAS 翻转，严格保持旧 trait 行为）。
/// 外部事务 API 丢弃该标记，由调用方决定提交或回滚。
pub(crate) async fn capture_hold_on(
    conn: &mut sqlx::PgConnection,
    hold_key: &str,
    req: &LedgerPostingInput,
    now_ms: i64,
    digest: &str,
) -> Result<(LedgerTransactionRow, bool)> {
    if let Some(txn) = replay_same_journal(conn, &req.business_key, digest).await? {
        return Ok((txn, false));
    }
    let hold = load_capturable_hold(conn, hold_key).await?;
    validate_capture_debit(&hold, req)?;
    // 捕获也是正式入账：落入已关账区间同样拒绝（与 SQLite capture_hold_in 对齐）。
    ensure_period_open(conn, &req.currency, now_ms).await?;
    // 统一锁序：先按账户名确定性地 `FOR UPDATE` 锁全部借记账户（与 hold_async
    // 的"先账户后冻结"一致，避免 capture 先锁 hold 行再等账户锁造成死锁），
    // 再做 hold 状态 CAS。余额复查放在 CAS 之后：此时本事务已把 hold 翻成
    // captured，locked_sum 不再计入该冻结额，可用余额口径才正确。
    let net = prepare_debits(conn, req).await?;
    let jid = journal_id(&req.business_key);
    let affected = cas_capture_hold(conn, hold_key, &jid, now_ms).await?;
    if affected == 0 {
        // 并发抢先翻转：回查 hold 终态，同键已捕获则幂等重放（含摘要校验），
        // 否则按状态冲突报错。
        let txn = replay_after_cas_lost(conn, hold_key, &jid, &req.business_key, digest).await?;
        return Ok((txn, false));
    }
    check_debit_availability(conn, &net).await?;
    let inserted = insert_journal(conn, req, digest, now_ms).await?;
    if inserted == 0 {
        let txn = replay_after_journal_conflict(conn, &req.business_key, digest).await?;
        return Ok((txn, false));
    }
    let txn = insert_and_load_capture(conn, req, now_ms).await?;
    Ok((txn, true))
}

/// `capture_hold` 仓储入口：自开事务；成功捕获提交，幂等/冲突回查沿用旧实现
/// 显式 rollback；出错时 `tx` drop 自动回滚。
pub(super) async fn capture_hold_async(
    pool: &PgPool,
    hold_key: &str,
    req: &LedgerPostingInput,
    now_ms: i64,
    digest: &str,
) -> Result<LedgerTransactionRow> {
    let mut tx = pool.begin().await?;
    let (txn, applied) = capture_hold_on(&mut tx, hold_key, req, now_ms, digest).await?;
    if applied {
        tx.commit().await?;
    } else {
        tx.rollback().await?;
    }
    Ok(txn)
}

#[cfg(test)]
mod tests {
    use super::super::helpers::journal_id;
    use super::super::PgLedgerRepo;
    use super::*;
    use crate::repo::LedgerRepo;
    use wxlike_persistence::{LedgerPostingInput, LedgerPostingLine};

    const NOW: i64 = 1_700_000_000_000;

    fn post_req(key: &str, kind: &str, lines: &[(&str, i64)]) -> LedgerPostingInput {
        LedgerPostingInput {
            business_key: key.to_string(),
            kind: kind.to_string(),
            currency: "CNY".to_string(),
            memo: "test".to_string(),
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

    #[test]
    fn validate_capture_debit_rejects_non_debit_or_unbalanced_lines() {
        let hold = CapturableHold {
            account: "alice".to_string(),
            amount: 100,
            currency: "CNY".to_string(),
        };
        assert!(
            validate_capture_debit(&hold, &post_req("c1", "capture", &[("alice", 100)])).is_err()
        );
        assert!(validate_capture_debit(&hold, &post_req("c2", "capture", &[])).is_err());
        assert!(
            validate_capture_debit(&hold, &post_req("c3", "capture", &[("alice", -50)])).is_err()
        );
        assert!(
            validate_capture_debit(&hold, &post_req("c4", "capture", &[("alice", -100)])).is_ok()
        );
    }

    #[tokio::test]
    async fn replay_helpers_cover_cas_lost_and_journal_conflict_paths() {
        let Some(base) = std::env::var("WXLIKE_TEST_PG_URL")
            .ok()
            .filter(|s| !s.is_empty())
        else {
            eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG hold 重放单测（本地无 PG）");
            return;
        };
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let schema = format!("wxlike_hold_replay_{}_{}", std::process::id(), nanos);
        let sep = if base.contains('?') { '&' } else { '?' };
        let url = format!("{base}{sep}options=-csearch_path%3D{schema}");
        let repo = PgLedgerRepo::open(&url).await.expect("open temp PG schema");
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(repo.pool())
            .await
            .expect("create temp schema");
        repo.init_schema().await.expect("init ledger schema");

        for (name, kind) in [("rev", "revenue"), ("alice", "wallet"), ("bob", "wallet")] {
            repo.create_account(name, kind, "CNY", "virtual", "owner", NOW)
                .await
                .expect("create account");
        }
        repo.post_checked(
            &post_req("fund", "deposit", &[("rev", -1_000), ("alice", 1_000)]),
            NOW,
        )
        .await
        .expect("fund");
        repo.hold("h1", "alice", 100, "CNY", NOW)
            .await
            .expect("hold h1");
        let cap = post_req("cap-1", "capture", &[("alice", -100), ("bob", 100)]);
        repo.capture_hold("h1", &cap, NOW)
            .await
            .expect("capture h1");
        let jid = journal_id("cap-1");
        let digest = repo
            .stored_request_digest("cap-1")
            .await
            .expect("digest query")
            .expect("digest present");

        repo.hold("h2", "alice", 100, "CNY", NOW)
            .await
            .expect("hold h2");
        repo.release_hold("h2", NOW).await.expect("release h2");
        // 重复解冻走冗余释放幂等路径（触发 release_hold_async 的 rollback 分支）。
        repo.release_hold("h2", NOW)
            .await
            .expect("release h2 idempotent");
        repo.hold("h3", "alice", 100, "CNY", NOW)
            .await
            .expect("hold h3");

        let mut tx = repo.pool.begin().await.expect("tx");
        let got = replay_after_cas_lost(&mut tx, "h1", &jid, "cap-1", &digest)
            .await
            .expect("captured replay");
        assert_eq!(got.id, jid);
        tx.rollback().await.expect("rollback");

        // #669 #8 回归：同 hold_key + 同 business_key 但请求摘要不同（同键异参），
        // 不得误判为幂等重放，必须报 IdempotencyConflict（旧实现跳过 digest 校验，
        // 会直接回读并返回赢家交易）。
        let mut tx = repo.pool.begin().await.expect("tx");
        let conflict = replay_after_cas_lost(&mut tx, "h1", &jid, "cap-1", "tampered-digest").await;
        assert!(
            matches!(conflict, Err(LedgerError::IdempotencyConflict)),
            "same key with different params must conflict: {conflict:?}"
        );
        tx.rollback().await.expect("rollback");

        let mut tx = repo.pool.begin().await.expect("tx");
        match replay_after_cas_lost(&mut tx, "h2", &jid, "cap-1", &digest).await {
            Err(LedgerError::HoldReleased(key)) => assert_eq!(key, "h2"),
            other => panic!("released hold must fail as HoldReleased: {other:?}"),
        }
        tx.rollback().await.expect("rollback");

        let mut tx = repo.pool.begin().await.expect("tx");
        match replay_after_cas_lost(&mut tx, "h3", &jid, "cap-1", &digest).await {
            Err(LedgerError::HoldAlreadyCaptured(key)) => assert_eq!(key, "h3"),
            other => panic!("held hold must fail as HoldAlreadyCaptured: {other:?}"),
        }
        tx.rollback().await.expect("rollback");

        let mut tx = repo.pool.begin().await.expect("tx");
        let got = replay_after_journal_conflict(&mut tx, "cap-1", &digest)
            .await
            .expect("journal replay");
        assert_eq!(got.id, jid);
        match replay_after_journal_conflict(&mut tx, "missing-key", "digest").await {
            Err(LedgerError::IdempotencyConflict) => {}
            other => panic!("missing journal must be idempotency conflict: {other:?}"),
        }
        tx.rollback().await.expect("rollback");

        // 并发同键捕获：赢家落正式分录，落败方走 CAS 落败回查（覆盖
        // replay_after_cas_lost 幂等路径），全部调用都应收敛到同一笔交易。
        repo.hold("h4", "alice", 100, "CNY", NOW)
            .await
            .expect("hold h4");
        let cap4 = post_req("cap-4", "capture", &[("alice", -100), ("bob", 100)]);
        let mut handles = Vec::new();
        for _ in 0..6 {
            let repo = repo.clone();
            let cap4 = cap4.clone();
            handles.push(tokio::task::spawn(async move {
                repo.capture_hold("h4", &cap4, NOW).await
            }));
        }
        for handle in handles {
            let txn = handle
                .await
                .expect("capture join")
                .expect("concurrent capture replay");
            assert_eq!(txn.business_key, "cap-4");
        }
        assert_eq!(repo.balance_minor("alice").await.expect("balance"), 800);

        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(repo.pool())
            .await
            .expect("drop temp schema");
    }
}
