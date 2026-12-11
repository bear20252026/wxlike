//! **仓储层**（`wallet`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。
//!
//! 金额校验、份额分配、幂等语义和红包状态机留在
//! [`crate::domain::wallet`]；本文件只负责余额、账本、幂等记录与红包行的读写。

use crate::storage::{params, OptionalExt as _, StorageConnection};


use crate::domain::wallet::{LedgerRow, RedpacketRow};
use crate::error::Result;

/// 领取前的红包快照。一次查询同时带回 owner 与 conv，避免同一事务里
/// 对同一行查两遍。
pub(in crate::domain) struct RedpacketState {
    pub from_uid: String,
    pub conv_id: String,
    pub total: i64,
    pub count: i64,
    pub claimed: i64,
    pub claimed_total: i64,
    pub claimers_json: String,
    pub status: String,
}

pub(in crate::domain) struct ExpiredPacket {
    pub id: String,
    pub from_uid: String,
    pub total: i64,
    pub claimed_total: i64,
}

/// 读余额。`None` = 没有钱包行；调用方按 0 处理，但不会把读取失败折成 0。
pub(in crate::domain) fn wallet_balance(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Option<i64>> {
    let balance = conn
        .query_row(
            "SELECT balance FROM wallets WHERE user_id = ?1",
            params![user_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    Ok(balance)
}

pub(in crate::domain) fn ensure_wallet(conn: &StorageConnection<'_>, user_id: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO wallets(user_id, balance) VALUES(?1, 0)
         ON CONFLICT(user_id) DO NOTHING",
        params![user_id],
    )?;
    Ok(())
}

pub(in crate::domain) use crate::domain::repo::users::user_exists;

pub(in crate::domain) fn debit_if_sufficient(
    conn: &StorageConnection<'_>,
    user_id: &str,
    amount: i64,
) -> Result<usize> {
    let updated = conn.execute(
        "UPDATE wallets SET balance = balance - ?1 WHERE user_id = ?2 AND balance >= ?1",
        params![amount, user_id],
    )?;
    Ok(updated)
}

pub(in crate::domain) fn credit(
    conn: &StorageConnection<'_>,
    user_id: &str,
    amount: i64,
) -> Result<usize> {
    let updated = conn.execute(
        "UPDATE wallets SET balance = balance + ?1 WHERE user_id = ?2",
        params![amount, user_id],
    )?;
    Ok(updated)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::domain) fn log_ledger(
    conn: &StorageConnection<'_>,
    user_id: &str,
    kind: &str,
    amount: i64,
    counterparty: &str,
    ref_id: &str,
    memo: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO ledger(user_id, kind, amount, counterparty, ref_id, memo, created_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![user_id, kind, amount, counterparty, ref_id, memo, now],
    )?;
    Ok(())
}

pub(in crate::domain) fn ledger_of(
    conn: &StorageConnection<'_>,
    user_id: &str,
    since: i64,
    limit: i64,
) -> Result<Vec<LedgerRow>> {
    let stmt = conn.prepare(
        "SELECT id, kind, amount, counterparty, ref_id, memo, created_at
         FROM ledger WHERE user_id = ?1 AND id > ?2 ORDER BY id ASC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![user_id, since, limit], |r| {
        Ok(LedgerRow {
            id: r.get(0)?,
            kind: r.get(1)?,
            amount: r.get(2)?,
            counterparty: r.get(3)?,
            ref_id: r.get(4)?,
            memo: r.get(5)?,
            created_at: r.get(6)?,
        })
    })?;
    let ledger = rows.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(ledger)
}

pub(in crate::domain) fn ledger_head(conn: &StorageConnection<'_>, user_id: &str) -> Result<i64> {
    let head = conn.query_row(
        "SELECT COALESCE(MAX(id), 0) FROM ledger WHERE user_id = ?1",
        params![user_id],
        |r| r.get::<_, i64>(0),
    )?;
    Ok(head)
}

/// `wallet_idem` 占位行的事务内读取结果。
pub(in crate::domain) struct IdemRow {
    pub request_hash: String,
    pub state: String,
    pub response: Option<String>,
    pub lease_until_ms: i64,
}

/// 事务内占位：插入一条 `in_progress` 行。
///
/// 返回 `true` 表示本次插入成功（调用方拿到 `Fresh`）；`false` 表示
/// `(user_id, key)` 已存在，调用方必须走 [`idem_fetch`] 分类（重放/冲突/
/// 进行中/租约接管）。`ON CONFLICT DO NOTHING` 让并发同键的第二个事务在
/// 唯一约束上串行后落到冲突分支，而不是报唯一键错误。
pub(in crate::domain) fn idem_claim_insert(
    conn: &StorageConnection<'_>,
    user_id: &str,
    key: &str,
    request_hash: &str,
    now: i64,
    lease_until_ms: i64,
) -> Result<bool> {
    let inserted = conn.execute(
        "INSERT INTO wallet_idem(user_id, key, request_hash, state, lease_until_ms, response, created_at)
         VALUES(?1, ?2, ?3, 'in_progress', ?4, NULL, ?5)
         ON CONFLICT(user_id, key) DO NOTHING",
        params![user_id, key, request_hash, lease_until_ms, now],
    )?;
    Ok(inserted == 1)
}

pub(in crate::domain) fn idem_fetch(
    conn: &StorageConnection<'_>,
    user_id: &str,
    key: &str,
) -> Result<Option<IdemRow>> {
    let row = conn
        .query_row(
            "SELECT request_hash, state, response, lease_until_ms
             FROM wallet_idem WHERE user_id = ?1 AND key = ?2",
            params![user_id, key],
            |r| {
                Ok(IdemRow {
                    request_hash: r.get(0)?,
                    state: r.get(1)?,
                    response: r.get(2)?,
                    lease_until_ms: r.get(3)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// 租约过期接管：仅当旧占位的租约已过，才把它重新置为 `in_progress`。
///
/// 返回 `true` 表示接管成功（调用方继续执行业务）；`false` 表示被并发
/// 事务抢先接管（条件 UPDATE 影响 0 行），调用方应退化为 InFlight 让客户端
/// 稍后重试，而不是覆盖别人的占位。
pub(in crate::domain) fn idem_takeover(
    conn: &StorageConnection<'_>,
    user_id: &str,
    key: &str,
    request_hash: &str,
    now: i64,
    lease_until_ms: i64,
) -> Result<bool> {
    let updated = conn.execute(
        "UPDATE wallet_idem
            SET request_hash = ?3, state = 'in_progress', lease_until_ms = ?4, response = NULL
          WHERE user_id = ?1 AND key = ?2 AND lease_until_ms <= ?5",
        params![user_id, key, request_hash, lease_until_ms, now],
    )?;
    Ok(updated == 1)
}

/// 业务成功后在**同一事务**内把占位行置为 `done` 并回写首次响应。
/// 与扣款/记账同提交：事务回滚时占位行一起消失，不会留下"已完成"假象。
pub(in crate::domain) fn idem_complete(
    conn: &StorageConnection<'_>,
    user_id: &str,
    key: &str,
    response_json: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE wallet_idem SET state = 'done', response = ?3, lease_until_ms = 0
         WHERE user_id = ?1 AND key = ?2",
        params![user_id, key, response_json],
    )?;
    Ok(())
}

/// 清理过期的 `done` 行（24h TTL）。`in_progress` 行**不删**：它们由租约
/// 接管逻辑处理，直接删除会让崩溃恢复失去占位依据。
pub(in crate::domain) fn idem_gc(conn: &StorageConnection<'_>, cutoff: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM wallet_idem WHERE state = 'done' AND created_at < ?1",
        params![cutoff],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(in crate::domain) fn insert_redpacket(
    conn: &StorageConnection<'_>,
    id: &str,
    from: &str,
    conv_id: &str,
    total: i64,
    count: i64,
    memo: &str,
    now: i64,
    expire_at: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO redpackets(id, from_uid, conv_id, total, count, claimed, claimed_total, claimers, memo, status, created_at, expire_at)
         VALUES(?1, ?2, ?3, ?4, ?5, 0, 0, '[]', ?6, 'open', ?7, ?8)",
        params![id, from, conv_id, total, count, memo, now, expire_at],
    )?;
    Ok(())
}

pub(in crate::domain) fn redpacket(
    conn: &StorageConnection<'_>,
    id: &str,
) -> Result<Option<RedpacketRow>> {
    let row = conn
        .query_row(
            "SELECT id, from_uid, conv_id, total, count, claimed, claimed_total, memo, status, created_at, expire_at
             FROM redpackets WHERE id = ?1",
            params![id],
            |r| {
                Ok(RedpacketRow {
                    id: r.get(0)?,
                    from_uid: r.get(1)?,
                    conv_id: r.get(2)?,
                    total: r.get(3)?,
                    count: r.get(4)?,
                    claimed: r.get(5)?,
                    claimed_total: r.get(6)?,
                    memo: r.get(7)?,
                    status: r.get(8)?,
                    created_at: r.get(9)?,
                    expire_at: r.get(10)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

pub(in crate::domain) fn redpacket_state(
    conn: &StorageConnection<'_>,
    id: &str,
    for_update: bool,
) -> Result<Option<RedpacketState>> {
    // PostgreSQL 领取事务先锁红包行，后续同一包的所有领取串行化；
    // SQLite 的单写锁已经提供同等串行性，不支持 `FOR UPDATE`。
    let sql = if for_update && conn.dialect() == crate::storage::StorageDialect::Postgres {
        "SELECT total, count, claimed, claimed_total, claimers, status, from_uid, conv_id
         FROM redpackets WHERE id = ?1 FOR UPDATE"
    } else {
        "SELECT total, count, claimed, claimed_total, claimers, status, from_uid, conv_id
         FROM redpackets WHERE id = ?1"
    };
    let state = conn
        .query_row(
            sql,
            params![id],
            |r| {
                Ok(RedpacketState {
                    total: r.get(0)?,
                    count: r.get(1)?,
                    claimed: r.get(2)?,
                    claimed_total: r.get(3)?,
                    claimers_json: r.get(4)?,
                    status: r.get(5)?,
                    from_uid: r.get(6)?,
                    conv_id: r.get(7)?,
                })
            },
        )
        .optional()?;
    Ok(state)
}

pub(in crate::domain) fn record_claim(
    conn: &StorageConnection<'_>,
    redpacket_id: &str,
    user_id: &str,
    share: i64,
    now: i64,
) -> Result<usize> {
    // PG 用唯一领取表兜底；SQLite 没有这张表，`claimers` 列表在单写锁下
    // 就是领取记录，直接返回成功让既有领取流程继续。
    if conn.dialect() != crate::storage::StorageDialect::Postgres {
        return Ok(1);
    }
    let inserted = conn.execute(
        "INSERT INTO redpacket_claims(redpacket_id, user_id, share, claimed_at)
         VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT (redpacket_id, user_id) DO NOTHING",
        params![redpacket_id, user_id, share, now],
    )?;
    Ok(inserted)
}

pub(in crate::domain) fn update_claim(
    conn: &StorageConnection<'_>,
    id: &str,
    share: i64,
    claimers_json: &str,
    now: i64,
) -> Result<usize> {
    // 条件 UPDATE 是最后一道闸：即使调用方漏了预检，已领完/过期/已关闭
    // 也不能再加一笔。返回 0 表示状态在事务内已经变了，调用方必须回滚。
    let updated = conn.execute(
        "UPDATE redpackets SET claimed = claimed + 1, claimed_total = claimed_total + ?1,
                claimers = ?2, status = CASE WHEN claimed + 1 >= count THEN 'finished' ELSE status END
         WHERE id = ?3 AND status = 'open' AND claimed < count AND expire_at > ?4",
        params![share, claimers_json, id, now],
    )?;
    Ok(updated)
}

pub(in crate::domain) fn expired_packets(
    conn: &StorageConnection<'_>,
    now: i64,
) -> Result<Vec<ExpiredPacket>> {
    let stmt = conn.prepare(
        "SELECT id, from_uid, total, claimed_total FROM redpackets
         WHERE status = 'open' AND expire_at <= ?1",
    )?;
    let rows = stmt.query_map(params![now], |r| {
        Ok(ExpiredPacket {
            id: r.get(0)?,
            from_uid: r.get(1)?,
            total: r.get(2)?,
            claimed_total: r.get(3)?,
        })
    })?;
    let packets = rows.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(packets)
}

pub(in crate::domain) fn mark_expired(conn: &StorageConnection<'_>, id: &str) -> Result<usize> {
    let updated = conn.execute(
        "UPDATE redpackets SET status = 'expired' WHERE id = ?1",
        params![id],
    )?;
    Ok(updated)
}

pub(in crate::domain) fn total_wallets(conn: &StorageConnection<'_>) -> Result<i64> {
    let total = conn.query_row("SELECT COALESCE(SUM(balance), 0) FROM wallets", params![], |r| {
        r.get::<_, i64>(0)
    })?;
    Ok(total)
}

pub(in crate::domain) fn open_escrow(conn: &StorageConnection<'_>) -> Result<i64> {
    let escrow = conn.query_row(
        "SELECT COALESCE(SUM(total - claimed_total), 0) FROM redpackets WHERE status = 'open'",
        params![],
        |r| r.get::<_, i64>(0),
    )?;
    Ok(escrow)
}
