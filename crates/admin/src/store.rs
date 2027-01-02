//! G14 运营域的存储层：**一张库、一套迁移、一个异步连接**。
//!
//! 为什么不是每个子域各开一条连接：SQLite 在同一文件上开多条连接没问题，
//! 但"谁在什么时候写了什么"会散成六份 WAL 状态，回滚和备份都要拼。
//! G14 的六个子域（auth/audit/identity/publishing/commerce/jobs）共用
//! [`Store`]，迁移是一条带版本号的链（`migrations/0001…0005`），回滚也按反序走。
//!
//! 这个 store 与 [`crate::accounts::AccountStore`] 指向**同一个文件**
//! （生产 PG 复用共享 PgPool 的 `admin` schema；测试走同一 SQLite 夹具），但各自持有连接、各管自己的表：账号/会话/留痕是 D3 的
//! 既有契约，G14 只在旁边加 `g14_*` 表，不做任何 `ALTER`。
//!
//! 一条硬约束写在 SQL 里而不是只写在文档里：`g14_audit` 由触发器拒绝
//! UPDATE/DELETE，追责链不允许"事后编辑"。#683 起 `g14_journal` 第 3 套账本
//! 已由迁移 0005 删除，人工补账统一走 `wxlike-ledger`。

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use wxlike_sqlstore::Connection;

use crate::error::Result;

/// 迁移正本。内嵌进二进制：部署时不需要额外分发 .sql 文件。
pub const UP_SQL: &str = include_str!("../migrations/0001_g14_ops.sql");

/// M-07：隐私证据表（域侧作业句柄 / 终态 / 产物 / 一次性领取）。
pub const UP_SQL_V2: &str = include_str!("../migrations/0002_privacy_evidence.sql");

/// M-08：`g14_journal` 的 no-delete trigger（历史迁移；0005 将删除该表）。
pub const UP_SQL_V3: &str = include_str!("../migrations/0003_journal_no_delete.sql");

/// M-09：留痕写入失败次数的持久化单行表。
pub const UP_SQL_V4: &str = include_str!("../migrations/0004_audit_failures.sql");

/// #683：停掉 admin 第 3 套账本，删除 `g14_journal`。
pub const UP_SQL_V5: &str = include_str!("../migrations/0005_drop_journal.sql");

/// #683 R2：删除 9 张 admin 平行表（commerce/publishing 已归域）。
pub const UP_SQL_V6: &str = include_str!("../migrations/0006_drop_g14_parallel_tables.sql");
/// 回滚占位（已迁域数据不回滚到 admin）。
pub const DOWN_SQL_V6: &str = include_str!("../migrations/0006_drop_g14_parallel_tables.down.sql");

/// 回滚脚本。同样内嵌，供 `Store::rollback_all`（运维/测试）使用。
pub const DOWN_SQL: &str = include_str!("../migrations/0001_g14_ops.down.sql");

/// M-07 的回滚（先删证据表，再走 0001 的回滚）。
pub const DOWN_SQL_V2: &str = include_str!("../migrations/0002_privacy_evidence.down.sql");

/// M-08 的回滚（只摘 no-delete trigger）。
pub const DOWN_SQL_V3: &str = include_str!("../migrations/0003_journal_no_delete.down.sql");

/// M-09 的回滚（删失败计数表）。
pub const DOWN_SQL_V4: &str = include_str!("../migrations/0004_audit_failures.down.sql");

/// #683 的 rollback 占位（旧账本不回滚）。
pub const DOWN_SQL_V5: &str = include_str!("../migrations/0005_drop_journal.down.sql");

/// 本进程认识的 schema 版本。`PRAGMA user_version` 比它大 = 有新版本进程写过
/// 这份库，旧进程不该继续猜结构。
pub const SCHEMA_VERSION: i64 = 6;

/// 逐版迁移：`found < version` 才跑。每一步自带 `PRAGMA user_version`，
/// 因此"从 0 升到 3"与"从 2 升到 3"走的是同一段脚本，不另写分支。
const MIGRATIONS: &[(i64, &str)] = &[
    (1, UP_SQL),
    (2, UP_SQL_V2),
    (3, UP_SQL_V3),
    (4, UP_SQL_V4),
    (5, UP_SQL_V5),
    (6, UP_SQL_V6),
];

const CONNECTION_PRAGMAS: &str = concat!(
    "PRAGMA journal_mode = WAL;\n",
    "PRAGMA foreign_keys = ON;\n",
    "PRAGMA busy_timeout = 5000;",
);

/// 旧库幂等补 `g14_stepup.session_key`（#654 HIGH 7 会话绑定）。
/// 表尚不存在（迁移未跑/异常库）时跳过，由迁移正本负责建表。
async fn ensure_stepup_session_key(conn: &Connection) -> Result<()> {
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='g14_stepup'",
            [],
            |r| r.get(0),
        )
        .await?;
    if exists == 0 {
        return Ok(());
    }
    let mut stmt = conn.prepare("PRAGMA table_info(g14_stepup)")?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .await?
        .collect::<std::result::Result<_, _>>()?;
    if !cols.iter().any(|c| c == "session_key") {
        conn.execute_batch(
            "ALTER TABLE g14_stepup ADD COLUMN session_key TEXT NOT NULL DEFAULT '';",
        )
        .await?;
    }
    Ok(())
}

#[derive(Clone)]
pub struct Store {
    conn: Connection,
    /// 审计留痕写入失败次数。放在库里而不是 [`crate::audit::AuditLog`] 上：
    /// 六个子域各持一个 `AuditLog` 实例，写的是同一张 `g14_audit`，
    /// 所以"掉了多少条留痕"必须是一个进程级总数，而不是六份各自计数。
    audit_write_failures: Arc<AtomicU64>,
}

impl Store {
    /// 打开（必要时创建）adminx 库并跑迁移。迁移是幂等的：`CREATE ... IF NOT EXISTS`。
    pub async fn open(path: &Path) -> Result<Self> {
        crate::ensure_parent(path)?;
        let conn = Connection::open(path)?;
        Self::prepare(conn).await
    }

    /// PostgreSQL 运行时：复用进程共享 PgPool，连接固定到独立 `admin` schema。
    /// 表结构由根迁移 `migrations/0002_admin_native.sql` 建好，不再跑 SQLite
    /// pragma/迁移链。
    pub async fn open_pg(pool: wxlike_sqlstore::PostgresPool) -> Result<Self> {
        let conn = Connection::from_postgres_pool(pool, Some("admin")).await?;
        let persisted_failures: i64 = conn
            .query_row(
                "SELECT failures FROM g14_audit_failures WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .await?;
        Ok(Self {
            conn,
            audit_write_failures: Arc::new(AtomicU64::new(persisted_failures.max(0) as u64)),
        })
    }

    /// 内存库：只给测试用。
    /// 因为 adminx 自己就是这份库的唯一进程；平台库才禁止内存（见 config.rs）。
    pub async fn open_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?).await
    }

    async fn prepare(conn: Connection) -> Result<Self> {
        conn.execute_batch(CONNECTION_PRAGMAS).await?;
        // 先读**既有**版本再决定是否迁移：反过来的话，迁移脚本里的
        // `PRAGMA user_version = 1` 会把"这是个更新的库"这个事实直接抹掉。
        let found: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .await?;
        if found > SCHEMA_VERSION {
            return Err(crate::error::AdminError::bad_input(format!(
                "adminx 库的 schema 版本是 {found}，本进程只认识到 {SCHEMA_VERSION}：\
                 拒绝在更新的库上按旧结构写数据（换新版本二进制再起）"
            )));
        }
        for (version, sql) in MIGRATIONS {
            if found < *version {
                conn.execute_batch(sql).await?;
            }
        }
        // #654 HIGH 7：旧库 g14_stepup 没有 session_key（会话绑定），幂等补列。
        ensure_stepup_session_key(&conn).await?;
        // M-09：失败计数从库里接着数，重启不归零。
        let persisted_failures: i64 = conn
            .query_row(
                "SELECT failures FROM g14_audit_failures WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .await?;
        Ok(Self {
            conn,
            audit_write_failures: Arc::new(AtomicU64::new(persisted_failures.max(0) as u64)),
        })
    }

    /// 取一份连接克隆。连接本身是 owned、`Clone`、`Send + Sync` 的异步端口；
    /// 调用方不再上锁、不再把同步段搬进 blocking 池。
    pub fn conn(&self) -> Connection {
        self.conn.clone()
    }

    /// 记一次留痕写入失败，返回累计值（1-based，日志里直接可读）。
    ///
    /// 持久化是尽力而为——写留痕都失败了，这次 `UPDATE` 也可能失败；那就保留
    /// 内存计数并报错，不能因为"记不上失败次数"把原始错误吞掉。
    pub(crate) async fn note_audit_write_failure(&self, conn: &Connection) -> Result<u64> {
        let seen = self.audit_write_failures.fetch_add(1, Ordering::Relaxed) + 1;
        if let Err(err) = conn
            .execute(
                "UPDATE g14_audit_failures SET failures = ?1, last_at_ms = ?2 WHERE id = 1",
                wxlike_sqlstore::params![seen as i64, wxlike_core::types::now_ms() as i64],
            )
            .await
        {
            tracing::error!(%err, failures = seen, "留痕失败次数没能持久化（内存计数仍然有效）");
        }
        Ok(seen)
    }

    /// 累计留痕写入失败次数。`/api/g14/audit/verify` 与健康面都读它。
    pub fn audit_write_failures(&self) -> u64 {
        self.audit_write_failures.load(Ordering::Relaxed)
    }

    pub async fn user_version(&self) -> Result<i64> {
        if self.conn.is_postgres() {
            return Ok(SCHEMA_VERSION);
        }
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .await?)
    }

    /// 执行回滚脚本。**会丢数据**，只给测试与人工回滚用（生产先快照）。
    pub async fn rollback_all(&self) -> Result<()> {
        self.conn.execute_batch(DOWN_SQL_V5).await?;
        self.conn.execute_batch(DOWN_SQL_V4).await?;
        self.conn.execute_batch(DOWN_SQL_V3).await?;
        self.conn.execute_batch(DOWN_SQL_V2).await?;
        self.conn.execute_batch(DOWN_SQL).await?;
        Ok(())
    }

    /// 库里的表名快照。给 `/health/summary` 与迁移用例核对"该建的都建了"。
    pub async fn tables(&self) -> Result<Vec<String>> {
        let sql = if self.conn.is_postgres() {
            "SELECT tablename FROM pg_tables WHERE schemaname = 'admin' AND tablename LIKE 'g14_%' ORDER BY tablename"
        } else {
            "SELECT name FROM sqlite_master WHERE type='table' AND name LIKE 'g14_%' ORDER BY name"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).await?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migration_is_idempotent_and_brings_every_table() {
        let store = Store::open_memory().await.unwrap();
        let before = store.tables().await.unwrap();
        assert_eq!(store.user_version().await.unwrap(), SCHEMA_VERSION);
        for want in [
            "g14_audit",
            "g14_stepup",
            "g14_case",
            "g14_job",
            "g14_privacy_request",
            "g14_privacy_evidence",
        ] {
            assert!(before.iter().any(|t| t == want), "缺表 {want}");
        }
        // 再跑一遍迁移：不该报错，也不该多出表
        let conn = store.conn();
        for (_, sql) in MIGRATIONS {
            conn.execute_batch(sql).await.unwrap();
        }
        assert_eq!(store.tables().await.unwrap(), before);
    }

    #[tokio::test]
    async fn rollback_removes_only_its_own_tables() {
        let store = Store::open_memory().await.unwrap();
        // 模拟 D3 既有表存在
        store
            .conn()
            .execute_batch("CREATE TABLE admin_oplog (id INTEGER PRIMARY KEY);")
            .await
            .unwrap();
        store.rollback_all().await.unwrap();
        assert!(store.tables().await.unwrap().is_empty());
        assert_eq!(store.user_version().await.unwrap(), 0);
        // 既有表必须还在：回滚不碰别人的对象
        let conn = store.conn();
        let keep: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name='admin_oplog'",
                [],
                |r| r.get(0),
            )
            .await
            .unwrap();
        assert_eq!(keep, 1);
        // 回滚后还能重新迁移（降级-升级往返）
        for (_, sql) in MIGRATIONS {
            conn.execute_batch(sql).await.unwrap();
        }
        assert_eq!(store.user_version().await.unwrap(), SCHEMA_VERSION);
    }

    #[tokio::test]
    async fn audit_is_append_only_at_the_database_level() {
        let store = Store::open_memory().await.unwrap();
        let conn = store.conn();
        conn.execute(
            "INSERT INTO g14_audit (at_ms, actor, role, action, object_kind, object_id, reason, \
             trace, outcome, prev_hash, hash) VALUES (1,'ops','viewer','x','y','z','','t','ok','p','h1')",
            [],
        )
        .await
        .unwrap();
        for sql in ["UPDATE g14_audit SET actor='evil'", "DELETE FROM g14_audit"] {
            let err = conn.execute(sql, []).await.unwrap_err();
            assert!(
                err.to_string().contains("append-only"),
                "{sql} 必须被数据库自己拦下，实际 {err}"
            );
        }
    }

    #[tokio::test]
    async fn an_existing_v2_database_is_upgraded_and_journal_is_removed() {
        // 老库（0001+0002，user_version=2）里还可能有旧 g14_journal 行；
        // 升级到最新 schema 后第 3 套账本表必须消失，不保留双账本。
        let path = std::env::temp_dir().join(format!(
            "wxlike-admin-g14-v2-{}.db",
            wxlike_platform::random_hex(8)
        ));
        {
            let store = Store::open(&path).await.unwrap();
            store
                .conn()
                .execute_batch(&format!(
                    "{UP_SQL}\n{UP_SQL_V2}\n\
                     INSERT INTO g14_journal (id, entry_no, line_no, account, direction, amount_cents, memo, \
                     source, created_by, created_at) VALUES ('j1','E1',1,'acct','debit',100,'m','manual','ops',1);\n\
                     PRAGMA user_version = 2;"
                ))
                .await
                .unwrap();
        }
        let store = Store::open(&path).await.unwrap();
        assert_eq!(store.user_version().await.unwrap(), SCHEMA_VERSION);
        assert!(
            !store
                .tables()
                .await
                .unwrap()
                .iter()
                .any(|t| t == "g14_journal"),
            "升级后 g14_journal 必须被删除"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn audit_write_failures_survive_a_restart() {
        // M-09：失败计数落库，重启接着数；内存里与库里必须是同一个数。
        let path = std::env::temp_dir().join(format!(
            "wxlike-admin-m09-{}.db",
            wxlike_platform::random_hex(8)
        ));
        {
            let store = Store::open(&path).await.unwrap();
            assert_eq!(
                store.note_audit_write_failure(&store.conn()).await.unwrap(),
                1
            );
            assert_eq!(
                store.note_audit_write_failure(&store.conn()).await.unwrap(),
                2
            );
            assert_eq!(store.audit_write_failures(), 2);
        }
        let store = Store::open(&path).await.unwrap();
        assert_eq!(
            store.audit_write_failures(),
            2,
            "重启不许把已经发生的缺口归零"
        );
        let persisted: i64 = store
            .conn()
            .query_row(
                "SELECT failures FROM g14_audit_failures WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .await
            .unwrap();
        assert_eq!(persisted, 2);
    }

    #[tokio::test]
    async fn newer_schema_is_refused_instead_of_guessed() {
        let path = std::env::temp_dir().join(format!(
            "wxlike-admin-g14-{}.db",
            wxlike_platform::random_hex(8)
        ));
        {
            let store = Store::open(&path).await.unwrap();
            store
                .conn()
                .execute_batch("PRAGMA user_version = 9;")
                .await
                .unwrap();
        }
        let err = match Store::open(&path).await {
            Ok(_) => panic!("更新的 schema 必须被拒"),
            Err(err) => err,
        };
        assert!(err.to_string().contains("schema 版本"), "{err}");
        let _ = std::fs::remove_file(&path);
    }
}
