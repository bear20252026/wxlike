//! 扫码建票限流（多实例共享存储）：固定 60s 对齐桶 + 原子 UPSERT 计数。
//!
//! 旧实现是 server 进程内的 `Arc<Mutex<HashMap>>` 滑动窗口，多个 server 进程
//! 各算各的，等于没限。本模块把计数落到平台同一个 SQLite 库的
//! `identity_qr_create_counter` 表：多个 server 进程同库并发时，由
//! `INSERT ... ON CONFLICT DO UPDATE SET count = count + 1 ... RETURNING count`
//! 单语句原子递增，第 `limit + 1` 次在数据库层被拒，**不依赖任何进程内状态**。
//!
//! 失败封闭：计数写/读失败由调用方映射为 503 `RATE_LIMIT_UNAVAILABLE`，
//! 宁可拒绝建票，也不回退内存表或静默放行。
//!
//! 桶是**固定窗口**（`bucket_start` 按 `window_ms` 对齐），不是滑动窗口：
//! 窗口边界处计数清零重开，语义简单且与 `identity_throttle` 固定窗口口径一致。

use rusqlite::Connection;

use crate::sqlport::{ColKind, SqlExec, SqlParam};
use crate::{IdError, Result};

/// 同一 key（device_id 或归一化 IP）每个固定窗口最多建票张数。
pub const QR_CREATE_LIMIT: i64 = 10;
/// 固定窗口长度：60s，桶起点按此对齐。
pub const QR_CREATE_WINDOW_MS: i64 = 60_000;
/// 建票路径顺带清理的过期桶上限（每次 ≤100 行，避免单次大删除）。
pub const QR_CREATE_SWEEP_LIMIT: i64 = 100;
/// 后台低频清理间隔（秒）：30~60s 区间取 45s。
pub const QR_CREATE_SWEEP_INTERVAL_SECS: u64 = 45;

/// 一次建票计数的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QrCreateQuota {
    /// 本桶当前累计计数（含本次 UPSERT）。
    pub count: i64,
    pub limit: i64,
    /// 距当前桶过期的毫秒数（用于 429 `retry_after_ms`）。
    pub retry_after_ms: i64,
    pub bucket_start: i64,
    pub expires_at: i64,
}

impl QrCreateQuota {
    /// `count <= limit` 才放行；第 `limit + 1` 次起拒绝。
    pub fn allowed(&self) -> bool {
        self.count <= self.limit
    }
}

/// 桶键归一化：`device_id` 非空 → `device:<id>`；否则 `ip:<addr>`。
/// 前缀区分维度，避免 device_id 字面值与 IP 撞桶。
pub fn normalize_key(device_id: Option<&str>, ip: &str) -> String {
    match device_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(d) => format!("device:{d}"),
        None => format!("ip:{ip}"),
    }
}

/// 桶起点按窗口对齐（`rem_euclid` 对负时间戳也安全；正常 epoch 毫秒为正）。
fn aligned_bucket_start(now: i64, window_ms: i64) -> i64 {
    now - now.rem_euclid(window_ms)
}

/// 幂等建表（随 `wxlike_identity::migrate` 启动执行）。
pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
CREATE TABLE IF NOT EXISTS identity_qr_create_counter (
    key          TEXT NOT NULL,
    bucket_start INTEGER NOT NULL,
    count        INTEGER NOT NULL DEFAULT 0,
    expires_at   INTEGER NOT NULL,
    PRIMARY KEY (key, bucket_start)
);
CREATE INDEX IF NOT EXISTS idx_identity_qr_counter_expiry
    ON identity_qr_create_counter(expires_at);
"#,
    )?;
    Ok(())
}

/// 原子计数并返回本桶最新计数。
///
/// UPSERT 单语句完成"插入或递增"并 `RETURNING count`：跨进程并发由 SQLite
/// 写锁串行化，返回值就是本次语句递增后的行值，不存在"先查后写"的竞态。
pub async fn count_and_check_with<E: SqlExec + ?Sized>(
    exec: &E,
    key: &str,
    now: i64,
    limit: i64,
    window_ms: i64,
) -> Result<QrCreateQuota> {
    let bucket_start = aligned_bucket_start(now, window_ms);
    let expires_at = bucket_start.saturating_add(window_ms);
    let row = exec
        .query(
            "INSERT INTO identity_qr_create_counter(key, bucket_start, count, expires_at) \
         VALUES(?1, ?2, 1, ?3) \
         ON CONFLICT(key, bucket_start) DO UPDATE SET \
             count = count + 1, \
             expires_at = excluded.expires_at \
         RETURNING count",
            &[
                SqlParam::Text(key.to_string()),
                SqlParam::Int(bucket_start),
                SqlParam::Int(expires_at),
            ],
            &[ColKind::Int],
        )
        .await?;
    let count = row
        .and_then(|rows| rows.into_iter().next())
        .ok_or(IdError::Corrupt("identity_qr_create_counter.count missing"))?
        .into_int()?;
    let retry_after_ms = expires_at.saturating_sub(now).max(0);
    Ok(QrCreateQuota {
        count,
        limit,
        retry_after_ms,
        bucket_start,
        expires_at,
    })
}

/// 删除过期桶（`expires_at <= now`），限量；返回删除行数。
///
/// 用复合主键 `(key, bucket_start)` 的行值子查询定位，避免只按 `key` 删到
/// 同一 key 的当前活桶；SQLite 与 PG 均支持 `(a,b) IN (SELECT ...)`。
pub async fn sweep_expired_with<E: SqlExec + ?Sized>(
    exec: &E,
    now: i64,
    limit: i64,
) -> Result<usize> {
    exec.exec(
        "DELETE FROM identity_qr_create_counter \
         WHERE (key, bucket_start) IN ( \
             SELECT key, bucket_start FROM identity_qr_create_counter \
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
    use std::time::{SystemTime, UNIX_EPOCH};

    #[tokio::test]
    async fn ten_allowed_eleventh_rejected_with_retry_after() {
        let conn = db();
        let exec = SqliteExec(&conn);
        let now = 1_000_000; // 桶起点 960_000，过期 1_020_000
        for i in 1..=QR_CREATE_LIMIT {
            let q = count_and_check_with(
                &exec,
                "device:test",
                now,
                QR_CREATE_LIMIT,
                QR_CREATE_WINDOW_MS,
            )
            .await
            .unwrap();
            assert_eq!(q.count, i);
            assert!(q.allowed());
        }
        let rejected = count_and_check_with(
            &exec,
            "device:test",
            now,
            QR_CREATE_LIMIT,
            QR_CREATE_WINDOW_MS,
        )
        .await
        .unwrap();
        assert_eq!(rejected.count, QR_CREATE_LIMIT + 1);
        assert!(!rejected.allowed());
        assert_eq!(rejected.retry_after_ms, 20_000);
        assert_eq!(rejected.bucket_start, 960_000);
        assert_eq!(rejected.expires_at, 1_020_000);
    }

    #[tokio::test]
    async fn new_bucket_resets_after_window() {
        let conn = db();
        let exec = SqliteExec(&conn);
        for _ in 0..QR_CREATE_LIMIT {
            count_and_check_with(
                &exec,
                "ip:203.0.113.1",
                1_000_000,
                QR_CREATE_LIMIT,
                QR_CREATE_WINDOW_MS,
            )
            .await
            .unwrap();
        }
        // 窗口滑过：新桶从 1 开始，放行。
        let fresh = count_and_check_with(
            &exec,
            "ip:203.0.113.1",
            1_060_001,
            QR_CREATE_LIMIT,
            QR_CREATE_WINDOW_MS,
        )
        .await
        .unwrap();
        assert_eq!(fresh.count, 1);
        assert!(fresh.allowed());
        // 1_060_001 落在对齐桶 [1_020_000, 1_080_000)，不是 1_060_000。
        assert_eq!(fresh.bucket_start, 1_020_000);
    }

    #[tokio::test]
    async fn sweep_deletes_only_expired_and_respects_limit() {
        let conn = db();
        let exec = SqliteExec(&conn);
        // 旧桶：expires_at=1_020_000；新桶：expires_at=2_040_000。
        count_and_check_with(
            &exec,
            "device:a",
            1_000_000,
            QR_CREATE_LIMIT,
            QR_CREATE_WINDOW_MS,
        )
        .await
        .unwrap();
        count_and_check_with(
            &exec,
            "device:a",
            2_000_000,
            QR_CREATE_LIMIT,
            QR_CREATE_WINDOW_MS,
        )
        .await
        .unwrap();
        // now=2_000_000：旧桶过期、新桶未过期；limit=1 只删一行。
        let deleted = sweep_expired_with(&exec, 2_000_000, 1).await.unwrap();
        assert_eq!(deleted, 1);
        // 新桶仍在：再计数应落在 2_000_000 桶且 count=2（前一次 + 本次）。
        let q = count_and_check_with(
            &exec,
            "device:a",
            2_000_000,
            QR_CREATE_LIMIT,
            QR_CREATE_WINDOW_MS,
        )
        .await
        .unwrap();
        assert_eq!(q.bucket_start, 1_980_000);
        assert_eq!(q.count, 2);
        // 到新桶过期点后全量清理。
        let deleted = sweep_expired_with(&exec, 2_040_000, QR_CREATE_SWEEP_LIMIT)
            .await
            .unwrap();
        assert_eq!(deleted, 1);
    }

    #[tokio::test]
    async fn normalize_key_prefixes_dimensions() {
        assert_eq!(normalize_key(Some("dev-1"), "1.2.3.4"), "device:dev-1");
        assert_eq!(normalize_key(Some("  "), "1.2.3.4"), "ip:1.2.3.4");
        assert_eq!(normalize_key(None, "1.2.3.4"), "ip:1.2.3.4");
    }

    /// 两个连接（模拟两个 server 进程）同库并发：第 11 次必须在数据库层被拒，
    /// 不依赖任何进程内状态。SQLite 写锁 + busy_timeout 串行化 UPSERT。
    #[tokio::test]
    async fn concurrent_eleventh_rejected_at_database() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("wxlike-qr-rate-{nanos}.db"));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));

        {
            let init = Connection::open(&path).unwrap();
            init.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=10000;")
                .unwrap();
            migrate(&init).unwrap();
        }

        let threads: Vec<_> = (0..QR_CREATE_LIMIT + 1)
            .map(|_| {
                let p = path.clone();
                std::thread::spawn(move || {
                    let conn = Connection::open(&p).unwrap();
                    conn.busy_timeout(std::time::Duration::from_secs(10))
                        .unwrap();
                    let exec = SqliteExec(&conn);
                    crate::test_block_on(async {
                        count_and_check_with(
                            &exec,
                            "device:race",
                            1_000_000,
                            QR_CREATE_LIMIT,
                            QR_CREATE_WINDOW_MS,
                        )
                        .await
                        .unwrap()
                        .count
                    })
                })
            })
            .collect();
        let mut counts: Vec<i64> = threads.into_iter().map(|h| h.join().unwrap()).collect();
        counts.sort_unstable();
        assert_eq!(counts, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
        let rejected = counts.iter().filter(|&&c| c > QR_CREATE_LIMIT).count();
        assert_eq!(rejected, 1, "第 11 次必须被拒");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }
}
