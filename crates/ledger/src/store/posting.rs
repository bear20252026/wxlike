//! 记账与幂等：分录校验、余额透支检查、journal/entry 落库、摘要与交易回读，
//! 以及转账请求便捷构造。

use std::collections::BTreeMap;

use rusqlite::{params, Connection, OptionalExtension as _};
use sha2::{Digest as _, Sha256};

use crate::model::{
    Account, ApplyOutcome, Asset, Entry, FundClass, Journal, LedgerTransaction, Metadata,
    PostReport, PostingLine, PostingRequest,
};
use crate::{LedgerError, Result};
use wxlike_types::{Currency, Money};

use super::account::{available_minor, require_account};
use super::digest_parts;

/// 日志类别字符串上限。
const MAX_KIND_LEN: usize = 64;

pub(super) struct JournalRow {
    pub(super) journal: Journal,
    pub(super) digest: String,
}

/// 只读回某个业务键在库里冻结的摘要（不加载分录）。
///
/// 对应 Formance 在 FSM apply 之前"先按幂等键取回既有哈希"的那一步
/// （`internal/infra/state/machine.go:1514-1526`）：比对哈希不需要把整笔
/// 交易的载荷都读出来。也是 Blnk `TransactionExistsByRef` →
/// `GetTransactionByRef` 的两步式判定在本仓库的形状。
///
/// # Errors
/// 存储失败。
pub fn stored_request_digest(conn: &Connection, business_key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT request_digest FROM ledger_journals WHERE business_key = ?1",
            params![business_key],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
}

/// 记账。`business_key` 是唯一业务键；重复提交同参数只入账一次。
pub fn post_in(conn: &Connection, req: &PostingRequest, now: i64) -> Result<LedgerTransaction> {
    Ok(post_checked_in(conn, req, now)?.transaction)
}

/// 记账，并回报这笔是"新入账"还是"幂等重放"。
///
/// 三条分支与 Formance FSM 的分流一致
/// （`internal/infra/state/machine.go:1514-1545`）：
/// * 键命中 + 摘要一致 → 直接返回既有结果，不再跑一遍校验管道；
/// * 键命中 + 摘要不符 → [`LedgerError::IdempotencyConflict`]（这是新的
///   一次拒绝，不是重放）；
/// * 键未命中 → 全量校验后入账。
///
/// # Errors
/// 见 [`crate::LedgerError`]。
pub fn post_checked_in(conn: &Connection, req: &PostingRequest, now: i64) -> Result<PostReport> {
    let digest = posting_digest(req)?;
    if let Some(row) = journal_by_key(conn, &req.business_key)? {
        if row.digest != digest {
            return Err(LedgerError::IdempotencyConflict);
        }
        return Ok(PostReport {
            transaction: load_transaction(conn, &row.journal)?,
            outcome: ApplyOutcome::Replayed,
        });
    }
    // 幂等重放已在上面返回；这里只拦截"新补记"：向已关账区间写分录必须拒绝，
    // 否则日结快照会被事后补记改写、与校验和漂移。
    ensure_period_open(conn, &req.currency, now)?;
    let accounts = validate_lines(conn, req)?;
    check_available(conn, &accounts)?;
    insert_journal(conn, req, &digest, now)?;
    insert_entries(conn, req, now)?;
    Ok(PostReport {
        transaction: load_transaction_by_key(conn, &req.business_key)?,
        outcome: ApplyOutcome::Applied,
    })
}

/// 本次请求的幂等摘要（含 `asset` 与规范化后的 `metadata`）。
///
/// 摘要片段顺序固定为：kind、currency、memo、(asset)、(metadata…)、
/// 逐条 (account, amount)。`asset` 未声明、`metadata` 为空时不产生任何
/// 片段，因此与升级前的摘要逐字节相同。
/// 对外暴露的幂等摘要：PG 仓储（`crate::repo::pg`）复用同一套摘要规范，
/// 保证 SQLite 与 PostgreSQL 算出的 `request_digest` 逐字节一致。
pub fn request_digest(req: &PostingRequest) -> Result<String> {
    posting_digest(req)
}

pub(super) fn posting_digest(req: &PostingRequest) -> Result<String> {
    if req.business_key.is_empty() || req.business_key.len() > 200 {
        return Err(LedgerError::BadInput("business key"));
    }
    if req.kind.is_empty() || req.kind.len() > MAX_KIND_LEN {
        return Err(LedgerError::BadInput("journal kind"));
    }
    if req.memo.len() > 500 {
        return Err(LedgerError::BadInput("memo"));
    }
    if req.lines.len() < 2 {
        return Err(LedgerError::TooFewLines);
    }
    let mut parts = vec![
        req.kind.as_str().to_string(),
        req.currency.as_str().to_string(),
        req.memo.clone(),
    ];
    if let Some(asset) = req.asset {
        parts.push(format!("a{}", asset.canonical()));
    }
    parts.extend(req.metadata.digest_parts());
    for line in &req.lines {
        if line.amount == 0 {
            return Err(LedgerError::NonPositiveAmount);
        }
        parts.push(line.account.clone());
        parts.push(line.amount.to_string());
    }
    Ok(digest_parts(&parts))
}

/// 声明式 typed asset 与币种的一致性检查。
///
/// 借 Formance `validatePostings`（`processor_transaction.go:344-366`）的
/// 位置感：资产/账户形状的校验在幂等命中之后、写库之前跑一次，写进去的
/// 就一定是校验过的。`Asset::parse` 已保证精度是规范值，这里只需核对
/// 币种——不一致就是"同一笔钱按两种单位记"，直接拒绝。
fn validate_asset(req: &PostingRequest) -> Result<()> {
    let Some(asset) = req.asset else {
        return Ok(());
    };
    if asset.currency() != req.currency {
        return Err(LedgerError::AssetMismatch {
            declared: asset.canonical(),
            journal: req.currency.to_string(),
        });
    }
    Ok(())
}

/// 已关账区间拒绝补记：`now` 落在某币种 `[start_ms, end_ms)` 关账窗口内即拒。
/// 幂等重放（同 business_key 已存在）在调用前已返回，不受此限——重放不是新补记。
fn ensure_period_open(conn: &Connection, currency: &Currency, now: i64) -> Result<()> {
    let closed_day: Option<String> = conn
        .query_row(
            "SELECT day FROM ledger_closings
             WHERE currency = ?1 AND start_ms <= ?2 AND end_ms > ?2
             LIMIT 1",
            params![currency.as_str(), now],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    if let Some(day) = closed_day {
        return Err(LedgerError::PeriodClosed {
            day,
            currency: currency.as_str().to_string(),
        });
    }
    Ok(())
}

fn validate_lines(
    conn: &Connection,
    req: &PostingRequest,
) -> Result<BTreeMap<String, (Account, i64)>> {
    validate_asset(req)?;
    let mut net: BTreeMap<String, (Account, i64)> = BTreeMap::new();
    let mut fund_class: Option<FundClass> = None;
    for line in &req.lines {
        let account = require_account(conn, &line.account)?;
        if account.currency != req.currency {
            return Err(LedgerError::CurrencyMismatch {
                left: account.currency,
                right: req.currency,
            });
        }
        if let Some(seen) = fund_class {
            if seen != account.fund_class {
                return Err(LedgerError::MixedFundClass);
            }
        }
        fund_class = Some(account.fund_class);
        let slot = net.entry(line.account.clone()).or_insert((account, 0));
        slot.1 = slot
            .1
            .checked_add(line.amount)
            .ok_or(LedgerError::Overflow)?;
    }
    let total = net.values().try_fold(0i64, |acc, (_, amount)| {
        acc.checked_add(*amount).ok_or(LedgerError::Overflow)
    })?;
    if total != 0 {
        return Err(LedgerError::Unbalanced);
    }
    Ok(net)
}

/// 资产类科目的透支检查。
///
/// 两条从 Formance 借来的规则：
/// 1. 只对"资产类"源科目检查，非资产科目（我们的 revenue/marketing，
///    Formance 的 `world`）允许为负——见 `processor_posting.go:120`；
/// 2. 累加必须用溢出即拒绝的加法，不能用会回绕的加法——见
///    `processor_posting.go:150-160` 的注释（"plain uint256.Add wraps
///    silently and would let an extreme posting … money silently created
///    or destroyed (#321)"）。本仓库金额是 `i64`，同一防线用 `checked_*`
///    实现，溢出回报 [`LedgerError::VolumeOverflow`] 并带上账户与两侧数值。
fn check_available(conn: &Connection, net: &BTreeMap<String, (Account, i64)>) -> Result<()> {
    for (name, (account, amount)) in net {
        if *amount >= 0 || !account.kind.is_asset() {
            continue;
        }
        let available = available_minor(conn, name)?;
        crate::ensure_debit_available(name, available, *amount)?;
    }
    Ok(())
}

fn insert_journal(conn: &Connection, req: &PostingRequest, digest: &str, now: i64) -> Result<()> {
    let id = journal_id(&req.business_key);
    let asset = req.asset.map(|asset| asset.canonical()).unwrap_or_default();
    conn.execute(
        "INSERT INTO ledger_journals
            (id, business_key, kind, currency, asset, metadata, entry_count,
             request_digest, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            req.business_key,
            req.kind,
            req.currency.as_str(),
            asset,
            req.metadata.encode(),
            i64::try_from(req.lines.len()).map_err(|_| LedgerError::BadInput("line count"))?,
            digest,
            now
        ],
    )?;
    Ok(())
}

pub(super) fn journal_id(business_key: &str) -> String {
    let digest = Sha256::digest(business_key.as_bytes());
    hex::encode(&digest[..16])
}

fn insert_entries(conn: &Connection, req: &PostingRequest, now: i64) -> Result<()> {
    let journal = journal_id(&req.business_key);
    for (index, line) in req.lines.iter().enumerate() {
        conn.execute(
            "INSERT INTO ledger_entries
                (journal_id, seq, account, amount_minor, currency, memo, created_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                journal,
                (index + 1) as i64,
                line.account,
                line.amount,
                req.currency.as_str(),
                req.memo,
                now
            ],
        )?;
    }
    Ok(())
}

pub(super) fn journal_by_key(conn: &Connection, key: &str) -> Result<Option<JournalRow>> {
    let row = conn
        .query_row(
            "SELECT id, business_key, kind, currency, created_at, request_digest,
                    asset, metadata
             FROM ledger_journals WHERE business_key = ?1",
            params![key],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                ))
            },
        )
        .optional()?;
    row.map(
        |(id, business_key, kind, currency, created_at, digest, asset, metadata)| {
            Ok(JournalRow {
                journal: Journal {
                    id,
                    business_key,
                    kind,
                    currency: Currency::parse(&currency)?,
                    asset: decode_asset(&asset)?,
                    metadata: Metadata::decode(&metadata)?,
                    created_at,
                },
                digest,
            })
        },
    )
    .transpose()
}

/// 库里的资产列 → `Option<Asset>`。空串是"未声明"（旧行与不带 asset 的
/// 新行都走这一支），非空但解析不了就是账本被改写。
fn decode_asset(raw: &str) -> Result<Option<Asset>> {
    if raw.is_empty() {
        return Ok(None);
    }
    Ok(Some(Asset::parse(raw)?))
}

pub(super) fn load_transaction(conn: &Connection, journal: &Journal) -> Result<LedgerTransaction> {
    let mut stmt = conn.prepare(
        "SELECT id, seq, account, amount_minor, currency, memo, created_at
         FROM ledger_entries WHERE journal_id = ?1 ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(params![journal.id], |r| {
        Ok(Entry {
            id: r.get(0)?,
            journal_id: journal.id.clone(),
            seq: r.get(1)?,
            account: r.get(2)?,
            amount: r.get(3)?,
            currency: journal.currency,
            memo: r.get(5)?,
            created_at: r.get(6)?,
        })
    })?;
    let entries = rows.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(LedgerTransaction {
        id: journal.id.clone(),
        business_key: journal.business_key.clone(),
        kind: journal.kind.clone(),
        currency: journal.currency,
        asset: journal.asset,
        metadata: journal.metadata.clone(),
        created_at: journal.created_at,
        entries,
    })
}

/// 按业务键读取已入账交易。
pub fn transaction_by_key(conn: &Connection, key: &str) -> Result<Option<LedgerTransaction>> {
    let Some(row) = journal_by_key(conn, key)? else {
        return Ok(None);
    };
    Ok(Some(load_transaction(conn, &row.journal)?))
}

fn load_transaction_by_key(conn: &Connection, key: &str) -> Result<LedgerTransaction> {
    transaction_by_key(conn, key)?.ok_or(LedgerError::BadInput("journal just inserted"))
}

/// 便捷构造一条转账请求。
#[must_use]
pub fn transfer_request(
    business_key: impl Into<String>,
    from: &str,
    to: &str,
    amount: Money,
) -> PostingRequest {
    PostingRequest::new(
        business_key,
        "transfer",
        amount.currency(),
        vec![
            PostingLine::debit(from.to_string(), amount.minor()),
            PostingLine::credit(to.to_string(), amount.minor()),
        ],
    )
}
