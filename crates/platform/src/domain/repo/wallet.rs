//! **仓储层**（`wallet`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。
//!
//! 金额校验、份额分配与红包状态机留在 [`crate::domain::wallet`]；幂等占位
//! 状态机在 [`crate::domain::idem`]（钱包侧薄封装 [`crate::domain::wallet_idem`]），
//! 其 SQL 在 [`crate::domain::repo::wallet_idem`]；本文件只负责余额、账本与红包行读写。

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

/// 一条钱包流水写入所需的全部字段。
pub(in crate::domain) struct LedgerEntryInput<'a> {
    pub user_id: &'a str,
    pub kind: &'a str,
    pub amount: i64,
    pub counterparty: &'a str,
    pub ref_id: &'a str,
    pub memo: &'a str,
    pub now: i64,
}

pub(in crate::domain) fn log_ledger(
    conn: &StorageConnection<'_>,
    input: &LedgerEntryInput<'_>,
) -> Result<()> {
    let LedgerEntryInput {
        user_id,
        kind,
        amount,
        counterparty,
        ref_id,
        memo,
        now,
    } = *input;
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

/// 写入一个红包记录所需的全部字段。
pub(in crate::domain) struct RedpacketInsertInput<'a> {
    pub id: &'a str,
    pub from: &'a str,
    pub conv_id: &'a str,
    pub total: i64,
    pub count: i64,
    pub memo: &'a str,
    pub now: i64,
    pub expire_at: i64,
}

pub(in crate::domain) fn insert_redpacket(
    conn: &StorageConnection<'_>,
    input: &RedpacketInsertInput<'_>,
) -> Result<()> {
    let RedpacketInsertInput {
        id,
        from,
        conv_id,
        total,
        count,
        memo,
        now,
        expire_at,
    } = *input;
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
        .query_row(sql, params![id], |r| {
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
        })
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
    // 条件认领：只有仍处于 open 的红包能被翻成 expired。PG 并发 sweep 下，行锁 +
    // 该守卫让败者影响 0 行；SQLite 写锁同理。调用方据返回行数决定是否退款。
    let updated = conn.execute(
        "UPDATE redpackets SET status = 'expired' WHERE id = ?1 AND status = 'open'",
        params![id],
    )?;
    Ok(updated)
}

pub(in crate::domain) fn total_wallets(conn: &StorageConnection<'_>) -> Result<i64> {
    let total = conn.query_row(
        "SELECT COALESCE(SUM(balance), 0) FROM wallets",
        params![],
        |r| r.get::<_, i64>(0),
    )?;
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

/// 某用户名下仍未结算的红包托管金额：`status='open'` 且尚有未领份额
/// （`total > claimed_total`）。注销清理前必须为 0——否则 `wallets` 行被删后，
/// 过期退款巡检的 `credit()` 影响 0 行却仍写退款流水，托管资金凭空消失（#635 P1-4）。
/// 已 `expired` 的包由 sweep 在同一事务内完成退款，不再计入。
pub(in crate::domain) fn unsettled_escrow(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<i64> {
    // PG 上 `SUM(bigint)` 返回 NUMERIC，`FromStorage i64` 无法解码；显式
    // `CAST(... AS BIGINT)` 让 SQLite/PG 都稳定返回 8 字节整数（#652 CI A6）。
    let escrow = conn.query_row(
        "SELECT CAST(COALESCE(SUM(total - claimed_total), 0) AS BIGINT) FROM redpackets \
         WHERE from_uid = ?1 AND status = 'open' AND total > claimed_total",
        params![user_id],
        |r| r.get::<_, i64>(0),
    )?;
    Ok(escrow)
}

#[cfg(test)]
mod escrow_tests {
    use super::unsettled_escrow;
    use crate::Platform;

    /// #635 P1-4：注销前必须能看到未结算红包托管；过期清扫退款后（status=expired）
    /// 不再计入，避免"余额为 0 但托管未退"的账号通过注销校验。
    #[test]
    fn unsettled_escrow_counts_open_remainder_then_clears_after_sweep() {
        let p = Platform::in_memory().expect("in-memory platform");
        let a = p.register("alice", "pw").expect("register");
        p.fund(&a, 1_000, "test").expect("fund");
        let rp = p
            .create_redpacket(&a, 300, 3, "包", None)
            .expect("redpacket");

        let c = p.db().acquire();
        assert_eq!(unsettled_escrow(&c, &a).expect("escrow"), 300);
        drop(c);

        let c = p.db().acquire();
        c.execute(
            "UPDATE redpackets SET expire_at = ?1 WHERE id = ?2",
            crate::storage::params![1i64, rp],
        )
        .expect("expire packet");
        drop(c);

        assert_eq!(p.sweep_expired_redpackets().expect("sweep"), 1);
        let c = p.db().acquire();
        assert_eq!(unsettled_escrow(&c, &a).expect("escrow"), 0);
    }
}
