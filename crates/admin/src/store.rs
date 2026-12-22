//! G14 运营域的存储层：**一张库、一套迁移、一个写锁**。
//!
//! 为什么不是每个子域各开一条连接：SQLite 在同一文件上开多条连接没问题，
//! 但"谁在什么时候写了什么"会散成六份 WAL 状态，回滚和备份都要拼。
//! G14 的六个子域（auth/audit/identity/publishing/commerce/jobs）共用
//! [`Store`]，迁移是一条带版本号的链（`migrations/0001…0003`），回滚也按反序走。
//!
//! 这个 store 与 [`crate::accounts::AccountStore`] 指向**同一个文件**
//! （生产 PG 复用共享 PgPool 的 `admin` schema；测试走同一 SQLite 夹具），但各自持有连接、各管自己的表：账号/会话/留痕是 D3 的
//! 既有契约，G14 只在旁边加 `g14_*` 表，不做任何 `ALTER`。
//!
//! 一条硬约束写在 SQL 里而不是只写在文档里：`g14_audit` 与 `g14_journal`
//! 由触发器拒绝 UPDATE/DELETE。追责链和补账分录都不允许"事后编辑"。

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use wxlike_sqlstore::Connection;

use crate::error::Result;

/// 迁移正本。内嵌进二进制：部署时不需要额外分发 .sql 文件。
pub const UP_SQL: &str = include_str!("../migrations/0001_g14_ops.sql");

/// M-07：隐私证据表（域侧作业句柄 / 终态 / 产物 / 一次性领取）。
pub const UP_SQL_V2: &str = include_str!("../migrations/0002_privacy_evidence.sql");

/// M-08：`g14_journal` 的 no-delete trigger（补账分录只增不改）。
pub const UP_SQL_V3: &str = include_str!("../migrations/0003_journal_no_delete.sql");

/// M-09：留痕写入失败次数的持久化单行表。
pub const UP_SQL_V4: &str = include_str!("../migrations/0004_audit_failures.sql");

/// 回滚脚本。同样内嵌，供 `Store::rollback_all`（运维/测试）使用。
pub const DOWN_SQL: &str = include_str!("../migrations/0001_g14_ops.down.sql");

/// M-07 的回滚（先删证据表，再走 0001 的回滚）。
pub const DOWN_SQL_V2: &str = include_str!("../migrations/0002_privacy_evidence.down.sql");

/// M-08 的回滚（只摘 no-delete trigger）。
pub const DOWN_SQL_V3: &str = include_str!("../migrations/0003_journal_no_delete.down.sql");

/// M-09 的回滚（删失败计数表）。
pub const DOWN_SQL_V4: &str = include_str!("../migrations/0004_audit_failures.down.sql");

/// 本进程认识的 schema 版本。`PRAGMA user_version` 比它大 = 有新版本进程写过
/// 这份库，旧进程不该继续猜结构。
pub const SCHEMA_VERSION: i64 = 4;

/// 逐版迁移：`found < version` 才跑。每一步自带 `PRAGMA user_version`，
/// 因此"从 0 升到 3"与"从 2 升到 3"走的是同一段脚本，不另写分支。
const MIGRATIONS: &[(i64, &str)] = &[(1, UP_SQL), (2, UP_SQL_V2), (3, UP_SQL_V3), (4, UP_SQL_V4)];

const CONNECTION_PRAGMAS: &str = concat!(
    "PRAGMA journal_mode = WAL;\n",
    "PRAGMA foreign_keys = ON;\n",
    "PRAGMA busy_timeout = 5000;",
);

/// 旧库幂等补 `g14_stepup.session_key`（#654 HIGH 7 会话绑定）。
/// 表尚不存在（迁移未跑/异常库）时跳过，由迁移正本负责建表。
fn ensure_stepup_session_key(conn: &Connection) -> Result<()> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='g14_stepup'",
        [],
        |r| r.get(0),
    )?;
    if exists == 0 {
        return Ok(());
    }
    let mut stmt = conn.prepare("PRAGMA table_info(g14_stepup)")?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<_, _>>()?;
    if !cols.iter().any(|c| c == "session_key") {
        conn.execute_batch(
            "ALTER TABLE g14_stepup ADD COLUMN session_key TEXT NOT NULL DEFAULT '';",
        )?;
    }
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    /// 审计留痕写入失败次数。放在库里而不是 [`crate::audit::AuditLog`] 上：
    /// 六个子域各持一个 `AuditLog` 实例，写的是同一张 `g14_audit`，
    /// 所以"掉了多少条留痕"必须是一个进程级总数，而不是六份各自计数。
    audit_write_failures: Arc<AtomicU64>,
}

impl Store {
    /// 打开（必要时创建）adminx 库并跑迁移。迁移是幂等的：`CREATE ... IF NOT EXISTS`。
    pub fn open(path: &Path) -> Result<Self> {
        crate::ensure_parent(path)?;
        let conn = Connection::open(path)?;
        Self::prepare(conn)
    }

    /// PostgreSQL 运行时：复用进程共享 PgPool，连接固定到独立 `admin` schema。
    /// 表结构由根迁移 `migrations/0002_admin_native.sql` 建好，不再跑 SQLite
    /// pragma/迁移链。
    pub fn open_pg(pool: wxlike_sqlstore::PostgresPool) -> Result<Self> {
        let conn = Connection::from_postgres_pool(pool, Some("admin"))?;
        let persisted_failures: i64 = conn.query_row(
            "SELECT failures FROM g14_audit_failures WHERE id = 1",
            [],
            |r| r.get(0),
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            audit_write_failures: Arc::new(AtomicU64::new(persisted_failures.max(0) as u64)),
        })
    }

    /// 内存库：只给测试用。
    /// 因为 adminx 自己就是这份库的唯一进程；平台库才禁止内存（见 config.rs）。
    pub fn open_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(conn: Connection) -> Result<Self> {
        conn.execute_batch(CONNECTION_PRAGMAS)?;
        // 先读**既有**版本再决定是否迁移：反过来的话，迁移脚本里的
        // `PRAGMA user_version = 1` 会把"这是个更新的库"这个事实直接抹掉。
        let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found > SCHEMA_VERSION {
            return Err(crate::error::AdminError::bad_input(format!(
                "adminx 库的 schema 版本是 {found}，本进程只认识到 {SCHEMA_VERSION}：\
                 拒绝在更新的库上按旧结构写数据（换新版本二进制再起）"
            )));
        }
        for (version, sql) in MIGRATIONS {
            if found < *version {
                conn.execute_batch(sql)?;
            }
        }
        // #654 HIGH 7：旧库 g14_stepup 没有 session_key（会话绑定），幂等补列。
        ensure_stepup_session_key(&conn)?;
        // M-09：失败计数从库里接着数，重启不归零。
        let persisted_failures: i64 = conn.query_row(
            "SELECT failures FROM g14_audit_failures WHERE id = 1",
            [],
            |r| r.get(0),
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            audit_write_failures: Arc::new(AtomicU64::new(persisted_failures.max(0) as u64)),
        })
    }

    /// 锁中毒只可能发生在一次 panic 中途，连接本身还活着：恢复守卫比整进程崩掉好。
    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// ADR-28：一个同步 SQLite 临界区整段进 blocking 池。
    ///
    /// 锁在闭包**里面**取、在闭包里面放：调用方拿不到守卫，也就没法把它
    /// 带过 `await`。需要原子性的整段（例如审计哈希链的"读尾 + 插入"）必须
    /// 整个放进一个 `f`——搬线程不许搬原子边界。形状与
    /// `wxlike_platform::Db::blocking` 逐字对齐。
    pub async fn blocking<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        let ran = tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut guard)
        })
        .await;
        match ran {
            Ok(inner) => inner,
            Err(err) => {
                tracing::error!(%err, "adminx 阻塞库任务异常结束（blocking 池 panic 或被取消）");
                Err(crate::error::AdminError::Admission)
            }
        }
    }

    /// 记一次留痕写入失败，返回累计值（1-based，日志里直接可读）。
    ///
    /// 必须在**已持有锁的连接**上调用：失败通常就发生在同一次 `append` 的
    /// 临界区里，这里再 `lock()` 会自锁。持久化是尽力而为——写留痕都失败了，
    /// 这次 `UPDATE` 也可能失败；那就保留内存计数并报错，不能因为
    /// "记不上失败次数"把原始错误吞掉。
    pub(crate) fn note_audit_write_failure(&self, conn: &Connection) -> u64 {
        let seen = self.audit_write_failures.fetch_add(1, Ordering::Relaxed) + 1;
        if let Err(err) = conn.execute(
            "UPDATE g14_audit_failures SET failures = ?1, last_at_ms = ?2 WHERE id = 1",
            wxlike_sqlstore::params![seen as i64, wxlike_core::types::now_ms() as i64],
        ) {
            tracing::error!(%err, failures = seen, "留痕失败次数没能持久化（内存计数仍然有效）");
        }
        seen
    }

    /// 累计留痕写入失败次数。`/api/g14/audit/verify` 与健康面都读它。
    pub fn audit_write_failures(&self) -> u64 {
        self.audit_write_failures.load(Ordering::Relaxed)
    }

    pub fn user_version(&self) -> Result<i64> {
        let conn = self.lock();
        if conn.is_postgres() {
            return Ok(SCHEMA_VERSION);
        }
        Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// 执行回滚脚本。**会丢数据**，只给测试与人工回滚用（生产先快照）。
    pub fn rollback_all(&self) -> Result<()> {
        let conn = self.lock();
        conn.execute_batch(DOWN_SQL_V4)?;
        conn.execute_batch(DOWN_SQL_V3)?;
        conn.execute_batch(DOWN_SQL_V2)?;
        conn.execute_batch(DOWN_SQL)?;
        Ok(())
    }

    /// 库里的表名快照。给 `/health/summary` 与迁移用例核对"该建的都建了"。
    pub fn tables(&self) -> Result<Vec<String>> {
        let conn = self.lock();
        let sql = if conn.is_postgres() {
            "SELECT tablename FROM pg_tables WHERE schemaname = 'admin' AND tablename LIKE 'g14_%' ORDER BY tablename"
        } else {
            "SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'g14_%' ORDER BY name"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_is_idempotent_and_brings_every_table() {
        let store = Store::open_memory().unwrap();
        let before = store.tables().unwrap();
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
        for want in [
            "g14_audit",
            "g14_stepup",
            "g14_case",
            "g14_review_item",
            "g14_service_config",
            "g14_mini_release",
            "g14_merchant",
            "g14_card",
            "g14_card_redeem",
            "g14_order",
            "g14_refund",
            "g14_journal",
            "g14_recon_diff",
            "g14_job",
            "g14_privacy_request",
            "g14_privacy_evidence",
        ] {
            assert!(before.iter().any(|t| t == want), "缺表 {want}");
        }
        // 再跑一遍迁移：不该报错，也不该多出表
        for (_, sql) in MIGRATIONS {
            store.lock().execute_batch(sql).unwrap();
        }
        assert_eq!(store.tables().unwrap(), before);
    }

    #[test]
    fn rollback_removes_only_its_own_tables() {
        let store = Store::open_memory().unwrap();
        // 模拟 D3 既有表存在
        store
            .lock()
            .execute_batch("CREATE TABLE admin_oplog (id INTEGER PRIMARY KEY);")
            .unwrap();
        store.rollback_all().unwrap();
        assert!(store.tables().unwrap().is_empty());
        assert_eq!(store.user_version().unwrap(), 0);
        // 既有表必须还在：回滚不碰别人的对象
        let keep: i64 = store
            .lock()
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='admin_oplog'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(keep, 1);
        // 回滚后还能重新迁移（降级-升级往返）
        for (_, sql) in MIGRATIONS {
            store.lock().execute_batch(sql).unwrap();
        }
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn audit_and_journal_are_append_only_at_the_database_level() {
        let store = Store::open_memory().unwrap();
        let conn = store.lock();
        conn.execute(
            "INSERT INTO g14_audit (at_ms, actor, role, action, object_kind, object_id, reason, \
             trace, outcome, prev_hash, hash) VALUES (1,'ops','viewer','x','y','z','','t','ok','p','h1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO g14_journal (id, entry_no, line_no, account, direction, amount_cents, memo, \
             source, created_by, created_at) VALUES ('j1','E1',1,'acct','debit',100,'m','manual','ops',1)",
            [],
        )
        .unwrap();
        for sql in [
            "UPDATE g14_audit SET actor='evil'",
            "DELETE FROM g14_audit",
            "UPDATE g14_journal SET amount_cents=999",
            "DELETE FROM g14_journal",
        ] {
            let err = conn.execute(sql, []).unwrap_err();
            assert!(
                err.to_string().contains("append-only"),
                "{sql} 必须被数据库自己拦下，实际 {err}"
            );
        }
    }

    #[test]
    fn an_existing_v2_database_gains_the_no_delete_trigger() {
        // 老库（0001+0002，user_version=2）升级时只该跑 0003：不重建、不丢行，
        // 但补账分录从此也不能删。
        let path = std::env::temp_dir().join(format!(
            "wxlike-admin-g14-v2-{}.db",
            wxlike_platform::random_hex(8)
        ));
        {
            let store = Store::open(&path).unwrap();
            store
                .lock()
                .execute_batch("DROP TRIGGER g14_journal_no_delete; PRAGMA user_version = 2;")
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
        let conn = store.lock();
        conn.execute(
            "INSERT INTO g14_journal (id, entry_no, line_no, account, direction, amount_cents, memo, \
             source, created_by, created_at) VALUES ('j1','E1',1,'acct','debit',100,'m','manual','ops',1)",
            [],
        )
        .unwrap();
        let err = conn.execute("DELETE FROM g14_journal", []).unwrap_err();
        assert!(err.to_string().contains("append-only"), "{err}");
        let kept: i64 = conn
            .query_row("SELECT count(*) FROM g14_journal", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 1, "升级不该动既有分录");
    }

    #[test]
    fn audit_write_failures_survive_a_restart() {
        // M-09：失败计数落库，重启接着数；内存里与库里必须是同一个数。
        let path = std::env::temp_dir().join(format!(
            "wxlike-admin-m09-{}.db",
            wxlike_platform::random_hex(8)
        ));
        {
            let store = Store::open(&path).unwrap();
            {
                let conn = store.lock();
                assert_eq!(store.note_audit_write_failure(&conn), 1);
                assert_eq!(store.note_audit_write_failure(&conn), 2);
            }
            assert_eq!(store.audit_write_failures(), 2);
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.audit_write_failures(),
            2,
            "重启不许把已经发生的缺口归零"
        );
        let persisted: i64 = store
            .lock()
            .query_row(
                "SELECT failures FROM g14_audit_failures WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(persisted, 2);
    }

    #[test]
    fn newer_schema_is_refused_instead_of_guessed() {
        let path = std::env::temp_dir().join(format!(
            "wxlike-admin-g14-{}.db",
            wxlike_platform::random_hex(8)
        ));
        {
            let store = Store::open(&path).unwrap();
            store
                .lock()
                .execute_batch("PRAGMA user_version = 9;")
                .unwrap();
        }
        let err = match Store::open(&path) {
            Ok(_) => panic!("更新的 schema 必须被拒"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("schema 版本"), "{err}");
        let _ = std::fs::remove_file(&path);
    }
}
