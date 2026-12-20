//! `post_checked` 的 PG 异步编排：幂等重放、行锁复查、余额检查、写入与提交。
//!
//! 拆成自由 async 函数后，trait 方法只剩"构造摘要 + block_on"，每个函数都
//! 短于 60 行、认知点低于 20；幂等重放的三处重复分流收敛到 [`replay_same_journal`]。

use sqlx::postgres::PgPool;
use wxlike_persistence::{
    LedgerApplyOutcome, LedgerPostReport, LedgerPostingInput, LedgerTransactionRow,
};

use crate::{LedgerError, Result};

use super::helpers::{
    check_debit_availability, ensure_period_open, fetch_journal_by_key, insert_entries,
    insert_journal, load_transaction, load_transaction_by_key, prepare_debits,
};

/// 若该业务键已存在且摘要一致，返回已入账交易（调用方负责回滚事务）；
/// 摘要不一致返回 [`LedgerError::IdempotencyConflict`]；不存在返回 `None`。
pub(super) async fn replay_same_journal(
    conn: &mut sqlx::PgConnection,
    business_key: &str,
    digest: &str,
) -> Result<Option<LedgerTransactionRow>> {
    let Some(j) = fetch_journal_by_key(conn, business_key).await? else {
        return Ok(None);
    };
    if j.digest != digest {
        return Err(LedgerError::IdempotencyConflict);
    }
    let txn = load_transaction(conn, &j).await?;
    Ok(Some(txn))
}

fn replayed(txn: LedgerTransactionRow) -> LedgerPostReport {
    LedgerPostReport {
        transaction: txn,
        outcome: LedgerApplyOutcome::Replayed,
    }
}

fn applied(txn: LedgerTransactionRow) -> LedgerPostReport {
    LedgerPostReport {
        transaction: txn,
        outcome: LedgerApplyOutcome::Applied,
    }
}

/// `post_checked` 的事务体：先查幂等，再行锁 + 复查，再写 journal/分录。
pub(super) async fn post_checked_async(
    pool: &PgPool,
    req: &LedgerPostingInput,
    now_ms: i64,
    digest: &str,
) -> Result<LedgerPostReport> {
    let mut tx = pool.begin().await?;
    if let Some(txn) = replay_same_journal(&mut tx, &req.business_key, digest).await? {
        tx.rollback().await?;
        return Ok(replayed(txn));
    }
    // 幂等重放已返回；新补记落入已关账区间必须拒绝（与 SQLite 对齐）。
    ensure_period_open(&mut tx, &req.currency, now_ms).await?;
    let net = prepare_debits(&mut tx, req).await?;
    // 拿到账户行锁后复查幂等键：并发同键赢家可能已提交，先分流再查余额。
    if let Some(txn) = replay_same_journal(&mut tx, &req.business_key, digest).await? {
        tx.rollback().await?;
        return Ok(replayed(txn));
    }
    check_debit_availability(&mut tx, &net).await?;
    let affected = insert_journal(&mut tx, req, digest, now_ms).await?;
    if affected == 0 {
        let txn = replay_same_journal(&mut tx, &req.business_key, digest)
            .await?
            .ok_or(LedgerError::IdempotencyConflict)?;
        tx.rollback().await?;
        return Ok(replayed(txn));
    }
    insert_entries(&mut tx, req, now_ms).await?;
    let txn = load_transaction_by_key(&mut tx, &req.business_key)
        .await?
        .ok_or(LedgerError::BadInput("journal just inserted"))?;
    tx.commit().await?;
    Ok(applied(txn))
}
