//! 短信重发冷却（共享存储）：同一键在冷却窗口内只允许一次重发。
//!
//! 旧实现是 server 进程内的 `Arc<Mutex<HashMap<String, i64>>>`，多实例部署时各算
//! 各的，等于没限。本模块把“上次发送时间”落到 identity 库表
//! `identity_sms_resend_cooldown`，经后端无关的 [`SqlExec`] 在 SQLite/PG 上跑同一份
//! SQL。UPSERT ... ON CONFLICT DO UPDATE ... WHERE + RETURNING 做原子条件更新：
//! 窗口内的冲突行不更新、RETURNING 无行 → 拒绝；新键或窗口外的旧键放行并刷新时间。
//!
//! # 接线范围（方向 2 W1c：SQLite/PG 同一实现）
//!
//! server 装配层经平台 `StorageConnection` 执行端口调用本模块，SQLite 与 PG 走同一份
//! UPSERT/RETURNING SQL：SQLite 表由 `wxlike_identity::migrate`（本模块 `migrate`）
//! 幂等建表，PG 表由根迁移 `migrations/0024_identity_sms_resend_cooldown.sql` +
//! `scripts/pg_apply_root_migrations.sh`（M028）+ `identity_mount::assemble` 的 PG 臂
//! 幂等创建。server 侧不再保留进程内 map 双路径。
//!
//! 该表是操作态限流桶（过期行由 sweep 清理），按 `qr_rate` 先例登记进
//! `crates/platform` 的 `DEVICE_LOCAL_TABLES` 与导入器 `DEFAULT_SKIP`：不参与平台
//! 快照启动守卫 / `pg_schema_parity` 的同名对象校验，也不做 SQLite→PG 行拷贝。
//! 本模块的 SQLite 单测经 `crate::testing::db()`（跑全局 `migrate`）验证 SQL。
//!
//! 与 [`crate::throttle`] 的区别：`throttle` 管“小时级尝试次数 + 封禁”（防暴力枚举/
//! 刷量，表 `identity_throttle`），本模块只管“同一手机号/挑战 60s 内能否再发一次”
//! 的重发间隔（表 `identity_sms_resend_cooldown`），语义不同，不合并表。
//!
//! 失败封闭：DB 读写错误由调用方映射为 500，不回退内存表或静默放行。

use rusqlite::Connection;

use crate::sqlport::{ColKind, SqlExec, SqlParam};
use crate::Result;

/// 重发冷却窗口：同手机号/挑战 60s 内只允许一次（与旧进程内常量一致）。
pub const SMS_RESEND_COOLDOWN_MS: i64 = 60_000;
/// 每次顺带清理的过期冷却行上限（避免单次大删除）。
pub const SMS_COOLDOWN_SWEEP_LIMIT: i64 = 100;

/// 幂等建表（SQLite）；由 `wxlike_identity::migrate` 在平台库启动时调用。
pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
CREATE TABLE IF NOT EXISTS identity_sms_resend_cooldown (
    key          TEXT    PRIMARY KEY,
    last_sent_at INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_identity_sms_cooldown_expiry
    ON identity_sms_resend_cooldown(expires_at);
"#,
    )?;
    Ok(())
}

/// 检查并记录一次重发：窗口内返回 `Ok(false)`（不写）；放行时原子刷新 `last_sent_at`。
///
/// 单条 UPSERT ... ON CONFLICT DO UPDATE ... WHERE + RETURNING：
/// * 新键：INSERT 成功并返回 key → 放行；
/// * 窗口内冲突：WHERE 不满足，UPDATE 跳过，RETURNING 无行 → 拒绝；
/// * 窗口外冲突：WHERE 满足，刷新时间并返回 key → 放行。
pub async fn check_and_record_with<E: SqlExec + ?Sized>(
    exec: &E,
    key: &str,
    now: i64,
    window_ms: i64,
) -> Result<bool> {
    let expires_at = now.saturating_add(window_ms);
    let row = exec
        .query(
            "INSERT INTO identity_sms_resend_cooldown(key, last_sent_at, expires_at) \
         VALUES(?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET \
             last_sent_at = excluded.last_sent_at, \
             expires_at = excluded.expires_at \
         WHERE excluded.last_sent_at - identity_sms_resend_cooldown.last_sent_at >= ?4 \
         RETURNING key",
            &[
                SqlParam::Text(key.to_string()),
                SqlParam::Int(now),
                SqlParam::Int(expires_at),
                SqlParam::Int(window_ms),
            ],
            &[ColKind::Text],
        )
        .await?;
    Ok(row.is_some_and(|rows| !rows.is_empty()))
}

/// 删除过期冷却行（`expires_at <= now`），限量；返回删除行数。
///
/// 用主键 `key` 的子查询定位，SQLite 与 PG 均支持 `IN (SELECT ... LIMIT)`。
pub async fn sweep_expired_with<E: SqlExec + ?Sized>(
    exec: &E,
    now: i64,
    limit: i64,
) -> Result<usize> {
    exec.exec(
        "DELETE FROM identity_sms_resend_cooldown \
         WHERE key IN ( \
             SELECT key FROM identity_sms_resend_cooldown \
             WHERE expires_at <= ?1 LIMIT ?2 \
         )",
        &[SqlParam::Int(now), SqlParam::Int(limit)],
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlport::SqliteExec;
    use crate::testing::db;

    #[tokio::test]
    async fn first_allowed_then_within_window_rejected_then_after_window_allowed() {
        let conn = db();
        let exec = SqliteExec(&conn);
        let key = "phone:+8613800000001";

        assert!(
            check_and_record_with(&exec, key, 1_000, SMS_RESEND_COOLDOWN_MS)
                .await
                .unwrap()
        );
        // 窗口内（差 59_999ms）拒绝，且不刷新时间。
        assert!(!check_and_record_with(
            &exec,
            key,
            1_000 + SMS_RESEND_COOLDOWN_MS - 1,
            SMS_RESEND_COOLDOWN_MS
        )
        .await
        .unwrap());
        // 恰好窗口边界（>=）放行。
        assert!(check_and_record_with(
            &exec,
            key,
            1_000 + SMS_RESEND_COOLDOWN_MS,
            SMS_RESEND_COOLDOWN_MS
        )
        .await
        .unwrap());
    }

    #[tokio::test]
    async fn different_keys_are_independent() {
        let conn = db();
        let exec = SqliteExec(&conn);
        assert!(
            check_and_record_with(&exec, "phone:a", 1_000, SMS_RESEND_COOLDOWN_MS)
                .await
                .unwrap()
        );
        assert!(
            check_and_record_with(&exec, "phone:b", 1_000, SMS_RESEND_COOLDOWN_MS)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn sweep_deletes_only_expired_and_respects_limit() {
        let conn = db();
        let exec = SqliteExec(&conn);
        // old：expires=61_000；fresh：expires=62_000。
        check_and_record_with(&exec, "old", 1_000, SMS_RESEND_COOLDOWN_MS)
            .await
            .unwrap();
        check_and_record_with(&exec, "fresh", 2_000, SMS_RESEND_COOLDOWN_MS)
            .await
            .unwrap();

        let deleted = sweep_expired_with(&exec, 61_000, 1).await.unwrap();
        assert_eq!(deleted, 1, "limit=1 只删最早过期的一行");

        // fresh 仍在窗口内（61_000 - 2_000 = 59_000 < 60_000），再查被拒。
        assert!(
            !check_and_record_with(&exec, "fresh", 61_000, SMS_RESEND_COOLDOWN_MS)
                .await
                .unwrap()
        );

        // 到 fresh 过期点后全量清理。
        let deleted = sweep_expired_with(&exec, 62_000, SMS_COOLDOWN_SWEEP_LIMIT)
            .await
            .unwrap();
        assert_eq!(deleted, 1);
    }
}
