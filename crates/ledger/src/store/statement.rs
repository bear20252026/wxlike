//! 流水页与全账本守恒校验：账户流水游标分页、按类别余额合计、journal 内部守恒。

use rusqlite::{params, Connection, OptionalExtension as _};

use crate::model::{AccountType, Entry, StatementPage};
use crate::{LedgerError, Result};

use super::account::require_account;
use super::MAX_PAGE;

/// 流水页；游标是第一页最后一条分录的 `id`。
pub fn statement_in(
    conn: &Connection,
    account: &str,
    cursor: Option<i64>,
    limit: u32,
) -> Result<StatementPage> {
    let meta = require_account(conn, account)?;
    let limit = limit.clamp(1, MAX_PAGE);
    let cursor = cursor.unwrap_or(0).max(0);
    let mut stmt = conn.prepare(
        "SELECT id, journal_id, seq, account, amount_minor, currency, memo, created_at
         FROM ledger_entries WHERE account = ?1 AND id > ?2
         ORDER BY id ASC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![account, cursor, i64::from(limit) + 1], |r| {
        Ok(Entry {
            id: r.get(0)?,
            journal_id: r.get(1)?,
            seq: r.get(2)?,
            account: r.get(3)?,
            amount: r.get(4)?,
            currency: meta.currency,
            memo: r.get(6)?,
            created_at: r.get(7)?,
        })
    })?;
    let mut items = rows.collect::<std::result::Result<Vec<_>, _>>()?;
    let has_more = items.len() > limit as usize;
    if has_more {
        items.truncate(limit as usize);
    }
    Ok(StatementPage {
        next_cursor: items.last().map(|entry| entry.id),
        has_more,
        currency: meta.currency,
        items,
    })
}

/// 全账本按币种守恒：每个币种的分录和都必须为 0。
pub fn total_sum_is_zero(conn: &Connection) -> Result<bool> {
    let bad: Option<String> = conn
        .query_row(
            "SELECT currency FROM ledger_entries
             GROUP BY currency HAVING SUM(amount_minor) <> 0 LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(bad.is_none())
}

/// 某一类账户的余额合计。存在多个币种时拒绝隐式相加。
pub fn type_total(conn: &Connection, kind: AccountType) -> Result<i64> {
    let mut stmt = conn.prepare(
        "SELECT a.currency, COALESCE(SUM(e.amount_minor), 0)
         FROM ledger_accounts a
         LEFT JOIN ledger_entries e ON e.account = a.name
         WHERE a.kind = ?1 GROUP BY a.currency ORDER BY a.currency",
    )?;
    let rows = stmt.query_map(params![kind.as_str()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut total: Option<(String, i64)> = None;
    for row in rows {
        let (currency, sum) = row?;
        if let Some((seen, _)) = &total {
            return Err(LedgerError::MixedCurrency(format!("{seen}+{currency}")));
        }
        total = Some((currency, sum));
    }
    Ok(total.map_or(0, |(_, sum)| sum))
}

/// 校验每笔 journal 内部守恒。
pub fn verify_journals(conn: &Connection) -> Result<()> {
    let bad: Option<String> = conn
        .query_row(
            "SELECT journal_id FROM ledger_entries
             GROUP BY journal_id HAVING SUM(amount_minor) <> 0 LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    match bad {
        Some(id) => Err(LedgerError::ConservationViolated(id)),
        None => Ok(()),
    }
}
