//! 账户与余额：开户、账户元数据读取、已入账/冻结/可用余额查询。
//!
//! 余额口径与溢出纪律只在本模块实现；[`require_account`] 供同树的记账、锁额、
//! 流水子模块复用，不扩大公开面。

use rusqlite::{params, Connection, OptionalExtension as _};

use crate::model::{Account, AccountSpec, AccountType, FundClass};
use crate::{LedgerError, Result};
use wxlike_types::Currency;

/// 开户；同参数幂等，异参数拒绝。
pub fn create_account_in(conn: &Connection, spec: &AccountSpec, now: i64) -> Result<()> {
    validate_account(spec)?;
    if let Some(existing) = load_account(conn, &spec.name)? {
        let same = existing.kind == spec.kind
            && existing.currency == spec.currency
            && existing.fund_class == spec.fund_class
            && existing.owner_id == spec.owner_id;
        if same {
            return Ok(());
        }
        return Err(LedgerError::DuplicateAccount(spec.name.clone()));
    }
    conn.execute(
        "INSERT INTO ledger_accounts(name, kind, currency, fund_class, owner_id, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            spec.name,
            spec.kind.as_str(),
            spec.currency.as_str(),
            spec.fund_class.as_str(),
            spec.owner_id,
            now
        ],
    )?;
    Ok(())
}

fn validate_account(spec: &AccountSpec) -> Result<()> {
    if spec.name.is_empty() || spec.name.len() > 200 {
        return Err(LedgerError::BadInput("account name"));
    }
    if spec.owner_id.len() > 200 {
        return Err(LedgerError::BadInput("account owner"));
    }
    Ok(())
}

/// 读取账户元数据。
pub fn load_account(conn: &Connection, name: &str) -> Result<Option<Account>> {
    let row = conn
        .query_row(
            "SELECT kind, currency, fund_class, owner_id, created_at
             FROM ledger_accounts WHERE name = ?1",
            params![name],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((kind, currency, fund_class, owner_id, created_at)) = row else {
        return Ok(None);
    };
    Ok(Some(Account {
        name: name.to_string(),
        kind: AccountType::parse(&kind).ok_or(LedgerError::BadAccountType)?,
        currency: Currency::parse(&currency)?,
        fund_class: FundClass::parse(&fund_class).ok_or(LedgerError::BadInput("fund class"))?,
        owner_id,
        created_at,
    }))
}

pub(super) fn require_account(conn: &Connection, name: &str) -> Result<Account> {
    load_account(conn, name)?.ok_or_else(|| LedgerError::UnknownAccount(name.to_string()))
}

/// 已入账余额（不含锁额）。
pub fn balance_minor(conn: &Connection, account: &str) -> Result<i64> {
    require_account(conn, account)?;
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM ledger_entries WHERE account = ?1",
        params![account],
        |r| r.get(0),
    )?)
}

/// 冻结中的金额。
pub fn locked_minor(conn: &Connection, account: &str) -> Result<i64> {
    require_account(conn, account)?;
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM ledger_holds
         WHERE account = ?1 AND status = 'held'",
        params![account],
        |r| r.get(0),
    )?)
}

/// 可用余额 = 已入账余额 - 冻结金额。
///
/// 减法也用 `checked_*`：借 Formance 的溢出即拒绝纪律
/// （`processor_posting.go:150-160`：会回绕的加法等于凭空造钱或烧钱）。
///
/// # Errors
/// 账户不存在、求和溢出或存储失败。
pub fn available_minor(conn: &Connection, account: &str) -> Result<i64> {
    let booked = balance_minor(conn, account)?;
    let held = locked_minor(conn, account)?;
    booked.checked_sub(held).ok_or(LedgerError::VolumeOverflow {
        account: account.to_string(),
        current: booked,
        amount: -held,
    })
}
