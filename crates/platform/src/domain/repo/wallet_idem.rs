//! **仓储层**（`wallet_idem`，历史模块名保留）：事务内幂等占位的**唯一 SQL 实现**，
//! 通用 `idempotency` 表使用（表名由调用方传入）。
//!
//! 占位生命周期（`in_progress` → `done` / 租约过期接管 / 过期清理）的状态
//! 分类在 [`crate::domain::idem`]；本文件只做语句。表名只来自编译期常量
//! （`IDEM_TABLE_GENERIC`），由本 crate 传入，用户输入一律走 `params!` 绑定，
//! 不拼进 SQL。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

/// 幂等占位行的事务内读取结果。
pub(in crate::domain) struct IdemRow {
    pub request_hash: String,
    pub state: String,
    pub response: Option<String>,
    pub lease_until_ms: i64,
}

/// 事务内占位：插入一条 `in_progress` 行。
///
/// 返回 `true` 表示本次插入成功（调用方拿到 `Fresh`）；`false` 表示
/// `(user_id, key)` 已存在，调用方必须走 [`fetch`] 分类（重放/冲突/
/// 进行中/租约接管）。`ON CONFLICT DO NOTHING` 让并发同键的第二个事务在
/// 唯一约束上串行后落到冲突分支，而不是报唯一键错误。
pub(in crate::domain) async fn claim_insert(
    conn: &StorageConnection,
    table: &str,
    user_id: &str,
    key: &str,
    request_hash: &str,
    now: i64,
    lease_until_ms: i64,
) -> Result<bool> {
    let sql = format!(
        "INSERT INTO {table}(user_id, key, request_hash, state, lease_until_ms, response, created_at)
         VALUES(?1, ?2, ?3, 'in_progress', ?4, NULL, ?5)
         ON CONFLICT(user_id, key) DO NOTHING"
    );
    let inserted = conn.execute(
        &sql,
        params![user_id, key, request_hash, lease_until_ms, now],
    ).await?;
    Ok(inserted == 1)
}

pub(in crate::domain) async fn fetch(
    conn: &StorageConnection,
    table: &str,
    user_id: &str,
    key: &str,
) -> Result<Option<IdemRow>> {
    let sql = format!(
        "SELECT request_hash, state, response, lease_until_ms
         FROM {table} WHERE user_id = ?1 AND key = ?2"
    );
    let row = conn
        .query_row(&sql, params![user_id, key], |r| {
            Ok(IdemRow {
                request_hash: r.get(0)?,
                state: r.get(1)?,
                response: r.get(2)?,
                lease_until_ms: r.get(3)?,
            })
        })
        .await.optional()?;
    Ok(row)
}

/// 租约过期接管：仅当旧占位的租约已过，才把它重新置为 `in_progress`。
///
/// 返回 `true` 表示接管成功（调用方继续执行业务）；`false` 表示被并发
/// 事务抢先接管（条件 UPDATE 影响 0 行），调用方应退化为 InFlight 让客户端
/// 稍后重试，而不是覆盖别人的占位。
pub(in crate::domain) async fn takeover(
    conn: &StorageConnection,
    table: &str,
    user_id: &str,
    key: &str,
    request_hash: &str,
    now: i64,
    lease_until_ms: i64,
) -> Result<bool> {
    let sql = format!(
        "UPDATE {table}
            SET request_hash = ?3, state = 'in_progress', lease_until_ms = ?4, response = NULL
          WHERE user_id = ?1 AND key = ?2 AND lease_until_ms <= ?5"
    );
    let updated = conn.execute(
        &sql,
        params![user_id, key, request_hash, lease_until_ms, now],
    ).await?;
    Ok(updated == 1)
}

/// 业务成功后在**同一事务**内把占位行置为 `done` 并回写首次响应。
/// 与业务写同提交：事务回滚时占位行一起消失，不会留下"已完成"假象。
pub(in crate::domain) async fn complete(
    conn: &StorageConnection,
    table: &str,
    user_id: &str,
    key: &str,
    response_json: &str,
) -> Result<()> {
    let sql = format!(
        "UPDATE {table} SET state = 'done', response = ?3, lease_until_ms = 0
         WHERE user_id = ?1 AND key = ?2"
    );
    conn.execute(&sql, params![user_id, key, response_json]).await?;
    Ok(())
}

/// 清理过期的 `done` 行（24h TTL）。`in_progress` 行**不删**：它们由租约
/// 接管逻辑处理，直接删除会让崩溃恢复失去占位依据。两张表共用这一份实现。
pub(in crate::domain) async fn gc(conn: &StorageConnection, table: &str, cutoff: i64) -> Result<()> {
    let sql = format!("DELETE FROM {table} WHERE state = 'done' AND created_at < ?1");
    conn.execute(&sql, params![cutoff]).await?;
    Ok(())
}
