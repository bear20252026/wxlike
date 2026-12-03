//! 日结：区间汇总、余额快照与校验和、不可变快照落库、日结报告读取与复核。

use rusqlite::{named_params, params, Connection, OptionalExtension as _};

use crate::model::{ClosingBalance, ClosingReport};
use crate::{LedgerError, Result};
use wxlike_types::Currency;

use super::digest_parts;

/// 日结：写入不可变快照；同一天重复日结参数必须完全一致。
pub fn close_range_in(
    conn: &Connection,
    day: &str,
    start_ms: i64,
    end_ms: i64,
    now: i64,
) -> Result<Vec<ClosingReport>> {
    validate_day(day, start_ms, end_ms)?;
    let currencies = currencies_in_range(conn, start_ms, end_ms)?;
    let mut reports = Vec::new();
    for currency in currencies {
        let report = build_closing(conn, day, currency, start_ms, end_ms, now)?;
        save_closing(conn, &report)?;
        reports.push(report);
    }
    Ok(reports)
}

fn validate_day(day: &str, start_ms: i64, end_ms: i64) -> Result<()> {
    if day.is_empty() || day.len() > 10 || start_ms >= end_ms {
        return Err(LedgerError::BadInput("closing day/range"));
    }
    Ok(())
}

fn currencies_in_range(conn: &Connection, start: i64, end: i64) -> Result<Vec<Currency>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT currency FROM ledger_entries
         WHERE created_at >= ?1 AND created_at < ?2 ORDER BY currency",
    )?;
    let rows = stmt.query_map(params![start, end], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(Currency::parse(&row?)?);
    }
    Ok(out)
}

fn build_closing(
    conn: &Connection,
    day: &str,
    currency: Currency,
    start: i64,
    end: i64,
    now: i64,
) -> Result<ClosingReport> {
    let (debits, credits, count, net) = period_totals(conn, currency, start, end)?;
    if net != 0 {
        return Err(LedgerError::ConservationViolated(day.to_string()));
    }
    let balances = balances_as_of(conn, currency, end)?;
    let balance_total = balances.iter().try_fold(0i64, |acc, row| {
        acc.checked_add(row.balance_minor)
            .ok_or(LedgerError::Overflow)
    })?;
    if balance_total != 0 {
        return Err(LedgerError::ConservationViolated(day.to_string()));
    }
    let checksum = balances_checksum(&balances);
    Ok(ClosingReport {
        day: day.to_string(),
        currency,
        start_ms: start,
        end_ms: end,
        debits,
        credits,
        entry_count: count,
        locked: locked_as_of(conn, currency, end)?,
        balance_total,
        checksum,
        closed_at: now,
    })
}

fn period_totals(
    conn: &Connection,
    currency: Currency,
    start: i64,
    end: i64,
) -> Result<(i64, i64, i64, i64)> {
    conn.query_row(
        "SELECT COALESCE(SUM(CASE WHEN amount_minor < 0 THEN -amount_minor ELSE 0 END), 0),
                COALESCE(SUM(CASE WHEN amount_minor > 0 THEN amount_minor ELSE 0 END), 0),
                COUNT(*), COALESCE(SUM(amount_minor), 0)
         FROM ledger_entries
         WHERE currency = ?1 AND created_at >= ?2 AND created_at < ?3",
        params![currency.as_str(), start, end],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .map_err(Into::into)
}

fn balances_as_of(conn: &Connection, currency: Currency, end: i64) -> Result<Vec<ClosingBalance>> {
    let mut stmt = conn.prepare(
        "SELECT a.name,
                COALESCE((SELECT SUM(e.amount_minor) FROM ledger_entries e
                          WHERE e.account = a.name AND e.created_at < ?2), 0)
         FROM ledger_accounts a WHERE a.currency = ?1 ORDER BY a.name",
    )?;
    let rows = stmt.query_map(params![currency.as_str(), end], |r| {
        Ok(ClosingBalance {
            account: r.get(0)?,
            balance_minor: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

fn locked_as_of(conn: &Connection, currency: Currency, end: i64) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM ledger_holds
         WHERE currency = ?1 AND created_at < ?2
           AND (status = 'held' OR updated_at >= ?2)",
        params![currency.as_str(), end],
        |r| r.get(0),
    )?)
}

fn balances_checksum(balances: &[ClosingBalance]) -> String {
    let parts: Vec<String> = balances
        .iter()
        .map(|row| format!("{}|{}", row.account, row.balance_minor))
        .collect();
    digest_parts(&parts)
}

fn save_closing(conn: &Connection, report: &ClosingReport) -> Result<()> {
    if let Some(existing) = closing_report(conn, &report.day, report.currency)? {
        if existing == *report {
            return Ok(());
        }
        return Err(LedgerError::ClosingConflict(
            report.day.to_string(),
            report.currency.to_string(),
        ));
    }
    conn.execute(
        "INSERT INTO ledger_closings
            (day, currency, start_ms, end_ms, debit_minor, credit_minor,
             entry_count, locked_minor, balance_total, checksum, closed_at)
         VALUES(:day, :currency, :start_ms, :end_ms, :debit, :credit,
                :entry_count, :locked, :balance_total, :checksum, :closed_at)",
        named_params! {
            ":day": report.day,
            ":currency": report.currency.as_str(),
            ":start_ms": report.start_ms,
            ":end_ms": report.end_ms,
            ":debit": report.debits,
            ":credit": report.credits,
            ":entry_count": report.entry_count,
            ":locked": report.locked,
            ":balance_total": report.balance_total,
            ":checksum": report.checksum,
            ":closed_at": report.closed_at,
        },
    )?;
    let balances = balances_as_of(conn, report.currency, report.end_ms)?;
    for row in balances {
        conn.execute(
            "INSERT INTO ledger_closing_balances(day, currency, account, balance_minor)
             VALUES(?1, ?2, ?3, ?4)",
            params![
                report.day,
                report.currency.as_str(),
                row.account,
                row.balance_minor
            ],
        )?;
    }
    Ok(())
}

fn closing_report(
    conn: &Connection,
    day: &str,
    currency: Currency,
) -> Result<Option<ClosingReport>> {
    conn.query_row(
        "SELECT start_ms, end_ms, debit_minor, credit_minor, entry_count,
                locked_minor, balance_total, checksum, closed_at
         FROM ledger_closings WHERE day = ?1 AND currency = ?2",
        params![day, currency.as_str()],
        |r| {
            Ok(ClosingReport {
                day: day.to_string(),
                currency,
                start_ms: r.get(0)?,
                end_ms: r.get(1)?,
                debits: r.get(2)?,
                credits: r.get(3)?,
                entry_count: r.get(4)?,
                locked: r.get(5)?,
                balance_total: r.get(6)?,
                checksum: r.get(7)?,
                closed_at: r.get(8)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// 某天的日结报告。
pub fn closings_in(conn: &Connection, day: &str) -> Result<Vec<ClosingReport>> {
    let mut stmt =
        conn.prepare("SELECT currency FROM ledger_closings WHERE day = ?1 ORDER BY currency")?;
    let rows = stmt.query_map(params![day], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let currency = Currency::parse(&row?)?;
        if let Some(report) = closing_report(conn, day, currency)? {
            out.push(report);
        }
    }
    Ok(out)
}

/// 重新核对某天的快照与分录。任何漂移都视为账本损坏。
pub fn verify_closing_in(conn: &Connection, day: &str) -> Result<()> {
    for report in closings_in(conn, day)? {
        let balances = balances_as_of(conn, report.currency, report.end_ms)?;
        let checksum = balances_checksum(&balances);
        if checksum != report.checksum {
            return Err(LedgerError::ClosingMismatch(format!(
                "{} {}",
                report.day, report.currency
            )));
        }
        let (_, _, _, net) = period_totals(conn, report.currency, report.start_ms, report.end_ms)?;
        if net != 0 {
            return Err(LedgerError::ConservationViolated(report.day));
        }
    }
    Ok(())
}

/// 某天的账户余额快照。
pub fn closing_balances_in(
    conn: &Connection,
    day: &str,
    currency: Currency,
) -> Result<Vec<ClosingBalance>> {
    let mut stmt = conn.prepare(
        "SELECT account, balance_minor FROM ledger_closing_balances
         WHERE day = ?1 AND currency = ?2 ORDER BY account",
    )?;
    let rows = stmt.query_map(params![day, currency.as_str()], |r| {
        Ok(ClosingBalance {
            account: r.get(0)?,
            balance_minor: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}
