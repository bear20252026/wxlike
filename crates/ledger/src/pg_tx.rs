//! 外部事务内联 PG API（#684 Stage 3B-1d 前置）。
//!
//! 这些异步函数与 [`crate::PgLedgerRepo`] 的同步 trait 方法复用同一套 SQL、
//! 校验与幂等逻辑（`crate::repo::pg::{helpers, posting, hold}`），区别只在事务
//! 所有权：
//!
//! * [`crate::PgLedgerRepo`] 的 trait 方法自己 `pool.begin()` / `commit()` /
//!   出错 `rollback()`，适合独立调用；
//! * 本模块的函数只接收调用方持有的 `&mut sqlx::PgConnection`（通常是
//!   `&mut sqlx::Transaction`），**不** begin/commit/rollback。调用方可以在同一个
//!   事务里先写 `commerce_*` 表，再调用 ledger 的 post/hold/capture/建账户/读余额，
//!   最后由调用方统一 commit 或 rollback，保证 commerce 与 ledger 原子提交。
//!
//! 约定：
//!
//! * 幂等重放（post/hold/capture 同键同参）直接返回既有结果（`Replayed` 或
//!   既有行），**不**回滚外层事务——重放路径没有成功写入，外层事务继续提交
//!   或由调用方决定回滚都安全；
//! * 函数返回 `Err` 时是否回滚由调用方决定；SQL 语句级错误不会自动中止外层
//!   事务之外的任何状态，调用方应按自己的事务边界处理；
//! * 只读函数（balance/locked/statement/verify 等）同样在调用方事务的快照内
//!   执行，能读到本事务内尚未提交的写入。
//!
//! 本模块只暴露自由函数，不新增 `LedgerError` 变体；错误类型与
//! [`crate::PgLedgerRepo`] 完全一致。

use sqlx::PgConnection;
use wxlike_persistence::{
    LedgerHoldRow, LedgerPostReport, LedgerPostingInput, LedgerStatementPage, LedgerTransactionRow,
};

use crate::repo::pg::{helpers, hold, posting};
use crate::{LedgerError, Result};

/// 在调用方事务内开户。语义与 [`crate::PgLedgerRepo::create_account`] 一致：
/// 输入校验 + `INSERT ... ON CONFLICT DO NOTHING` + 回查同参幂等/异参
/// [`LedgerError::DuplicateAccount`]，但不 own 事务。
///
/// # Errors
///
/// 参数非法、同名账户参数不一致或存储失败。
pub async fn create_account(
    conn: &mut PgConnection,
    name: &str,
    kind: &str,
    currency: &str,
    fund_class: &str,
    owner_id: &str,
    now_ms: i64,
) -> Result<()> {
    if name.is_empty() || name.len() > 200 {
        return Err(LedgerError::BadInput("account name"));
    }
    if owner_id.len() > 200 {
        return Err(LedgerError::BadInput("account owner"));
    }
    crate::AccountType::parse(kind).ok_or(LedgerError::BadAccountType)?;
    crate::FundClass::parse(fund_class).ok_or(LedgerError::BadInput("fund class"))?;
    // 与 SQLite `create_account_in` 对齐：币种必须先解析，非法币种不得落库。
    wxlike_types::Currency::parse(currency)?;
    helpers::create_account_on(conn, name, kind, currency, fund_class, owner_id, now_ms).await
}

/// 账户是否已存在（调用方事务内读取）。
///
/// # Errors
///
/// 存储失败。
pub async fn account_exists(conn: &mut PgConnection, name: &str) -> Result<bool> {
    let row = sqlx::query("SELECT 1 FROM ledger_accounts WHERE name = $1")
        .bind(name)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row.is_some())
}

/// 账户已入账余额（最小单位，不含冻结）。
///
/// 与 [`crate::PgLedgerRepo::balance_minor`] 不同：账户不存在时返回 `Ok(None)`
/// 而不是 [`LedgerError::UnknownAccount`]，对齐 commerce 钱包 `wallet_balance`
/// 不隐式开户的口径；账户存在时返回全部分录金额之和（`COALESCE(SUM, 0)`）。
///
/// # Errors
///
/// 存储失败。
pub async fn balance_minor(conn: &mut PgConnection, account: &str) -> Result<Option<i64>> {
    if helpers::load_account_meta(conn, account).await?.is_none() {
        return Ok(None);
    }
    Ok(Some(helpers::balance_sum(conn, account).await?))
}

/// 账户冻结中金额（`status='held'` 的锁额之和）。
///
/// 账户不存在时返回 `Ok(None)`，语义同 [`balance_minor`]。
///
/// # Errors
///
/// 存储失败。
pub async fn locked_minor(conn: &mut PgConnection, account: &str) -> Result<Option<i64>> {
    if helpers::load_account_meta(conn, account).await?.is_none() {
        return Ok(None);
    }
    Ok(Some(helpers::locked_sum(conn, account).await?))
}

/// 在调用方事务内记一笔账。事务体与 [`crate::PgLedgerRepo::post_checked`]
/// 完全一致（幂等 replay → ensure_period_open → prepare_debits → 复查 replay →
/// check_debit_availability → insert_journal/entries → load transaction），
/// 但不 begin/commit/rollback。
///
/// `digest` 为调用方按 [`crate::request_digest`] 规范算出的请求摘要；同键同参
/// 重放返回 [`wxlike_persistence::LedgerApplyOutcome::Replayed`]，同键异参返回
/// [`LedgerError::IdempotencyConflict`]。
///
/// # Errors
///
/// 参数非法、余额不足、币种/资金性质混用、幂等冲突或存储失败。
pub async fn post_checked(
    conn: &mut PgConnection,
    req: &LedgerPostingInput,
    now_ms: i64,
    digest: &str,
) -> Result<LedgerPostReport> {
    // 与 PgLedgerRepo trait 方法一致：先复用同一套输入构造/校验管道，再进事务体。
    let _model_req = crate::repo::build_request(req)?;
    posting::post_checked_on(conn, req, now_ms, digest).await
}

/// 在调用方事务内冻结一笔可用余额。逻辑与
/// [`crate::PgLedgerRepo::hold`] 一致，不 own 事务；同键同参重放直接返回既有
/// 锁额，不回滚外层事务。
///
/// # Errors
///
/// 余额不足、账户不存在、参数非法、幂等冲突或存储失败。
pub async fn hold(
    conn: &mut PgConnection,
    key: &str,
    account: &str,
    amount_minor: i64,
    currency: &str,
    now_ms: i64,
    digest: &str,
) -> Result<LedgerHoldRow> {
    if key.is_empty() || key.len() > 200 {
        return Err(LedgerError::BadInput("hold key"));
    }
    if amount_minor <= 0 {
        return Err(LedgerError::NonPositiveAmount);
    }
    // 提交标记仅仓储包装器使用；外部事务由调用方决定 commit/rollback。
    hold::hold_on(conn, key, account, amount_minor, currency, now_ms, digest)
        .await
        .map(|(row, _inserted)| row)
}

/// 在调用方事务内解冻。逻辑与 [`crate::PgLedgerRepo::release_hold`] 一致，
/// 不 own 事务；重复解冻幂等返回 `Ok(())`，已捕获返回
/// [`LedgerError::HoldAlreadyCaptured`]。
///
/// # Errors
///
/// 锁额不存在、已捕获或存储失败。
pub async fn release_hold(conn: &mut PgConnection, key: &str, now_ms: i64) -> Result<()> {
    // 提交标记仅仓储包装器使用；外部事务由调用方决定 commit/rollback。
    hold::release_hold_on(conn, key, now_ms)
        .await
        .map(|_changed| ())
}

/// 在调用方事务内把锁额转正式分录。逻辑与
/// [`crate::PgLedgerRepo::capture_hold`] 一致，不 own 事务；幂等重放与并发
/// 冲突回查路径直接返回既有交易，不回滚外层事务。
///
/// `digest` 为调用方按 [`crate::request_digest`] 规范算出的捕获请求摘要。
///
/// # Errors
///
/// 锁额状态不对、借记金额不匹配、参数非法、幂等冲突或存储失败。
pub async fn capture_hold(
    conn: &mut PgConnection,
    hold_key: &str,
    req: &LedgerPostingInput,
    now_ms: i64,
    digest: &str,
) -> Result<LedgerTransactionRow> {
    let _model_req = crate::repo::build_request(req)?;
    // 提交标记仅仓储包装器使用；外部事务由调用方决定 commit/rollback。
    hold::capture_hold_on(conn, hold_key, req, now_ms, digest)
        .await
        .map(|(txn, _applied)| txn)
}

/// 账户流水页（调用方事务内读取）。逻辑与 [`crate::PgLedgerRepo::statement`]
/// 一致：账户不存在报 [`LedgerError::UnknownAccount`]，`cursor`/`limit` 按同一
/// 规则归一化（`limit` 夹到 `1..=[crate::MAX_PAGE]`，`cursor` 取非负）。
///
/// # Errors
///
/// 账户不存在或存储失败。
pub async fn statement(
    conn: &mut PgConnection,
    account: &str,
    cursor: Option<i64>,
    limit: u32,
) -> Result<LedgerStatementPage> {
    let limit = limit.clamp(1, crate::MAX_PAGE);
    let cursor = cursor.unwrap_or(0).max(0);
    helpers::statement_on(conn, account, cursor, limit).await
}

/// 校验每笔 journal 借贷相抵（调用方事务内读取）。
///
/// # Errors
///
/// 发现不平衡交易或存储失败。
pub async fn verify_journals(conn: &mut PgConnection) -> Result<()> {
    helpers::verify_journals_on(conn).await
}

/// 全账本按币种守恒（调用方事务内读取）：每个币种分录和为 0 返回 `true`。
///
/// # Errors
///
/// 存储失败。
pub async fn total_sum_is_zero(conn: &mut PgConnection) -> Result<bool> {
    helpers::total_sum_is_zero_on(conn).await
}
