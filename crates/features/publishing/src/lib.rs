//! 发布域（G14 审核队列 / 小程序发行 / 服务卡片配置）的自有持久化与公开 API。
//!
//! #683 R2：这些表原先在 `admin.g14_*`，由 admin 直接 CRUD，既与发布链路脱节
//! 又形成第二套事实。本 crate 把表迁到独立 `publishing` schema（SQLite 测试
//! 走内存/文件库），admin 只通过这里的方法读写。
//!
//! 与运行时目录的同步边界：`/api/miniapps` 与 `/api/services` 的目录存储
//! 目前仍是 server 侧 JSON/内存（#684 3B-3 迁 PG），因此本 crate 的发行/服务
//! 配置是控制面事实；运行时同步作为显式 blocking 项跟踪（#683/#684），
//! 不伪造已完成，也不再用 503 fixture 作为验收。

use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use wxlike_sqlstore::{params, Connection, Row};

pub type Result<T> = std::result::Result<T, wxlike_sqlstore::Error>;

/// 命令台账投影行：(kind/subject_kind, actor, subject_id/app_id, version/state, idem)。
pub type CommandRow = (String, String, String, String, String);

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS review_item (
    id           TEXT PRIMARY KEY,
    kind         TEXT NOT NULL,
    subject_id   TEXT NOT NULL,
    version      TEXT NOT NULL,
    rule_version TEXT NOT NULL,
    state        TEXT NOT NULL,
    submitted_by TEXT NOT NULL DEFAULT '',
    decided_by   TEXT,
    reason       TEXT NOT NULL DEFAULT '',
    created_at   BIGINT NOT NULL,
    decided_at   BIGINT,
    idem         TEXT NOT NULL UNIQUE
);
CREATE INDEX IF NOT EXISTS idx_review_state ON review_item(kind, state, created_at);
CREATE TABLE IF NOT EXISTS service_config (
    service_id TEXT PRIMARY KEY,
    title      TEXT NOT NULL,
    category   TEXT NOT NULL,
    regions    TEXT NOT NULL DEFAULT '[]',
    enabled    INTEGER NOT NULL DEFAULT 0,
    key_ref    TEXT NOT NULL DEFAULT '',
    version    BIGINT NOT NULL DEFAULT 1,
    updated_at BIGINT NOT NULL,
    updated_by TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS mini_release (
    id           TEXT PRIMARY KEY,
    app_id       TEXT NOT NULL,
    version      TEXT NOT NULL,
    state        TEXT NOT NULL,
    signed_by    TEXT,
    published_by TEXT,
    signature    TEXT,
    idem         TEXT NOT NULL UNIQUE,
    created_at   BIGINT NOT NULL,
    updated_at   BIGINT NOT NULL,
    UNIQUE(app_id, version)
);
CREATE TABLE IF NOT EXISTS visibility_command (
    idem           TEXT PRIMARY KEY,
    actor          TEXT NOT NULL,
    subject_kind   TEXT NOT NULL,
    subject_id     TEXT NOT NULL,
    state          TEXT NOT NULL,
    note           TEXT NOT NULL DEFAULT '',
    reference      TEXT NOT NULL,
    created_at     BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS release_command (
    idem       TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    actor      TEXT NOT NULL,
    app_id     TEXT NOT NULL,
    version    TEXT NOT NULL,
    reference  TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
"#;

/// 发布域存储句柄。PostgreSQL 下连接固定在 `publishing` schema。
pub struct PublishingDomain {
    conn: Mutex<Connection>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReviewItem {
    pub id: String,
    pub kind: String,
    pub subject_id: String,
    pub version: String,
    pub rule_version: String,
    pub state: String,
    pub submitted_by: String,
    pub decided_by: Option<String>,
    pub reason: String,
    pub created_at: i64,
    pub decided_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReleaseRecord {
    pub id: String,
    pub app_id: String,
    pub version: String,
    pub state: String,
    pub signed_by: Option<String>,
    pub published_by: Option<String>,
    pub signature_digest: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 服务配置写入参数（避免长参数列表）。
pub struct ServiceConfigInput<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub category: &'a str,
    pub regions: &'a str,
    pub enabled: bool,
    pub key_ref: &'a str,
    pub version: i64,
    pub at: i64,
    pub actor: &'a str,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ServiceRecord {
    pub service_id: String,
    pub title: String,
    pub category: String,
    pub regions: String,
    pub enabled: bool,
    pub key_ref: String,
    pub version: i64,
    pub updated_at: i64,
    pub updated_by: String,
}

impl PublishingDomain {
    /// 生产 PG：复用平台 PostgresPool，连接固定在 `publishing` schema。
    pub fn open_pg(pool: wxlike_platform::storage::PostgresPool) -> Result<Self> {
        let conn = Connection::from_postgres_pool(pool, Some("publishing"))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// 测试/本地：内存 SQLite 发布域（仍执行同一套域 API 与表约束）。
    #[cfg(feature = "sqlite-tests")]
    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    #[cfg(not(feature = "sqlite-tests"))]
    pub fn in_memory() -> Result<Self> {
        Err(wxlike_sqlstore::Error::Sqlite(
            "sqlite-tests feature disabled".into(),
        ))
    }

    #[cfg(feature = "sqlite-tests")]
    pub fn open_sqlite(path: &std::path::Path) -> Result<Self> {
        let conn = Connection::open_sqlite(path)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // -- 审核队列 -----------------------------------------------------------

    pub fn item_by_idem(&self, idem: &str) -> Result<Option<ReviewItem>> {
        let conn = self.lock();
        Ok(conn.query_row(
            "SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM review_item WHERE idem=?1",
            [idem], row_item,
        ).ok())
    }

    pub fn insert_item(&self, item: &ReviewItem, idem: &str) -> Result<()> {
        self.lock().execute(
            "INSERT INTO review_item (id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at,idem) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![item.id, item.kind, item.subject_id, item.version, item.rule_version, item.state, item.submitted_by, item.decided_by, item.reason, item.created_at, item.decided_at, idem],
        )?;
        Ok(())
    }

    pub fn items(
        &self,
        kind: Option<&str>,
        state: Option<&str>,
        limit: usize,
        offset: i64,
    ) -> Result<(i64, Vec<ReviewItem>)> {
        let conn = self.lock();
        let total: i64 = conn.query_row(
            "SELECT COUNT(*) FROM review_item WHERE (?1 IS NULL OR kind=?1) AND (?2 IS NULL OR state=?2)",
            params![kind, state], |r| r.get(0),
        )?;
        let mut stmt = conn.prepare(
            "SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM review_item WHERE (?1 IS NULL OR kind=?1) AND (?2 IS NULL OR state=?2) ORDER BY created_at ASC LIMIT ?3 OFFSET ?4",
        )?;
        let rows = stmt
            .query_map(params![kind, state, limit as i64, offset], row_item)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok((total, rows))
    }

    pub fn item(&self, id: &str) -> Result<Option<ReviewItem>> {
        Ok(self.lock().query_row(
            "SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM review_item WHERE id=?1",
            [id], row_item,
        ).ok())
    }

    pub fn decide_item(
        &self,
        id: &str,
        from_state: &str,
        to_state: &str,
        actor: &str,
        reason: &str,
        at: i64,
    ) -> Result<bool> {
        let n = self.lock().execute(
            "UPDATE review_item SET state=?2,decided_by=?3,reason=?4,decided_at=?5 WHERE id=?1 AND state=?6",
            params![id, to_state, actor, reason, at, from_state],
        )?;
        Ok(n == 1)
    }

    // -- 小程序发行 ---------------------------------------------------------

    pub fn release_by_idem(&self, idem: &str) -> Result<Option<ReleaseRecord>> {
        Ok(self.lock().query_row(
            "SELECT id,app_id,version,state,signed_by,published_by,signature,created_at,updated_at FROM mini_release WHERE idem=?1",
            [idem], row_release,
        ).ok())
    }

    pub fn release_by_version(&self, app_id: &str, version: &str) -> Result<Option<ReleaseRecord>> {
        Ok(self.lock().query_row(
            "SELECT id,app_id,version,state,signed_by,published_by,signature,created_at,updated_at FROM mini_release WHERE app_id=?1 AND version=?2",
            params![app_id, version], row_release,
        ).ok())
    }

    pub fn insert_release(&self, r: &ReleaseRecord, idem: &str) -> Result<()> {
        self.lock().execute(
            "INSERT INTO mini_release (id,app_id,version,state,signed_by,published_by,signature,idem,created_at,updated_at) VALUES (?1,?2,?3,?4,NULL,NULL,NULL,?5,?6,?7)",
            params![r.id, r.app_id, r.version, r.state, idem, r.created_at, r.updated_at],
        )?;
        Ok(())
    }

    pub fn release(&self, id: &str) -> Result<Option<ReleaseRecord>> {
        Ok(self.lock().query_row(
            "SELECT id,app_id,version,state,signed_by,published_by,signature,created_at,updated_at FROM mini_release WHERE id=?1",
            [id], row_release,
        ).ok())
    }

    pub fn releases(&self, app_id: Option<&str>) -> Result<Vec<ReleaseRecord>> {
        let conn = self.lock();
        let sql = "SELECT id,app_id,version,state,signed_by,published_by,signature,created_at,updated_at FROM mini_release WHERE (?1 IS NULL OR app_id=?1) ORDER BY created_at DESC";
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map([app_id], row_release)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn signature_of(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .lock()
            .query_row(
                "SELECT signature FROM mini_release WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .unwrap_or(None))
    }

    pub fn transition_release(&self, id: &str, from: &str, to: &str, at: i64) -> Result<bool> {
        let n = self.lock().execute(
            "UPDATE mini_release SET state=?2,updated_at=?3 WHERE id=?1 AND state=?4",
            params![id, to, at, from],
        )?;
        Ok(n == 1)
    }

    pub fn finish_sign(&self, id: &str, actor: &str, signature: &str, at: i64) -> Result<bool> {
        let n = self.lock().execute(
            "UPDATE mini_release SET state='signed',signed_by=?2,signature=?3,updated_at=?4 WHERE id=?1 AND state='signing'",
            params![id, actor, signature, at],
        )?;
        Ok(n == 1)
    }

    pub fn finish_publish(&self, id: &str, actor: &str, at: i64) -> Result<bool> {
        let n = self.lock().execute(
            "UPDATE mini_release SET state='published',published_by=?2,updated_at=?3 WHERE id=?1 AND state='publishing'",
            params![id, actor, at],
        )?;
        Ok(n == 1)
    }

    pub fn finish_revoke(&self, id: &str, at: i64) -> Result<bool> {
        let n = self.lock().execute(
            "UPDATE mini_release SET state='revoked',updated_at=?2 WHERE id=?1 AND state='revoking'",
            params![id, at],
        )?;
        Ok(n == 1)
    }

    // -- 服务卡片 -----------------------------------------------------------

    pub fn services(&self) -> Result<Vec<ServiceRecord>> {
        let conn = self.lock();
        let mut stmt = conn.prepare("SELECT service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by FROM service_config ORDER BY category,title")?;
        let rows = stmt
            .query_map([], row_service)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn service(&self, id: &str) -> Result<Option<ServiceRecord>> {
        Ok(self.lock().query_row(
            "SELECT service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by FROM service_config WHERE service_id=?1",
            [id], row_service,
        ).ok())
    }

    pub fn upsert_service(&self, input: &ServiceConfigInput<'_>) -> Result<()> {
        self.lock().execute(
            "INSERT INTO service_config (service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(service_id) DO UPDATE SET title=excluded.title,category=excluded.category,regions=excluded.regions,enabled=excluded.enabled,key_ref=excluded.key_ref,version=excluded.version,updated_at=excluded.updated_at,updated_by=excluded.updated_by",
            params![input.id, input.title, input.category, input.regions, i64::from(input.enabled), input.key_ref, input.version, input.at, input.actor],
        )?;
        Ok(())
    }

    // -- 发布域命令台账（ContentPort 的真实落点）----------------------------

    /// 记录内容可见性命令；同 idem 重放返回同一回执，不重复写。
    pub fn set_visibility(
        &self,
        actor: &str,
        subject_kind: &str,
        subject_id: &str,
        state: &str,
        note: &str,
        idem: &str,
        at: i64,
    ) -> Result<String> {
        let conn = self.lock();
        if let Ok(reference) = conn.query_row(
            "SELECT reference FROM visibility_command WHERE idem=?1",
            [idem],
            |r| r.get::<_, String>(0),
        ) {
            return Ok(reference);
        }
        let reference = format!("visibility:{subject_kind}:{subject_id}:{state}");
        conn.execute(
            "INSERT INTO visibility_command (idem,actor,subject_kind,subject_id,state,note,reference,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![idem, actor, subject_kind, subject_id, state, note, reference, at],
        )?;
        Ok(reference)
    }

    pub fn visibility_commands(&self) -> Result<Vec<CommandRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare("SELECT subject_kind,subject_id,state,note,idem FROM visibility_command ORDER BY created_at,idem")?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn release_commands(&self) -> Result<Vec<CommandRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT kind,actor,app_id,version,idem FROM release_command ORDER BY created_at,idem",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 记录发行命令（sign/publish/revoke）；真实运行时目录同步见 #684 3B-3。
    pub fn release_command(
        &self,
        kind: &str,
        actor: &str,
        app_id: &str,
        version: &str,
        idem: &str,
        at: i64,
    ) -> Result<String> {
        let conn = self.lock();
        if let Ok(reference) = conn.query_row(
            "SELECT reference FROM release_command WHERE idem=?1",
            [idem],
            |r| r.get::<_, String>(0),
        ) {
            return Ok(reference);
        }
        let reference = match kind {
            "sign" => format!("sig:{}:{}", app_id, version),
            "publish" => format!("published:{}:{}", app_id, version),
            _ => format!("revoked:{}:{}", app_id, version),
        };
        conn.execute(
            "INSERT INTO release_command (idem,kind,actor,app_id,version,reference,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![idem, kind, actor, app_id, version, reference, at],
        )?;
        Ok(reference)
    }
}

fn row_item(r: &Row) -> std::result::Result<ReviewItem, wxlike_sqlstore::Error> {
    Ok(ReviewItem {
        id: r.get(0)?,
        kind: r.get(1)?,
        subject_id: r.get(2)?,
        version: r.get(3)?,
        rule_version: r.get(4)?,
        state: r.get(5)?,
        submitted_by: r.get(6)?,
        decided_by: r.get(7)?,
        reason: r.get(8)?,
        created_at: r.get(9)?,
        decided_at: r.get(10)?,
    })
}
fn row_release(r: &Row) -> std::result::Result<ReleaseRecord, wxlike_sqlstore::Error> {
    let signature: Option<String> = r.get(6)?;
    let digest = signature
        .map(|s| {
            // 与 admin 原行为保持一致：只回摘要，不把整串签名放进列表。
            let mut h = 0xcbf29ce484222325u64;
            for b in s.as_bytes() {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x100000001b3);
            }
            format!("{h:016x}")
        })
        .unwrap_or_default();
    Ok(ReleaseRecord {
        id: r.get(0)?,
        app_id: r.get(1)?,
        version: r.get(2)?,
        state: r.get(3)?,
        signed_by: r.get(4)?,
        published_by: r.get(5)?,
        signature_digest: digest,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}
fn row_service(r: &Row) -> std::result::Result<ServiceRecord, wxlike_sqlstore::Error> {
    Ok(ServiceRecord {
        service_id: r.get(0)?,
        title: r.get(1)?,
        category: r.get(2)?,
        regions: r.get(3)?,
        enabled: r.get::<_, i64>(4)? != 0,
        key_ref: r.get(5)?,
        version: r.get(6)?,
        updated_at: r.get(7)?,
        updated_by: r.get(8)?,
    })
}
