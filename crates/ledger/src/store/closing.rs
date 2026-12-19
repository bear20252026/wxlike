//! 日结：区间汇总、余额快照与校验和、不可变快照落库、日结报告读取与复核。

use std::collections::BTreeMap;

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
        // 幂等重放时 save_closing 返回库里首次落库的报告（保留原始 closed_at），
        // 而不是本次用新 now 重建的报告。
        let saved = save_closing(conn, &report)?;
        reports.push(saved);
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
    // 不在 SQL 里做 `SUM`/`-amount_minor`：SQLite 整数溢出会退化成 REAL，
    // `i64::MIN` 取负也会溢出。改为逐行取出后在 Rust 侧 checked 聚合，
    // 溢出即 [`LedgerError::Overflow`]，绝不回绕或静默转浮点。
    let mut stmt = conn.prepare(
        "SELECT amount_minor FROM ledger_entries
         WHERE currency = ?1 AND created_at >= ?2 AND created_at < ?3",
    )?;
    let rows = stmt.query_map(params![currency.as_str(), start, end], |r| {
        r.get::<_, i64>(0)
    })?;
    let mut debits = 0i64;
    let mut credits = 0i64;
    let mut count = 0i64;
    let mut net = 0i64;
    for row in rows {
        let amount = row?;
        count = count.checked_add(1).ok_or(LedgerError::Overflow)?;
        net = net.checked_add(amount).ok_or(LedgerError::Overflow)?;
        if amount < 0 {
            let abs = amount.checked_neg().ok_or(LedgerError::Overflow)?;
            debits = debits.checked_add(abs).ok_or(LedgerError::Overflow)?;
        } else if amount > 0 {
            credits = credits.checked_add(amount).ok_or(LedgerError::Overflow)?;
        }
    }
    Ok((debits, credits, count, net))
}

fn balances_as_of(conn: &Connection, currency: Currency, end: i64) -> Result<Vec<ClosingBalance>> {
    // 账户清单（按名排序）与分录聚合分开查：余额在 Rust 侧 checked 求和，
    // 避免关联子查询 `SUM` 溢出，也保证零分录账户仍以 0 出现在快照里。
    let mut account_stmt =
        conn.prepare("SELECT name FROM ledger_accounts WHERE currency = ?1 ORDER BY name")?;
    let account_rows =
        account_stmt.query_map(params![currency.as_str()], |r| r.get::<_, String>(0))?;
    let mut names = Vec::new();
    for row in account_rows {
        names.push(row?);
    }

    let mut sums: BTreeMap<String, i64> = BTreeMap::new();
    let mut entry_stmt = conn.prepare(
        "SELECT account, amount_minor FROM ledger_entries
         WHERE currency = ?1 AND created_at < ?2",
    )?;
    let entry_rows = entry_stmt.query_map(params![currency.as_str(), end], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    for row in entry_rows {
        let (account, amount) = row?;
        let slot = sums.entry(account).or_insert(0i64);
        *slot = slot.checked_add(amount).ok_or(LedgerError::Overflow)?;
    }

    Ok(names
        .into_iter()
        .map(|account| {
            let balance_minor = match sums.get(&account) {
                Some(value) => *value,
                None => 0,
            };
            ClosingBalance {
                account,
                balance_minor,
            }
        })
        .collect())
}

fn locked_as_of(conn: &Connection, currency: Currency, end: i64) -> Result<i64> {
    // 与 period_totals 同理：冻结额逐行 checked 求和，防 SQL SUM 溢出。
    let mut stmt = conn.prepare(
        "SELECT amount_minor FROM ledger_holds
         WHERE currency = ?1 AND created_at < ?2
           AND (status = 'held' OR updated_at >= ?2)",
    )?;
    let rows = stmt.query_map(params![currency.as_str(), end], |r| r.get::<_, i64>(0))?;
    let mut total = 0i64;
    for row in rows {
        total = total.checked_add(row?).ok_or(LedgerError::Overflow)?;
    }
    Ok(total)
}

fn balances_checksum(balances: &[ClosingBalance]) -> String {
    let parts: Vec<String> = balances
        .iter()
        .map(|row| format!("{}|{}", row.account, row.balance_minor))
        .collect();
    digest_parts(&parts)
}

/// 比较两次日结的**业务内容**，刻意排除 `closed_at`（首次关账时间戳）。
/// 同一天、同一币种、同一区间与汇总/校验和一致即视为同一次关账的幂等重放；
/// `closed_at` 是落库时刻，重跑时必然不同，不能据此误报冲突。
fn closing_content_equal(existing: &ClosingReport, report: &ClosingReport) -> bool {
    existing.day == report.day
        && existing.currency == report.currency
        && existing.start_ms == report.start_ms
        && existing.end_ms == report.end_ms
        && existing.debits == report.debits
        && existing.credits == report.credits
        && existing.entry_count == report.entry_count
        && existing.locked == report.locked
        && existing.balance_total == report.balance_total
        && existing.checksum == report.checksum
}

/// 写入不可变快照；返回库里生效的报告（幂等重放时返回首次落库的那份，
/// 保留原始 `closed_at`）。同业务内容重放不覆写、不报错；业务字段漂移报冲突。
fn save_closing(conn: &Connection, report: &ClosingReport) -> Result<ClosingReport> {
    if let Some(existing) = closing_report(conn, &report.day, report.currency)? {
        if closing_content_equal(&existing, report) {
            return Ok(existing);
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
    Ok(report.clone())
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
