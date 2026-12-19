//! 锁额（hold）：冻结、解冻、转正式分录（capture）及其幂等与状态机校验。

use rusqlite::{params, Connection, OptionalExtension as _};

use crate::model::{Hold, HoldStatus, LedgerTransaction, PostingRequest};
use crate::{LedgerError, Result};
use wxlike_types::{Currency, Money};

use super::account::{available_minor, require_account};
use super::digest_parts;
use super::posting::{journal_by_key, journal_id, load_transaction, post_in, posting_digest};

/// 锁额。`available` 不足时拒绝。
pub fn hold_in(
    conn: &Connection,
    key: &str,
    account: &str,
    amount: Money,
    now: i64,
) -> Result<Hold> {
    if key.is_empty() || key.len() > 200 {
        return Err(LedgerError::BadInput("hold key"));
    }
    if !amount.is_positive() {
        return Err(LedgerError::NonPositiveAmount);
    }
    let digest = digest_parts(&[
        "hold".to_string(),
        account.to_string(),
        amount.currency().as_str().to_string(),
        amount.minor().to_string(),
    ]);
    if let Some(existing) = load_hold(conn, key)? {
        if existing.1 != digest {
            return Err(LedgerError::IdempotencyConflict);
        }
        return Ok(existing.0);
    }
    let meta = require_account(conn, account)?;
    if meta.currency != amount.currency() {
        return Err(LedgerError::CurrencyMismatch {
            left: meta.currency,
            right: amount.currency(),
        });
    }
    let available = available_minor(conn, account)?;
    if available < amount.minor() {
        return Err(LedgerError::InsufficientFunds(
            account.to_string(),
            available,
        ));
    }
    conn.execute(
        "INSERT INTO ledger_holds
            (business_key, account, amount_minor, currency, status, request_digest,
             created_at, updated_at)
         VALUES(?1, ?2, ?3, ?4, 'held', ?5, ?6, ?6)",
        params![
            key,
            account,
            amount.minor(),
            amount.currency().as_str(),
            digest,
            now
        ],
    )?;
    load_hold(conn, key)?
        .map(|row| row.0)
        .ok_or(LedgerError::UnknownHold(key.to_string()))
}

fn load_hold(conn: &Connection, key: &str) -> Result<Option<(Hold, String)>> {
    let row = conn
        .query_row(
            "SELECT account, amount_minor, currency, status, journal_id, created_at,
                    updated_at, request_digest
             FROM ledger_holds WHERE business_key = ?1",
            params![key],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?;
    let Some((account, minor, currency, status, journal_id, created_at, updated_at, digest)) = row
    else {
        return Ok(None);
    };
    Ok(Some((
        Hold {
            business_key: key.to_string(),
            account,
            amount: Money::from_minor(minor, Currency::parse(&currency)?),
            status: HoldStatus::parse(&status).ok_or(LedgerError::BadInput("hold status"))?,
            journal_id,
            created_at,
            updated_at,
        },
        digest,
    )))
}

/// 解冻；重复解冻幂等。
pub fn release_hold_in(conn: &Connection, key: &str, now: i64) -> Result<()> {
    let Some((hold, _)) = load_hold(conn, key)? else {
        return Err(LedgerError::UnknownHold(key.to_string()));
    };
    match hold.status {
        HoldStatus::Released => Ok(()),
        HoldStatus::Captured => Err(LedgerError::HoldAlreadyCaptured(key.to_string())),
        HoldStatus::Held => {
            conn.execute(
                "UPDATE ledger_holds SET status = 'released', updated_at = ?1
                 WHERE business_key = ?2 AND status = 'held'",
                params![now, key],
            )?;
            Ok(())
        }
    }
}

/// 把锁额转成正式分录。记账请求里必须有一条借记该账户、金额等于锁额。
pub fn capture_hold_in(
    conn: &Connection,
    hold_key: &str,
    req: &PostingRequest,
    now: i64,
) -> Result<LedgerTransaction> {
    let digest = posting_digest(req)?;
    if let Some(row) = journal_by_key(conn, &req.business_key)? {
        if row.digest != digest {
            return Err(LedgerError::IdempotencyConflict);
        }
        return load_transaction(conn, &row.journal);
    }
    let Some((hold, _)) = load_hold(conn, hold_key)? else {
        return Err(LedgerError::UnknownHold(hold_key.to_string()));
    };
    match hold.status {
        HoldStatus::Captured => Err(LedgerError::HoldAlreadyCaptured(hold_key.to_string())),
        HoldStatus::Released => Err(LedgerError::HoldReleased(hold_key.to_string())),
        HoldStatus::Held => {
            require_capture_line(req, &hold)?;
            let changed = conn.execute(
                "UPDATE ledger_holds
                 SET status = 'captured', journal_id = ?1, updated_at = ?2
                 WHERE business_key = ?3 AND status = 'held'",
                params![journal_id(&req.business_key), now, hold_key],
            )?;
            if changed != 1 {
                return Err(LedgerError::HoldAlreadyCaptured(hold_key.to_string()));
            }
            post_in(conn, req, now)
        }
    }
}

fn require_capture_line(req: &PostingRequest, hold: &Hold) -> Result<()> {
    if req.currency != hold.amount.currency() {
        return Err(LedgerError::CurrencyMismatch {
            left: hold.amount.currency(),
            right: req.currency,
        });
    }
    // 按账户汇总**全部**匹配行，而不是只取首行：否则 `[debit -100, credit +100]`
    // 同账户净额 0 会因首行 -100 命中而被误判为"足额借记"。捕获锁额只能借记
    // （本账本借记记负数），同账户出现贷方/零金额行直接拒绝；净额必须恰为
    // `-hold.amount`（checked_neg 防 i64::MIN 取负溢出）。
    let mut net = 0i64;
    let mut matched = 0usize;
    for line in req.lines.iter().filter(|line| line.account == hold.account) {
        if line.amount >= 0 {
            return Err(LedgerError::BadInput("capture must debit the held amount"));
        }
        net = net.checked_add(line.amount).ok_or(LedgerError::Overflow)?;
        matched += 1;
    }
    if matched == 0 {
        return Err(LedgerError::BadInput("capture must debit the held amount"));
    }
    let expected = hold
        .amount
        .minor()
        .checked_neg()
        .ok_or(LedgerError::Overflow)?;
    if net != expected {
        return Err(LedgerError::BadInput("capture must debit the held amount"));
    }
    Ok(())
}
