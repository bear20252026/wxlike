//! `wxlike-publishing` — G14 内容/小程序/服务发布域（#683 R2 返工）。
//!
//! 原生 async 仓储：生产 PostgreSQL 直接复用共享 `sqlx::PgPool`（所有 SQL 显式
//! 限定 `publishing` schema，不修改连接 search_path、不 `block_on`、不建独立
//! runtime）；SQLite 仅 `sqlite-tests` feature 用于单测/本地镜像同一套 API。
//! 控制面事实（审核、发行、服务配置）与运行时投影（`runtime_visibility`）
//! 在同一域内原子写入，`/api/miniapps`、`/api/services` 读取本域真实结果。

use std::fmt;

use serde::{Deserialize, Serialize};
use sqlx::{Database, Decode, PgPool, Row, Type};

#[cfg(feature = "sqlite-tests")]
use sqlx::SqlitePool;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    BadInput(String),
    Db(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadInput(m) => write!(f, "{m}"),
            Self::Db(m) => write!(f, "publishing database failure: {m}"),
        }
    }
}

impl std::error::Error for Error {}

fn db_err(e: sqlx::Error) -> Error {
    Error::Db(e.to_string())
}

/// 命令台账投影行：(kind/subject_kind, actor, subject_id/app_id, version/state, idem)。
pub type CommandRow = (String, String, String, String, String);

#[cfg(feature = "sqlite-tests")]
const SQLITE_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS review_item (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    version TEXT NOT NULL,
    rule_version TEXT NOT NULL,
    state TEXT NOT NULL,
    submitted_by TEXT NOT NULL DEFAULT '',
    decided_by TEXT,
    reason TEXT NOT NULL DEFAULT '',
    created_at BIGINT NOT NULL,
    decided_at BIGINT,
    idem TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS service_config (
    service_id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    category TEXT NOT NULL,
    regions TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 0,
    key_ref TEXT NOT NULL DEFAULT '',
    version BIGINT NOT NULL DEFAULT 1,
    updated_at BIGINT NOT NULL,
    updated_by TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS mini_release (
    id TEXT PRIMARY KEY,
    app_id TEXT NOT NULL,
    version TEXT NOT NULL,
    state TEXT NOT NULL,
    signed_by TEXT,
    published_by TEXT,
    signature TEXT,
    manifest_digest TEXT NOT NULL DEFAULT '',
    package_url TEXT NOT NULL DEFAULT '',
    idem TEXT NOT NULL UNIQUE,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    UNIQUE(app_id, version)
);
CREATE TABLE IF NOT EXISTS mini_app (
    app_id TEXT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT '',
    icon TEXT,
    description TEXT,
    origins TEXT NOT NULL DEFAULT '[]',
    updated_by TEXT NOT NULL DEFAULT '',
    updated_at BIGINT NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS visibility_command (
    idem TEXT PRIMARY KEY,
    actor TEXT NOT NULL,
    subject_kind TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    state TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    reference TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS release_command (
    idem TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    actor TEXT NOT NULL,
    app_id TEXT NOT NULL,
    version TEXT NOT NULL,
    reference TEXT NOT NULL,
    created_at BIGINT NOT NULL
);
CREATE TABLE IF NOT EXISTS runtime_visibility (
    subject_kind TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    state TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    idem TEXT NOT NULL,
    updated_at BIGINT NOT NULL,
    updated_by TEXT NOT NULL,
    PRIMARY KEY (subject_kind, subject_id)
);
"#;

pub struct PublishingDomain {
    db: Db,
    #[cfg(feature = "sqlite-tests")]
    sqlite_schema: tokio::sync::OnceCell<()>,
}

enum Db {
    Pg(PgPool),
    #[cfg(feature = "sqlite-tests")]
    Sqlite(SqlitePool),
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
    /// 发行方声明的真实包摘要与下载地址；域不伪造，空串表示未提供。
    pub manifest_digest: String,
    pub package_url: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 小程序目录元数据（真实名称/图标/描述/origins，由管理面登记）。
#[derive(Clone, Debug, Serialize)]
pub struct MiniAppRecord {
    pub app_id: String,
    pub name: String,
    pub icon: Option<String>,
    pub description: Option<String>,
    pub origins: Vec<String>,
    pub updated_by: String,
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

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeMiniRelease {
    pub version: String,
    pub manifest_digest: String,
    pub signature: String,
    pub package_url: String,
    pub released_at: i64,
    pub revoked: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeMiniApp {
    pub app_id: String,
    pub name: String,
    pub icon: Option<String>,
    pub description: Option<String>,
    pub origins: Vec<String>,
    pub releases: Vec<RuntimeMiniRelease>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuntimeService {
    pub service_id: String,
    pub title: String,
    pub category: String,
    pub regions: String,
    pub version: i64,
}

fn normalize_runtime_kind(kind: &str) -> &str {
    match kind {
        "mini" | "miniapp" | "app" => "miniapp",
        "service" => "service",
        other => other,
    }
}

fn row_item<R: Row>(r: &R) -> Result<ReviewItem>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
    for<'r> Option<String>: Decode<'r, R::Database> + Type<R::Database>,
    for<'r> i64: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
{
    Ok(ReviewItem {
        id: r.try_get("id").map_err(db_err)?,
        kind: r.try_get("kind").map_err(db_err)?,
        subject_id: r.try_get("subject_id").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        rule_version: r.try_get("rule_version").map_err(db_err)?,
        state: r.try_get("state").map_err(db_err)?,
        submitted_by: r.try_get("submitted_by").map_err(db_err)?,
        decided_by: r.try_get("decided_by").map_err(db_err)?,
        reason: r.try_get("reason").map_err(db_err)?,
        created_at: r.try_get("created_at").map_err(db_err)?,
        decided_at: r.try_get("decided_at").map_err(db_err)?,
    })
}

impl PublishingDomain {
    /// 生产 PG：复用平台共享 `sqlx::PgPool`；SQL 显式限定 `publishing` schema。
    pub fn open_pg(pool: PgPool) -> Self {
        Self {
            db: Db::Pg(pool),
            #[cfg(feature = "sqlite-tests")]
            sqlite_schema: tokio::sync::OnceCell::new(),
        }
    }

    /// 仅 `sqlite-tests` feature：内存 SQLite async 池，第一次访问时建表。
    #[cfg(feature = "sqlite-tests")]
    pub fn in_memory() -> Result<Self> {
        use sqlx::sqlite::SqliteConnectOptions;
        let opts = SqliteConnectOptions::new()
            .filename(":memory:")
            .create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_lazy_with(opts);
        Ok(Self {
            db: Db::Sqlite(pool),
            sqlite_schema: tokio::sync::OnceCell::new(),
        })
    }

    #[cfg(not(feature = "sqlite-tests"))]
    pub fn in_memory() -> Result<Self> {
        Err(Error::BadInput(
            "wxlike-publishing sqlite-tests feature is required for in-memory domain".into(),
        ))
    }

    #[cfg(feature = "sqlite-tests")]
    async fn ensure_sqlite(&self) -> Result<()> {
        let Db::Sqlite(pool) = &self.db else {
            return Ok(());
        };
        self.sqlite_schema
            .get_or_try_init(|| async {
                sqlx::raw_sql(SQLITE_SCHEMA)
                    .execute(pool)
                    .await
                    .map_err(db_err)?;
                Ok::<(), Error>(())
            })
            .await?;
        Ok(())
    }

    // -- 审核队列 -----------------------------------------------------------

    pub async fn item_by_idem(&self, idem: &str) -> Result<Option<ReviewItem>> {
        match &self.db {
            Db::Pg(pool) => {
                let row = sqlx::query("SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM publishing.review_item WHERE idem=$1")
                    .bind(idem).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_item).transpose()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let row = sqlx::query("SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM review_item WHERE idem=?1")
                    .bind(idem).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_item).transpose()
            }
        }
    }

    pub async fn insert_item(&self, item: &ReviewItem, idem: &str) -> Result<()> {
        match &self.db {
            Db::Pg(pool) => {
                sqlx::query("INSERT INTO publishing.review_item (id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at,idem) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
                    .bind(&item.id).bind(&item.kind).bind(&item.subject_id).bind(&item.version).bind(&item.rule_version).bind(&item.state).bind(&item.submitted_by).bind(&item.decided_by).bind(&item.reason).bind(item.created_at).bind(item.decided_at).bind(idem)
                    .execute(pool).await.map_err(db_err)?;
                Ok(())
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                sqlx::query("INSERT INTO review_item (id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at,idem) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)")
                    .bind(&item.id).bind(&item.kind).bind(&item.subject_id).bind(&item.version).bind(&item.rule_version).bind(&item.state).bind(&item.submitted_by).bind(&item.decided_by).bind(&item.reason).bind(item.created_at).bind(item.decided_at).bind(idem)
                    .execute(pool).await.map_err(db_err)?;
                Ok(())
            }
        }
    }

    pub async fn items(
        &self,
        kind: Option<&str>,
        state: Option<&str>,
        limit: usize,
        offset: i64,
    ) -> Result<(i64, Vec<ReviewItem>)> {
        match &self.db {
            Db::Pg(pool) => {
                let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM publishing.review_item WHERE ($1::text IS NULL OR kind=$1) AND ($2::text IS NULL OR state=$2)")
                    .bind(kind).bind(state).fetch_one(pool).await.map_err(db_err)?;
                let rows = sqlx::query("SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM publishing.review_item WHERE ($1::text IS NULL OR kind=$1) AND ($2::text IS NULL OR state=$2) ORDER BY created_at ASC LIMIT $3 OFFSET $4")
                    .bind(kind).bind(state).bind(limit as i64).bind(offset).fetch_all(pool).await.map_err(db_err)?;
                Ok((
                    total,
                    rows.iter().map(row_item).collect::<Result<Vec<_>>>()?,
                ))
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM review_item WHERE (?1 IS NULL OR kind=?1) AND (?2 IS NULL OR state=?2)")
                    .bind(kind).bind(state).fetch_one(pool).await.map_err(db_err)?;
                let rows = sqlx::query("SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM review_item WHERE (?1 IS NULL OR kind=?1) AND (?2 IS NULL OR state=?2) ORDER BY created_at ASC LIMIT ?3 OFFSET ?4")
                    .bind(kind).bind(state).bind(limit as i64).bind(offset).fetch_all(pool).await.map_err(db_err)?;
                Ok((
                    total,
                    rows.iter().map(row_item).collect::<Result<Vec<_>>>()?,
                ))
            }
        }
    }

    pub async fn item(&self, id: &str) -> Result<Option<ReviewItem>> {
        match &self.db {
            Db::Pg(pool) => {
                let row = sqlx::query("SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM publishing.review_item WHERE id=$1")
                    .bind(id).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_item).transpose()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let row = sqlx::query("SELECT id,kind,subject_id,version,rule_version,state,submitted_by,decided_by,reason,created_at,decided_at FROM review_item WHERE id=?1")
                    .bind(id).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_item).transpose()
            }
        }
    }

    pub async fn decide_item(
        &self,
        id: &str,
        from_state: &str,
        to_state: &str,
        actor: &str,
        reason: &str,
        at: i64,
    ) -> Result<bool> {
        match &self.db {
            Db::Pg(pool) => {
                let n = sqlx::query("UPDATE publishing.review_item SET state=$2,decided_by=$3,reason=$4,decided_at=$5 WHERE id=$1 AND state=$6")
                    .bind(id).bind(to_state).bind(actor).bind(reason).bind(at).bind(from_state)
                    .execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let n = sqlx::query("UPDATE review_item SET state=?2,decided_by=?3,reason=?4,decided_at=?5 WHERE id=?1 AND state=?6")
                    .bind(id).bind(to_state).bind(actor).bind(reason).bind(at).bind(from_state)
                    .execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
        }
    }

    // -- 小程序发行 ---------------------------------------------------------

    pub async fn release_by_idem(&self, idem: &str) -> Result<Option<ReleaseRecord>> {
        match &self.db {
            Db::Pg(pool) => {
                let row = sqlx::query("SELECT id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,created_at,updated_at FROM publishing.mini_release WHERE idem=$1")
                    .bind(idem).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_release).transpose()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let row = sqlx::query("SELECT id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,created_at,updated_at FROM mini_release WHERE idem=?1")
                    .bind(idem).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_release).transpose()
            }
        }
    }

    pub async fn release_by_version(
        &self,
        app_id: &str,
        version: &str,
    ) -> Result<Option<ReleaseRecord>> {
        match &self.db {
            Db::Pg(pool) => {
                let row = sqlx::query("SELECT id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,created_at,updated_at FROM publishing.mini_release WHERE app_id=$1 AND version=$2")
                    .bind(app_id).bind(version).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_release).transpose()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let row = sqlx::query("SELECT id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,created_at,updated_at FROM mini_release WHERE app_id=?1 AND version=?2")
                    .bind(app_id).bind(version).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_release).transpose()
            }
        }
    }

    pub async fn insert_release(&self, r: &ReleaseRecord, idem: &str) -> Result<()> {
        match &self.db {
            Db::Pg(pool) => {
                sqlx::query("INSERT INTO publishing.mini_release (id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,idem,created_at,updated_at) VALUES ($1,$2,$3,$4,NULL,NULL,NULL,$5,$6,$7,$8,$9)")
                    .bind(&r.id).bind(&r.app_id).bind(&r.version).bind(&r.state).bind(&r.manifest_digest).bind(&r.package_url).bind(idem).bind(r.created_at).bind(r.updated_at)
                    .execute(pool).await.map_err(db_err)?;
                Ok(())
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                sqlx::query("INSERT INTO mini_release (id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,idem,created_at,updated_at) VALUES (?1,?2,?3,?4,NULL,NULL,NULL,?5,?6,?7,?8,?9)")
                    .bind(&r.id).bind(&r.app_id).bind(&r.version).bind(&r.state).bind(&r.manifest_digest).bind(&r.package_url).bind(idem).bind(r.created_at).bind(r.updated_at)
                    .execute(pool).await.map_err(db_err)?;
                Ok(())
            }
        }
    }

    pub async fn release(&self, id: &str) -> Result<Option<ReleaseRecord>> {
        match &self.db {
            Db::Pg(pool) => {
                let row = sqlx::query("SELECT id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,created_at,updated_at FROM publishing.mini_release WHERE id=$1")
                    .bind(id).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_release).transpose()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let row = sqlx::query("SELECT id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,created_at,updated_at FROM mini_release WHERE id=?1")
                    .bind(id).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_release).transpose()
            }
        }
    }

    pub async fn releases(&self, app_id: Option<&str>) -> Result<Vec<ReleaseRecord>> {
        match &self.db {
            Db::Pg(pool) => {
                let rows = sqlx::query("SELECT id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,created_at,updated_at FROM publishing.mini_release WHERE ($1::text IS NULL OR app_id=$1) ORDER BY created_at DESC")
                    .bind(app_id).fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(row_release).collect()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let rows = sqlx::query("SELECT id,app_id,version,state,signed_by,published_by,signature,manifest_digest,package_url,created_at,updated_at FROM mini_release WHERE (?1 IS NULL OR app_id=?1) ORDER BY created_at DESC")
                    .bind(app_id).fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(row_release).collect()
            }
        }
    }

    pub async fn signature_of(&self, id: &str) -> Result<Option<String>> {
        let release = self.release(id).await?;
        Ok(release.and_then(|r| {
            if r.signature_digest.is_empty() {
                None
            } else {
                Some(r.signature_digest)
            }
        }))
    }

    pub async fn transition_release(
        &self,
        id: &str,
        from: &str,
        to: &str,
        at: i64,
    ) -> Result<bool> {
        match &self.db {
            Db::Pg(pool) => {
                let n = sqlx::query("UPDATE publishing.mini_release SET state=$2,updated_at=$3 WHERE id=$1 AND state=$4")
                    .bind(id).bind(to).bind(at).bind(from).execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let n = sqlx::query(
                    "UPDATE mini_release SET state=?2,updated_at=?3 WHERE id=?1 AND state=?4",
                )
                .bind(id)
                .bind(to)
                .bind(at)
                .bind(from)
                .execute(pool)
                .await
                .map_err(db_err)?
                .rows_affected();
                Ok(n == 1)
            }
        }
    }

    pub async fn finish_sign(
        &self,
        id: &str,
        actor: &str,
        signature: &str,
        at: i64,
    ) -> Result<bool> {
        match &self.db {
            Db::Pg(pool) => {
                let n = sqlx::query("UPDATE publishing.mini_release SET state='signed',signed_by=$2,signature=$3,updated_at=$4 WHERE id=$1 AND state='signing'")
                    .bind(id).bind(actor).bind(signature).bind(at).execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let n = sqlx::query("UPDATE mini_release SET state='signed',signed_by=?2,signature=?3,updated_at=?4 WHERE id=?1 AND state='signing'")
                    .bind(id).bind(actor).bind(signature).bind(at).execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
        }
    }

    pub async fn finish_publish(&self, id: &str, actor: &str, at: i64) -> Result<bool> {
        match &self.db {
            Db::Pg(pool) => {
                let n = sqlx::query("UPDATE publishing.mini_release SET state='published',published_by=$2,updated_at=$3 WHERE id=$1 AND state='publishing'")
                    .bind(id).bind(actor).bind(at).execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let n = sqlx::query("UPDATE mini_release SET state='published',published_by=?2,updated_at=?3 WHERE id=?1 AND state='publishing'")
                    .bind(id).bind(actor).bind(at).execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
        }
    }

    pub async fn finish_revoke(&self, id: &str, at: i64) -> Result<bool> {
        match &self.db {
            Db::Pg(pool) => {
                let n = sqlx::query("UPDATE publishing.mini_release SET state='revoked',updated_at=$2 WHERE id=$1 AND state='revoking'")
                    .bind(id).bind(at).execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let n = sqlx::query("UPDATE mini_release SET state='revoked',updated_at=?2 WHERE id=?1 AND state='revoking'")
                    .bind(id).bind(at).execute(pool).await.map_err(db_err)?.rows_affected();
                Ok(n == 1)
            }
        }
    }

    // -- 服务配置 -----------------------------------------------------------

    pub async fn services(&self) -> Result<Vec<ServiceRecord>> {
        match &self.db {
            Db::Pg(pool) => {
                let rows = sqlx::query("SELECT service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by FROM publishing.service_config ORDER BY category,title")
                    .fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(row_service).collect()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let rows = sqlx::query("SELECT service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by FROM service_config ORDER BY category,title")
                    .fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(row_service).collect()
            }
        }
    }

    pub async fn service(&self, id: &str) -> Result<Option<ServiceRecord>> {
        match &self.db {
            Db::Pg(pool) => {
                let row = sqlx::query("SELECT service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by FROM publishing.service_config WHERE service_id=$1")
                    .bind(id).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_service).transpose()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let row = sqlx::query("SELECT service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by FROM service_config WHERE service_id=?1")
                    .bind(id).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(row_service).transpose()
            }
        }
    }

    pub async fn upsert_service(&self, input: &ServiceConfigInput<'_>) -> Result<()> {
        match &self.db {
            Db::Pg(pool) => {
                sqlx::query("INSERT INTO publishing.service_config (service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(service_id) DO UPDATE SET title=excluded.title,category=excluded.category,regions=excluded.regions,enabled=excluded.enabled,key_ref=excluded.key_ref,version=excluded.version,updated_at=excluded.updated_at,updated_by=excluded.updated_by")
                    .bind(input.id).bind(input.title).bind(input.category).bind(input.regions).bind(i32::from(input.enabled)).bind(input.key_ref).bind(input.version).bind(input.at).bind(input.actor)
                    .execute(pool).await.map_err(db_err)?;
                Ok(())
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                sqlx::query("INSERT INTO service_config (service_id,title,category,regions,enabled,key_ref,version,updated_at,updated_by) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(service_id) DO UPDATE SET title=excluded.title,category=excluded.category,regions=excluded.regions,enabled=excluded.enabled,key_ref=excluded.key_ref,version=excluded.version,updated_at=excluded.updated_at,updated_by=excluded.updated_by")
                    .bind(input.id).bind(input.title).bind(input.category).bind(input.regions).bind(i32::from(input.enabled)).bind(input.key_ref).bind(input.version).bind(input.at).bind(input.actor)
                    .execute(pool).await.map_err(db_err)?;
                Ok(())
            }
        }
    }

    // -- 发布域命令台账 + 运行时投影 ----------------------------------------

    pub async fn set_visibility(
        &self,
        actor: &str,
        subject_kind: &str,
        subject_id: &str,
        state: &str,
        note: &str,
        idem: &str,
        at: i64,
    ) -> Result<String> {
        let kind = normalize_runtime_kind(subject_kind);
        match &self.db {
            Db::Pg(pool) => {
                if let Some(existing) = sqlx::query_scalar::<_, String>(
                    "SELECT reference FROM publishing.visibility_command WHERE idem=$1",
                )
                .bind(idem)
                .fetch_optional(pool)
                .await
                .map_err(db_err)?
                {
                    return Ok(existing);
                }
                let reference = format!("visibility:{kind}:{subject_id}:{state}");
                let mut tx = pool.begin().await.map_err(db_err)?;
                sqlx::query("INSERT INTO publishing.visibility_command (idem,actor,subject_kind,subject_id,state,note,reference,created_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT (idem) DO NOTHING")
                    .bind(idem).bind(actor).bind(kind).bind(subject_id).bind(state).bind(note).bind(&reference).bind(at)
                    .execute(&mut *tx).await.map_err(db_err)?;
                sqlx::query("INSERT INTO publishing.runtime_visibility (subject_kind,subject_id,state,note,idem,updated_at,updated_by) VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (subject_kind,subject_id) DO UPDATE SET state=excluded.state,note=excluded.note,idem=excluded.idem,updated_at=excluded.updated_at,updated_by=excluded.updated_by")
                    .bind(kind).bind(subject_id).bind(state).bind(note).bind(idem).bind(at).bind(actor)
                    .execute(&mut *tx).await.map_err(db_err)?;
                tx.commit().await.map_err(db_err)?;
                Ok(reference)
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                if let Some(existing) = sqlx::query_scalar::<_, String>(
                    "SELECT reference FROM visibility_command WHERE idem=?1",
                )
                .bind(idem)
                .fetch_optional(pool)
                .await
                .map_err(db_err)?
                {
                    return Ok(existing);
                }
                let reference = format!("visibility:{kind}:{subject_id}:{state}");
                let mut tx = pool.begin().await.map_err(db_err)?;
                sqlx::query("INSERT INTO visibility_command (idem,actor,subject_kind,subject_id,state,note,reference,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT (idem) DO NOTHING")
                    .bind(idem).bind(actor).bind(kind).bind(subject_id).bind(state).bind(note).bind(&reference).bind(at)
                    .execute(&mut *tx).await.map_err(db_err)?;
                sqlx::query("INSERT INTO runtime_visibility (subject_kind,subject_id,state,note,idem,updated_at,updated_by) VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT (subject_kind,subject_id) DO UPDATE SET state=excluded.state,note=excluded.note,idem=excluded.idem,updated_at=excluded.updated_at,updated_by=excluded.updated_by")
                    .bind(kind).bind(subject_id).bind(state).bind(note).bind(idem).bind(at).bind(actor)
                    .execute(&mut *tx).await.map_err(db_err)?;
                tx.commit().await.map_err(db_err)?;
                Ok(reference)
            }
        }
    }

    pub async fn visibility_commands(&self) -> Result<Vec<CommandRow>> {
        match &self.db {
            Db::Pg(pool) => {
                let rows = sqlx::query("SELECT subject_kind,subject_id,state,note,idem FROM publishing.visibility_command ORDER BY created_at,idem")
                    .fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(row_visibility_command).collect()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let rows = sqlx::query("SELECT subject_kind,subject_id,state,note,idem FROM visibility_command ORDER BY created_at,idem")
                    .fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(row_visibility_command).collect()
            }
        }
    }

    pub async fn release_command(
        &self,
        kind: &str,
        actor: &str,
        app_id: &str,
        version: &str,
        idem: &str,
        at: i64,
    ) -> Result<String> {
        match &self.db {
            Db::Pg(pool) => {
                if let Some(existing) = sqlx::query_scalar::<_, String>(
                    "SELECT reference FROM publishing.release_command WHERE idem=$1",
                )
                .bind(idem)
                .fetch_optional(pool)
                .await
                .map_err(db_err)?
                {
                    return Ok(existing);
                }
                let reference = format!("release:{kind}:{app_id}:{version}");
                sqlx::query("INSERT INTO publishing.release_command (idem,kind,actor,app_id,version,reference,created_at) VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (idem) DO NOTHING")
                    .bind(idem).bind(kind).bind(actor).bind(app_id).bind(version).bind(&reference).bind(at)
                    .execute(pool).await.map_err(db_err)?;
                Ok(reference)
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                if let Some(existing) = sqlx::query_scalar::<_, String>(
                    "SELECT reference FROM release_command WHERE idem=?1",
                )
                .bind(idem)
                .fetch_optional(pool)
                .await
                .map_err(db_err)?
                {
                    return Ok(existing);
                }
                let reference = format!("release:{kind}:{app_id}:{version}");
                sqlx::query("INSERT INTO release_command (idem,kind,actor,app_id,version,reference,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT (idem) DO NOTHING")
                    .bind(idem).bind(kind).bind(actor).bind(app_id).bind(version).bind(&reference).bind(at)
                    .execute(pool).await.map_err(db_err)?;
                Ok(reference)
            }
        }
    }

    pub async fn release_commands(&self) -> Result<Vec<CommandRow>> {
        match &self.db {
            Db::Pg(pool) => {
                let rows = sqlx::query("SELECT kind,actor,app_id,version,idem FROM publishing.release_command ORDER BY created_at,idem")
                    .fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(row_release_command).collect()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let rows = sqlx::query("SELECT kind,actor,app_id,version,idem FROM release_command ORDER BY created_at,idem")
                    .fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(row_release_command).collect()
            }
        }
    }

    /// 登记/更新小程序真实目录元数据（名称、图标、描述、origins）。
    pub async fn upsert_mini_app(&self, app: &MiniAppRecord) -> Result<()> {
        let origins = serde_json::to_string(&app.origins)
            .map_err(|err| Error::BadInput(format!("origins JSON: {err}")))?;
        match &self.db {
            Db::Pg(pool) => {
                sqlx::query("INSERT INTO publishing.mini_app (app_id,name,icon,description,origins,updated_by,updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (app_id) DO UPDATE SET name=EXCLUDED.name,icon=EXCLUDED.icon,description=EXCLUDED.description,origins=EXCLUDED.origins,updated_by=EXCLUDED.updated_by,updated_at=EXCLUDED.updated_at")
                    .bind(&app.app_id).bind(&app.name).bind(&app.icon).bind(&app.description).bind(&origins).bind(&app.updated_by).bind(app.updated_at)
                    .execute(pool).await.map_err(db_err)?;
                Ok(())
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                sqlx::query("INSERT INTO mini_app (app_id,name,icon,description,origins,updated_by,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT (app_id) DO UPDATE SET name=excluded.name,icon=excluded.icon,description=excluded.description,origins=excluded.origins,updated_by=excluded.updated_by,updated_at=excluded.updated_at")
                    .bind(&app.app_id).bind(&app.name).bind(&app.icon).bind(&app.description).bind(&origins).bind(&app.updated_by).bind(app.updated_at)
                    .execute(pool).await.map_err(db_err)?;
                Ok(())
            }
        }
    }

    /// 运行时 `/api/miniapps` 读取：只返回未被下架且至少有一个 published 版本的应用；
    /// 名称/图标/描述/origins 与 release 的 digest/package_url 全部来自域内真实列。
    pub async fn runtime_miniapps(&self) -> Result<Vec<RuntimeMiniApp>> {
        use std::collections::HashMap;
        type AppMeta = (String, Option<String>, Option<String>, Vec<String>);
        let (releases, apps): (Vec<(String, RuntimeMiniRelease)>, HashMap<String, AppMeta>) =
            match &self.db {
                Db::Pg(pool) => {
                    let rows = sqlx::query("SELECT r.app_id,r.version,r.manifest_digest,r.signature,r.package_url,r.updated_at FROM publishing.mini_release r WHERE r.state='published' AND NOT EXISTS (SELECT 1 FROM publishing.runtime_visibility v WHERE v.subject_kind='miniapp' AND v.subject_id=r.app_id AND v.state IN ('taken_down','hidden','revoked','offline')) ORDER BY r.app_id,r.updated_at DESC")
                    .fetch_all(pool).await.map_err(db_err)?;
                    let releases = rows
                        .iter()
                        .map(row_runtime_release)
                        .collect::<Result<Vec<_>>>()?;
                    let app_rows = sqlx::query(
                        "SELECT app_id,name,icon,description,origins FROM publishing.mini_app",
                    )
                    .fetch_all(pool)
                    .await
                    .map_err(db_err)?;
                    let apps = app_rows
                        .iter()
                        .map(row_runtime_mini_app)
                        .collect::<Result<Vec<_>>>()?
                        .into_iter()
                        .map(|a| (a.app_id, (a.name, a.icon, a.description, a.origins)))
                        .collect();
                    (releases, apps)
                }
                #[cfg(feature = "sqlite-tests")]
                Db::Sqlite(pool) => {
                    self.ensure_sqlite().await?;
                    let rows = sqlx::query("SELECT r.app_id,r.version,r.manifest_digest,r.signature,r.package_url,r.updated_at FROM mini_release r WHERE r.state='published' AND NOT EXISTS (SELECT 1 FROM runtime_visibility v WHERE v.subject_kind='miniapp' AND v.subject_id=r.app_id AND v.state IN ('taken_down','hidden','revoked','offline')) ORDER BY r.app_id,r.updated_at DESC")
                    .fetch_all(pool).await.map_err(db_err)?;
                    let releases = rows
                        .iter()
                        .map(row_runtime_release)
                        .collect::<Result<Vec<_>>>()?;
                    let app_rows =
                        sqlx::query("SELECT app_id,name,icon,description,origins FROM mini_app")
                            .fetch_all(pool)
                            .await
                            .map_err(db_err)?;
                    let apps = app_rows
                        .iter()
                        .map(row_runtime_mini_app)
                        .collect::<Result<Vec<_>>>()?
                        .into_iter()
                        .map(|a| (a.app_id, (a.name, a.icon, a.description, a.origins)))
                        .collect();
                    (releases, apps)
                }
            };
        let mut result: Vec<RuntimeMiniApp> = Vec::new();
        for (app_id, release) in releases {
            let (name, icon, description, origins) = apps
                .get(&app_id)
                .cloned()
                .unwrap_or_else(|| (String::new(), None, None, Vec::new()));
            match result.last_mut() {
                Some(app) if app.app_id == app_id => app.releases.push(release),
                _ => result.push(RuntimeMiniApp {
                    app_id,
                    name,
                    icon,
                    description,
                    origins,
                    releases: vec![release],
                }),
            }
        }
        Ok(result)
    }

    /// 运行时 `/api/miniapps/{id}/releases` 读取：返回该应用全部版本（含 revoked 标记）。
    pub async fn runtime_mini_releases(&self, app_id: &str) -> Result<Vec<RuntimeMiniRelease>> {
        match &self.db {
            Db::Pg(pool) => {
                let hidden: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM publishing.runtime_visibility WHERE subject_kind='miniapp' AND subject_id=$1 AND state IN ('taken_down','hidden','revoked','offline'))")
                    .bind(app_id).fetch_one(pool).await.map_err(db_err)?;
                if hidden {
                    return Ok(Vec::new());
                }
                let rows = sqlx::query("SELECT version,manifest_digest,signature,package_url,updated_at,state FROM publishing.mini_release WHERE app_id=$1 ORDER BY updated_at DESC")
                    .bind(app_id).fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(runtime_mini_release_row).collect()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let hidden: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM runtime_visibility WHERE subject_kind='miniapp' AND subject_id=?1 AND state IN ('taken_down','hidden','revoked','offline'))")
                    .bind(app_id).fetch_one(pool).await.map_err(db_err)?;
                if hidden {
                    return Ok(Vec::new());
                }
                let rows = sqlx::query("SELECT version,manifest_digest,signature,package_url,updated_at,state FROM mini_release WHERE app_id=?1 ORDER BY updated_at DESC")
                    .bind(app_id).fetch_all(pool).await.map_err(db_err)?;
                rows.iter().map(runtime_mini_release_row).collect()
            }
        }
    }

    /// 运行时 `/api/services` 读取：启用的服务配置按区域与下架状态投影。
    pub async fn runtime_services(&self, region: &str) -> Result<Vec<RuntimeService>> {
        match &self.db {
            Db::Pg(pool) => {
                let rows = sqlx::query("SELECT s.service_id,s.title,s.category,s.regions,s.version FROM publishing.service_config s WHERE s.enabled=1 AND NOT EXISTS (SELECT 1 FROM publishing.runtime_visibility v WHERE v.subject_kind='service' AND v.subject_id=s.service_id AND v.state IN ('taken_down','hidden','revoked','offline')) ORDER BY s.category,s.title")
                    .fetch_all(pool).await.map_err(db_err)?;
                filter_runtime_services(rows.iter().map(runtime_service_row), region)
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let rows = sqlx::query("SELECT s.service_id,s.title,s.category,s.regions,s.version FROM service_config s WHERE s.enabled=1 AND NOT EXISTS (SELECT 1 FROM runtime_visibility v WHERE v.subject_kind='service' AND v.subject_id=s.service_id AND v.state IN ('taken_down','hidden','revoked','offline')) ORDER BY s.category,s.title")
                    .fetch_all(pool).await.map_err(db_err)?;
                filter_runtime_services(rows.iter().map(runtime_service_row), region)
            }
        }
    }

    /// 单个启用且未下架的服务（报价/下单异步 resolver 使用）。
    pub async fn runtime_service(&self, service_id: &str) -> Result<Option<RuntimeService>> {
        match &self.db {
            Db::Pg(pool) => {
                let row = sqlx::query("SELECT s.service_id,s.title,s.category,s.regions,s.version FROM publishing.service_config s WHERE s.service_id=$1 AND s.enabled=1 AND NOT EXISTS (SELECT 1 FROM publishing.runtime_visibility v WHERE v.subject_kind='service' AND v.subject_id=s.service_id AND v.state IN ('taken_down','hidden','revoked','offline'))")
                    .bind(service_id).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(runtime_service_row).transpose()
            }
            #[cfg(feature = "sqlite-tests")]
            Db::Sqlite(pool) => {
                self.ensure_sqlite().await?;
                let row = sqlx::query("SELECT s.service_id,s.title,s.category,s.regions,s.version FROM service_config s WHERE s.service_id=?1 AND s.enabled=1 AND NOT EXISTS (SELECT 1 FROM runtime_visibility v WHERE v.subject_kind='service' AND v.subject_id=s.service_id AND v.state IN ('taken_down','hidden','revoked','offline'))")
                    .bind(service_id).fetch_optional(pool).await.map_err(db_err)?;
                row.as_ref().map(runtime_service_row).transpose()
            }
        }
    }
}

fn row_release<R: Row>(r: &R) -> Result<ReleaseRecord>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
    for<'r> Option<String>: Decode<'r, R::Database> + Type<R::Database>,
    for<'r> i64: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
{
    Ok(ReleaseRecord {
        id: r.try_get("id").map_err(db_err)?,
        app_id: r.try_get("app_id").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        state: r.try_get("state").map_err(db_err)?,
        signed_by: r.try_get("signed_by").map_err(db_err)?,
        published_by: r.try_get("published_by").map_err(db_err)?,
        signature_digest: r
            .try_get::<Option<String>, _>("signature")
            .map_err(db_err)?
            .unwrap_or_default(),
        manifest_digest: r.try_get("manifest_digest").map_err(db_err)?,
        package_url: r.try_get("package_url").map_err(db_err)?,
        created_at: r.try_get("created_at").map_err(db_err)?,
        updated_at: r.try_get("updated_at").map_err(db_err)?,
    })
}

fn row_service<R: Row>(r: &R) -> Result<ServiceRecord>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
    for<'r> Option<String>: Decode<'r, R::Database> + Type<R::Database>,
    for<'r> i64: Decode<'r, R::Database> + Type<R::Database>,
    for<'r> i32: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
{
    Ok(ServiceRecord {
        service_id: r.try_get("service_id").map_err(db_err)?,
        title: r.try_get("title").map_err(db_err)?,
        category: r.try_get("category").map_err(db_err)?,
        regions: r.try_get("regions").map_err(db_err)?,
        enabled: r.try_get::<i32, _>("enabled").map_err(db_err)? != 0,
        key_ref: r.try_get("key_ref").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
        updated_at: r.try_get("updated_at").map_err(db_err)?,
        updated_by: r.try_get("updated_by").map_err(db_err)?,
    })
}

fn runtime_service_row<R: Row>(r: &R) -> Result<RuntimeService>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'r> i64: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
{
    Ok(RuntimeService {
        service_id: r.try_get("service_id").map_err(db_err)?,
        title: r.try_get("title").map_err(db_err)?,
        category: r.try_get("category").map_err(db_err)?,
        regions: r.try_get("regions").map_err(db_err)?,
        version: r.try_get("version").map_err(db_err)?,
    })
}

fn filter_runtime_services<I>(rows: I, region: &str) -> Result<Vec<RuntimeService>>
where
    I: Iterator<Item = Result<RuntimeService>>,
{
    let mut out = Vec::new();
    for row in rows {
        let service = row?;
        let list: Vec<String> = serde_json::from_str(&service.regions).unwrap_or_default();
        if list.is_empty() || list.iter().any(|x| x == region) {
            out.push(service);
        }
    }
    Ok(out)
}

fn runtime_mini_release_row<R: Row>(r: &R) -> Result<RuntimeMiniRelease>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
    for<'r> Option<String>: Decode<'r, R::Database> + Type<R::Database>,
    for<'r> i64: Decode<'r, R::Database> + Type<R::Database>,
{
    let version: String = r.try_get("version").map_err(db_err)?;
    let manifest_digest: String = r.try_get("manifest_digest").map_err(db_err)?;
    let signature: Option<String> = r.try_get("signature").map_err(db_err)?;
    let package_url: String = r.try_get("package_url").map_err(db_err)?;
    let updated_at: i64 = r.try_get("updated_at").map_err(db_err)?;
    let state: String = r.try_get("state").map_err(db_err)?;
    Ok(RuntimeMiniRelease {
        package_url,
        manifest_digest,
        signature: signature.unwrap_or_default(),
        released_at: updated_at,
        revoked: state != "published",
        version,
    })
}

fn row_visibility_command<R: Row>(r: &R) -> Result<CommandRow>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
{
    Ok((
        r.try_get("subject_kind").map_err(db_err)?,
        r.try_get("subject_id").map_err(db_err)?,
        r.try_get("state").map_err(db_err)?,
        r.try_get("note").map_err(db_err)?,
        r.try_get("idem").map_err(db_err)?,
    ))
}

fn row_release_command<R: Row>(r: &R) -> Result<CommandRow>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
{
    Ok((
        r.try_get("kind").map_err(db_err)?,
        r.try_get("actor").map_err(db_err)?,
        r.try_get("app_id").map_err(db_err)?,
        r.try_get("version").map_err(db_err)?,
        r.try_get("idem").map_err(db_err)?,
    ))
}

fn row_runtime_release<R: Row>(r: &R) -> Result<(String, RuntimeMiniRelease)>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
    for<'r> Option<String>: Decode<'r, R::Database> + Type<R::Database>,
    for<'r> i64: Decode<'r, R::Database> + Type<R::Database>,
{
    let app_id: String = r.try_get("app_id").map_err(db_err)?;
    let version: String = r.try_get("version").map_err(db_err)?;
    let manifest_digest: String = r.try_get("manifest_digest").map_err(db_err)?;
    let signature: Option<String> = r.try_get("signature").map_err(db_err)?;
    let package_url: String = r.try_get("package_url").map_err(db_err)?;
    let updated_at: i64 = r.try_get("updated_at").map_err(db_err)?;
    Ok((
        app_id,
        RuntimeMiniRelease {
            package_url,
            manifest_digest,
            signature: signature.unwrap_or_default(),
            released_at: updated_at,
            revoked: false,
            version,
        },
    ))
}

fn row_runtime_mini_app<R: Row>(r: &R) -> Result<RuntimeMiniApp>
where
    R::Database: Database,
    for<'r> String: Decode<'r, R::Database> + Type<R::Database>,
    for<'a> &'a str: sqlx::ColumnIndex<R>,
    for<'r> Option<String>: Decode<'r, R::Database> + Type<R::Database>,
{
    let origins: String = r.try_get("origins").map_err(db_err)?;
    Ok(RuntimeMiniApp {
        app_id: r.try_get("app_id").map_err(db_err)?,
        name: r.try_get("name").map_err(db_err)?,
        icon: r.try_get("icon").map_err(db_err)?,
        description: r.try_get("description").map_err(db_err)?,
        origins: serde_json::from_str(&origins).unwrap_or_default(),
        releases: Vec::new(),
    })
}
