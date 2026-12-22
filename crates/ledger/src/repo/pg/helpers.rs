//! `PgLedgerRepo` 的自由异步 helper：行映射、记账/锁额/日结的 SQL 与校验。
//!
//! 这些函数不持有 `self`，统一以 `&mut PgConnection` / `&PgPool` 为参数，
//! 由 `pg/mod.rs` 的 trait 实现通过 `block_on` 驱动；拆成自由函数是为了让
//! 每个方法体保持短小、可独立评审，且不新增顶层 `impl` 块。

use sqlx::Row;
use wxlike_persistence::{
    LedgerClosingBalance, LedgerClosingReport, LedgerEntryRow, LedgerHoldRow, LedgerPostingInput,
    LedgerStatementPage, LedgerTransactionRow,
};

use crate::model::{AccountType, Asset, Metadata};
use crate::{LedgerError, Result};

pub(super) fn journal_id(business_key: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(business_key.as_bytes());
    hex::encode(&digest[..16])
}

/// 从 `ledger_journals` 行读出的头（含冻结摘要）。
pub(super) struct JournalRow {
    pub(super) id: String,
    pub(super) business_key: String,
    pub(super) kind: String,
    pub(super) currency: String,
    pub(super) created_at: i64,
    pub(super) digest: String,
    pub(super) asset: String,
    pub(super) metadata: String,
}

pub(super) async fn fetch_journal_by_key(
    conn: &mut sqlx::PgConnection,
    key: &str,
) -> Result<Option<JournalRow>> {
    let row = sqlx::query(
        "SELECT id, business_key, kind, currency, created_at, request_digest, asset, metadata
         FROM ledger_journals WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|r| JournalRow {
        id: r.get(0),
        business_key: r.get(1),
        kind: r.get(2),
        currency: r.get(3),
        created_at: r.get(4),
        digest: r.get(5),
        asset: r.get(6),
        metadata: r.get(7),
    }))
}

pub(super) async fn load_transaction(
    conn: &mut sqlx::PgConnection,
    j: &JournalRow,
) -> Result<LedgerTransactionRow> {
    let entries = sqlx::query(
        "SELECT id, seq, account, amount_minor, currency, memo, created_at
         FROM ledger_entries WHERE journal_id = $1 ORDER BY seq ASC",
    )
    .bind(&j.id)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(entries.len());
    for r in &entries {
        out.push(LedgerEntryRow {
            id: r.get(0),
            journal_id: j.id.clone(),
            seq: r.get::<i32, _>(1) as i64,
            account: r.get(2),
            amount_minor: r.get(3),
            currency: r.get(4),
            memo: r.get(5),
            created_at: r.get(6),
        });
    }
    let asset = if j.asset.is_empty() {
        None
    } else {
        Some(
            Asset::parse(&j.asset)
                .map_err(|e| sqlx::Error::Decode(Box::new(e)))?
                .canonical(),
        )
    };
    let metadata = Metadata::decode(&j.metadata)
        .map_err(|e| sqlx::Error::Decode(Box::new(e)))?
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(LedgerTransactionRow {
        id: j.id.clone(),
        business_key: j.business_key.clone(),
        kind: j.kind.clone(),
        currency: j.currency.clone(),
        asset,
        metadata,
        created_at: j.created_at,
        entries: out,
    })
}

pub(super) async fn load_transaction_by_key(
    conn: &mut sqlx::PgConnection,
    key: &str,
) -> Result<Option<LedgerTransactionRow>> {
    let Some(j) = fetch_journal_by_key(conn, key).await? else {
        return Ok(None);
    };
    Ok(Some(load_transaction(conn, &j).await?))
}

/// 账户行（不含余额）。
pub(crate) struct AccountMeta {
    pub(super) kind: String,
    pub(super) currency: String,
    pub(super) fund_class: String,
}

pub(crate) async fn load_account_meta(
    conn: &mut sqlx::PgConnection,
    name: &str,
) -> Result<Option<AccountMeta>> {
    let row = sqlx::query("SELECT kind, currency, fund_class FROM ledger_accounts WHERE name = $1")
        .bind(name)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row.map(|r| AccountMeta {
        kind: r.get(0),
        currency: r.get(1),
        fund_class: r.get(2),
    }))
}

/// 开户事务体（不 own 事务）：`ON CONFLICT (name) DO NOTHING` 后回查同参
/// 幂等、异参 [`LedgerError::DuplicateAccount`]。调用方负责 begin/commit/rollback。
pub(crate) async fn create_account_on(
    conn: &mut sqlx::PgConnection,
    name: &str,
    kind: &str,
    currency: &str,
    fund_class: &str,
    owner_id: &str,
    now_ms: i64,
) -> Result<()> {
    // 先插后查：`ON CONFLICT (name) DO NOTHING` 让并发同名开户败者 0 行受影响，
    // 再回查胜者参数比对——同参幂等、异参 DuplicateAccount，消除"先 SELECT 无行、
    // 并发双插"的唯一约束竞态。
    sqlx::query(
        "INSERT INTO ledger_accounts(name, kind, currency, fund_class, owner_id, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (name) DO NOTHING",
    )
    .bind(name)
    .bind(kind)
    .bind(currency)
    .bind(fund_class)
    .bind(owner_id)
    .bind(now_ms)
    .execute(&mut *conn)
    .await?;
    let existing = sqlx::query(
        "SELECT kind, currency, fund_class, owner_id FROM ledger_accounts WHERE name = $1",
    )
    .bind(name)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| LedgerError::PgStorage(sqlx::Error::RowNotFound))?;
    let same = existing.get::<String, _>(0) == kind
        && existing.get::<String, _>(1) == currency
        && existing.get::<String, _>(2) == fund_class
        && existing.get::<String, _>(3) == owner_id;
    if same {
        return Ok(());
    }
    Err(LedgerError::DuplicateAccount(name.to_string()))
}

pub(crate) async fn balance_sum(conn: &mut sqlx::PgConnection, account: &str) -> Result<i64> {
    let v: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::bigint FROM ledger_entries WHERE account = $1",
    )
    .bind(account)
    .fetch_one(&mut *conn)
    .await?;
    Ok(v)
}

pub(crate) async fn locked_sum(conn: &mut sqlx::PgConnection, account: &str) -> Result<i64> {
    let v: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::bigint FROM ledger_holds
         WHERE account = $1 AND status = 'held'",
    )
    .bind(account)
    .fetch_one(&mut *conn)
    .await?;
    Ok(v)
}

/// 账户流水读取事务体（不 own 事务）：账户不存在报 [`LedgerError::UnknownAccount`]。
/// `cursor`/`limit` 已由调用方归一化（cursor ≥ 0、1 ≤ limit ≤ [`crate::MAX_PAGE`]）。
pub(crate) async fn statement_on(
    conn: &mut sqlx::PgConnection,
    account: &str,
    cursor: i64,
    limit: u32,
) -> Result<LedgerStatementPage> {
    let meta = load_account_meta(conn, account)
        .await?
        .ok_or_else(|| LedgerError::UnknownAccount(account.to_string()))?;
    let rows = sqlx::query(
        "SELECT id, journal_id, seq, account, amount_minor, currency, memo, created_at
         FROM ledger_entries WHERE account = $1 AND id > $2
         ORDER BY id ASC LIMIT $3",
    )
    .bind(account)
    .bind(cursor)
    .bind((limit as i64) + 1)
    .fetch_all(&mut *conn)
    .await?;
    let mut items = Vec::with_capacity(rows.len());
    for r in &rows {
        items.push(LedgerEntryRow {
            id: r.get(0),
            journal_id: r.get(1),
            seq: r.get::<i32, _>(2) as i64,
            account: r.get(3),
            amount_minor: r.get(4),
            currency: r.get(5),
            memo: r.get(6),
            created_at: r.get(7),
        });
    }
    let has_more = items.len() > limit as usize;
    if has_more {
        items.truncate(limit as usize);
    }
    let next_cursor = items.last().map(|e| e.id);
    Ok(LedgerStatementPage {
        items,
        next_cursor,
        has_more,
        currency: meta.currency,
    })
}

/// 全账本按币种守恒校验事务体（不 own 事务）。
pub(crate) async fn total_sum_is_zero_on(conn: &mut sqlx::PgConnection) -> Result<bool> {
    let bad: Option<String> = sqlx::query_scalar(
        "SELECT currency FROM ledger_entries
         GROUP BY currency HAVING SUM(amount_minor)::bigint <> 0 LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await?;
    Ok(bad.is_none())
}

/// 每笔 journal 借贷相抵校验事务体（不 own 事务）。
pub(crate) async fn verify_journals_on(conn: &mut sqlx::PgConnection) -> Result<()> {
    let bad: Option<String> = sqlx::query_scalar(
        "SELECT journal_id FROM ledger_entries
         GROUP BY journal_id HAVING SUM(amount_minor)::bigint <> 0 LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await?;
    match bad {
        Some(id) => Err(LedgerError::ConservationViolated(id)),
        None => Ok(()),
    }
}

/// 记账前校验：币种/资金性质一致、借贷平衡、资产类账户透支检查。
/// 对负净额的资产类账户先 `FOR UPDATE` 行锁，再在同一事务内算可用余额。
/// 记账前结构校验 + 对负净额资产账户加 `FOR UPDATE` 行锁。
/// 返回按账户聚合的净额，供调用方在「加锁之后、余额检查之前」复查幂等键，
/// 从而对齐 SQLite `post_checked_in` 先查幂等键、再做余额校验的顺序。
pub(super) async fn prepare_debits(
    conn: &mut sqlx::PgConnection,
    req: &LedgerPostingInput,
) -> Result<std::collections::BTreeMap<String, (AccountMeta, i64)>> {
    use std::collections::BTreeMap;
    if let Some(asset_raw) = &req.asset {
        let asset = Asset::parse(asset_raw)?;
        if asset.currency().as_str() != req.currency {
            return Err(LedgerError::AssetMismatch {
                declared: asset.canonical(),
                journal: req.currency.clone(),
            });
        }
    }
    let mut net: BTreeMap<String, (AccountMeta, i64)> = BTreeMap::new();
    let mut fund_class: Option<String> = None;
    for line in &req.lines {
        let meta = load_account_meta(conn, &line.account)
            .await?
            .ok_or_else(|| LedgerError::UnknownAccount(line.account.clone()))?;
        if meta.currency != req.currency {
            return Err(LedgerError::CurrencyMismatch {
                left: wxlike_types::Currency::parse(&meta.currency)?,
                right: wxlike_types::Currency::parse(&req.currency)?,
            });
        }
        if let Some(seen) = &fund_class {
            if seen != &meta.fund_class {
                return Err(LedgerError::MixedFundClass);
            }
        }
        fund_class = Some(meta.fund_class.clone());
        let slot = net.entry(line.account.clone()).or_insert_with(|| (meta, 0));
        slot.1 = slot
            .1
            .checked_add(line.amount_minor)
            .ok_or(LedgerError::Overflow)?;
    }
    let total = net
        .values()
        .try_fold(0i64, |acc, (_, amount)| acc.checked_add(*amount))
        .ok_or(LedgerError::Overflow)?;
    if total != 0 {
        return Err(LedgerError::Unbalanced);
    }
    for (name, (meta, _amount)) in &net {
        let kind = AccountType::parse(&meta.kind).ok_or(LedgerError::BadAccountType)?;
        if !kind.is_asset() {
            continue;
        }
        // 行锁：串行化同一资产账户的并发借记（与 SQLite IMMEDIATE 写锁等价）。
        sqlx::query("SELECT 1 FROM ledger_accounts WHERE name = $1 FOR UPDATE")
            .bind(name)
            .execute(&mut *conn)
            .await?;
    }
    Ok(net)
}

/// 加锁后逐户核对可用余额（booked - locked），透支即拒。
pub(super) async fn check_debit_availability(
    conn: &mut sqlx::PgConnection,
    net: &std::collections::BTreeMap<String, (AccountMeta, i64)>,
) -> Result<()> {
    for (name, (meta, amount)) in net {
        if *amount >= 0 {
            continue;
        }
        let kind = AccountType::parse(&meta.kind).ok_or(LedgerError::BadAccountType)?;
        if !kind.is_asset() {
            continue;
        }
        let booked = balance_sum(conn, name).await?;
        let held = locked_sum(conn, name).await?;
        let available = booked
            .checked_sub(held)
            .ok_or(LedgerError::VolumeOverflow {
                account: name.clone(),
                current: booked,
                amount: -held,
            })?;
        crate::ensure_debit_available(name, available, *amount)?;
    }
    Ok(())
}

pub(super) async fn insert_journal(
    conn: &mut sqlx::PgConnection,
    req: &LedgerPostingInput,
    digest: &str,
    now: i64,
) -> Result<u64> {
    let id = journal_id(&req.business_key);
    let asset = req.asset.clone().unwrap_or_default();
    let metadata = if req.metadata.is_empty() {
        String::new()
    } else {
        Metadata::from_pairs(req.metadata.clone())
            .map_err(|e| sqlx::Error::Decode(Box::new(e)))?
            .encode()
    };
    let result = sqlx::query(
        "INSERT INTO ledger_journals
            (id, business_key, kind, currency, asset, metadata, entry_count, request_digest, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (business_key) DO NOTHING",
    )
    .bind(id)
    .bind(&req.business_key)
    .bind(&req.kind)
    .bind(&req.currency)
    .bind(asset)
    .bind(metadata)
    .bind(req.lines.len() as i64)
    .bind(digest)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected())
}

pub(super) async fn insert_entries(
    conn: &mut sqlx::PgConnection,
    req: &LedgerPostingInput,
    now: i64,
) -> Result<()> {
    let journal = journal_id(&req.business_key);
    for (index, line) in req.lines.iter().enumerate() {
        sqlx::query(
            "INSERT INTO ledger_entries
                (journal_id, seq, account, amount_minor, currency, memo, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(&journal)
        .bind((index + 1) as i32)
        .bind(&line.account)
        .bind(line.amount_minor)
        .bind(&req.currency)
        .bind(&req.memo)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}
pub(super) fn hold_row_from(row: &sqlx::postgres::PgRow, key: &str) -> Result<LedgerHoldRow> {
    let currency: String = row.get(2);
    let status: String = row.get(3);
    Ok(LedgerHoldRow {
        business_key: key.to_string(),
        account: row.get(0),
        amount_minor: row.get(1),
        currency: currency.clone(),
        status: status.clone(),
        journal_id: row.get(4),
        created_at: row.get(5),
        updated_at: row.get(6),
    })
}

// -- 日结辅助（与 SQLite closing.rs 逐条对齐） --------------------------------

pub(super) async fn period_totals(
    conn: &mut sqlx::PgConnection,
    currency: &str,
    start: i64,
    end: i64,
) -> Result<(i64, i64, i64, i64)> {
    let row = sqlx::query(
        "SELECT COALESCE(SUM(CASE WHEN amount_minor < 0 THEN -amount_minor ELSE 0 END), 0)::bigint,
                COALESCE(SUM(CASE WHEN amount_minor > 0 THEN amount_minor ELSE 0 END), 0)::bigint,
                COUNT(*), COALESCE(SUM(amount_minor), 0)::bigint
         FROM ledger_entries
         WHERE currency = $1 AND created_at >= $2 AND created_at < $3",
    )
    .bind(currency)
    .bind(start)
    .bind(end)
    .fetch_one(&mut *conn)
    .await?;
    Ok((row.get(0), row.get(1), row.get::<i64, _>(2), row.get(3)))
}

pub(super) async fn balances_as_of(
    conn: &mut sqlx::PgConnection,
    currency: &str,
    end: i64,
) -> Result<Vec<LedgerClosingBalance>> {
    let rows = sqlx::query(
        "SELECT a.name,
                COALESCE((SELECT SUM(e.amount_minor) FROM ledger_entries e
                          WHERE e.account = a.name AND e.created_at < $2), 0)::bigint
         FROM ledger_accounts a WHERE a.currency = $1 ORDER BY a.name",
    )
    .bind(currency)
    .bind(end)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.iter().map(closing_balance_from_row).collect())
}

/// 把 `ledger_closing_balances` 的一行映射成端口 DTO。
pub(super) fn closing_balance_from_row(row: &sqlx::postgres::PgRow) -> LedgerClosingBalance {
    LedgerClosingBalance {
        account: row.get(0),
        balance_minor: row.get(1),
    }
}

pub(super) async fn locked_as_of(
    conn: &mut sqlx::PgConnection,
    currency: &str,
    end: i64,
) -> Result<i64> {
    let v: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::bigint FROM ledger_holds
         WHERE currency = $1 AND created_at < $2
           AND (status = 'held' OR updated_at >= $2)",
    )
    .bind(currency)
    .bind(end)
    .fetch_one(&mut *conn)
    .await?;
    Ok(v)
}

pub(super) fn balances_checksum(balances: &[LedgerClosingBalance]) -> String {
    let lines: Vec<String> = balances
        .iter()
        .map(|b| format!("{}|{}", b.account, b.balance_minor))
        .collect();
    let parts: Vec<&str> = lines.iter().map(String::as_str).collect();
    crate::request_digest_hex(&parts)
}

pub(super) async fn build_closing(
    conn: &mut sqlx::PgConnection,
    day: &str,
    currency: &str,
    start: i64,
    end: i64,
    now: i64,
) -> Result<LedgerClosingReport> {
    let (debits, credits, count, net) = period_totals(conn, currency, start, end).await?;
    if net != 0 {
        return Err(LedgerError::ConservationViolated(day.to_string()));
    }
    let balances = balances_as_of(conn, currency, end).await?;
    let balance_total = balances
        .iter()
        .try_fold(0i64, |acc, b| acc.checked_add(b.balance_minor))
        .ok_or(LedgerError::Overflow)?;
    if balance_total != 0 {
        return Err(LedgerError::ConservationViolated(day.to_string()));
    }
    let checksum = balances_checksum(&balances);
    Ok(LedgerClosingReport {
        day: day.to_string(),
        currency: currency.to_string(),
        start_ms: start,
        end_ms: end,
        debits,
        credits,
        entry_count: count,
        locked: locked_as_of(conn, currency, end).await?,
        balance_total,
        checksum,
        closed_at: now,
    })
}

pub(super) async fn closing_report(
    conn: &mut sqlx::PgConnection,
    day: &str,
    currency: &str,
) -> Result<Option<LedgerClosingReport>> {
    let row = sqlx::query(
        "SELECT start_ms, end_ms, debit_minor, credit_minor, entry_count,
                locked_minor, balance_total, checksum, closed_at
         FROM ledger_closings WHERE day = $1 AND currency = $2",
    )
    .bind(day)
    .bind(currency)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|r| LedgerClosingReport {
        day: day.to_string(),
        currency: currency.to_string(),
        start_ms: r.get(0),
        end_ms: r.get(1),
        debits: r.get(2),
        credits: r.get(3),
        entry_count: r.get::<i64, _>(4),
        locked: r.get(5),
        balance_total: r.get(6),
        checksum: r.get(7),
        closed_at: r.get(8),
    }))
}

const INSERT_CLOSING_SQL: &str = "INSERT INTO ledger_closings (day, currency, start_ms, end_ms, debit_minor, credit_minor, entry_count, locked_minor, balance_total, checksum, closed_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)";

/// 比较两次日结的业务内容，刻意排除 `closed_at`（首次关账时刻，重跑必变）。
fn closing_content_equal(existing: &LedgerClosingReport, report: &LedgerClosingReport) -> bool {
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

/// 已关账区间拒绝补记（与 SQLite `store::posting::ensure_period_open` 对齐）。
pub(super) async fn ensure_period_open(
    conn: &mut sqlx::PgConnection,
    currency: &str,
    now_ms: i64,
) -> Result<()> {
    let day: Option<String> = sqlx::query_scalar(
        "SELECT day FROM ledger_closings
         WHERE currency = $1 AND start_ms <= $2 AND end_ms > $2 LIMIT 1",
    )
    .bind(currency)
    .bind(now_ms)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(day) = day {
        return Err(LedgerError::ClosingConflict(day, currency.to_string()));
    }
    Ok(())
}

/// 写入不可变快照；返回库里生效的报告（幂等重放返回首次落库那份，保留原始
/// `closed_at`）。`ledger_closings` 有不可变触发器，故重放只回读、绝不 UPDATE。
pub(super) async fn save_closing(
    conn: &mut sqlx::PgConnection,
    report: &LedgerClosingReport,
) -> Result<LedgerClosingReport> {
    if let Some(existing) = closing_report(conn, &report.day, &report.currency).await? {
        if closing_content_equal(&existing, report) {
            return Ok(existing);
        }
        return Err(LedgerError::ClosingConflict(
            report.day.clone(),
            report.currency.clone(),
        ));
    }
    sqlx::query(INSERT_CLOSING_SQL)
        .bind(&report.day)
        .bind(&report.currency)
        .bind(report.start_ms)
        .bind(report.end_ms)
        .bind(report.debits)
        .bind(report.credits)
        .bind(report.entry_count)
        .bind(report.locked)
        .bind(report.balance_total)
        .bind(&report.checksum)
        .bind(report.closed_at)
        .execute(&mut *conn)
        .await?;
    let balances = balances_as_of(conn, &report.currency, report.end_ms).await?;
    for b in balances {
        sqlx::query(
            "INSERT INTO ledger_closing_balances(day, currency, account, balance_minor)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&report.day)
        .bind(&report.currency)
        .bind(&b.account)
        .bind(b.balance_minor)
        .execute(&mut *conn)
        .await?;
    }
    Ok(report.clone())
}
