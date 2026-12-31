//! 平台库的只读管理查询面（#683）：adminx 直接调用进程内实现，不再自带
//! 一套 SQLite/PG 双栈读取层。
//!
//! 约束与历史 `admin::read` 相同：
//! 1. SQLite 用只读标志打开，并叠加 `PRAGMA query_only=ON`；WAL 干净退出后
//!    可读性回退为读写标志 + `query_only=ON`。
//! 2. PG 复用主进程共享池，强制会话默认只读。
//! 3. 缺表显式报错，不返回全 0 看板；工单状态用 `wxlike-report` 的类型解码。

use std::path::Path;
#[cfg(test)]
use std::sync::PoisonError;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sqlx::pool::PoolConnection;
use sqlx::Postgres;
use tokio::sync::Mutex as TokioMutex;
use wxlike_core::text::escape_like;
use wxlike_report::{Ticket, TicketRecord};

use crate::error::{PlatformError, Result as PlatformResult};
use crate::storage::port::{Param, Params, StorageRow};
use crate::storage::{PostgresPool, StorageConnection};

/// 只读门面的错误：保留管理面的动态参数校验文案，避免被
/// `PlatformError::BadInput(&'static str)` 压成静态字符串。
#[derive(Debug, thiserror::Error)]
pub enum AdminReadError {
    #[error("invalid input: {0}")]
    BadInput(String),
    #[error("not found")]
    NotFound,
    #[error("database failure")]
    Sqlite(#[from] rusqlite::Error),
    #[error("storage failure: {0}")]
    Storage(String),
    #[error("encoding failure: {0}")]
    Codec(String),
}

#[async_trait::async_trait]
impl From<PlatformError> for AdminReadError {
    fn from(e: PlatformError) -> Self {
        match e {
            PlatformError::Sqlite(e) => Self::Sqlite(e),
            PlatformError::BadInput(msg) => Self::BadInput(msg.to_string()),
            PlatformError::NotFound => Self::NotFound,
            PlatformError::Codec(e) => Self::Codec(e.to_string()),
            PlatformError::Storage(msg) => Self::Storage(msg),
            other => Self::Storage(other.to_string()),
        }
    }
}

type Result<T> = std::result::Result<T, AdminReadError>;

pub const AUDIT_SAMPLE_ROWS: i64 = 1_000;
pub const MAX_PAGE: usize = 200;
pub const DEFAULT_PAGE: usize = 50;
pub const FILTER_MAX_CHARS: usize = 128;
pub const COMMAND_ACTION_PREFIX: &str = "cmd.";
pub const TICKET_STATES: [&str; 5] = ["open", "triaged", "actioned", "closed", "rejected"];
const OPEN_STATES: &str = " state IN ('open','triaged','actioned')";

/// `/health` 与统计都依赖的表。缺任何一张 = 这个库不是当前版本产出的。
pub const REQUIRED_TABLES: [&str; 10] = [
    "users",
    "sessions",
    "groups",
    "group_members",
    "friends",
    "audit_log",
    "reports",
    "moderation_queue",
    "communities",
    "owner_seq",
];

const USERS_HEAD: &str = "SELECT id, name, avatar, created_at, \
     (SELECT COUNT(*) FROM friends f WHERE f.user_id = u.id), \
     (SELECT MAX(last_seen) FROM sessions s WHERE s.user_id = u.id AND s.expires_at > ?3) \
     FROM users u";

const GROUPS_SQL: &str =
    "SELECT g.id, g.name, g.owner_uid, g.created_at, g.approval, g.all_muted, \
     (SELECT COUNT(*) FROM group_members m WHERE m.group_id = g.id) \
     FROM groups g ORDER BY g.created_at DESC LIMIT ?1 OFFSET ?2";

const REPORTS_HEAD: &str = "SELECT id, reporter, target_kind, target_id, reason, detail, state, \
     action_json, handler, created_at, updated_at, history_json FROM reports";

fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

fn page_limit(limit: Option<usize>) -> i64 {
    limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as i64
}

fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[derive(Clone, Debug, Serialize)]
pub struct Stats {
    pub at_ms: i64,
    pub users_total: i64,
    pub users_created_24h: i64,
    pub active_sessions: i64,
    pub groups_total: i64,
    pub communities_total: i64,
    pub conversations: i64,
    pub message_seqs: i64,
    pub reports_open: i64,
    pub reports_over_24h: i64,
    pub moderation_held: i64,
    pub friend_requests_pending: i64,
    pub audit_sample_rows: i64,
    pub audit_in_sample_24h: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserRow {
    pub id: String,
    pub name: String,
    pub avatar: String,
    pub created_at: i64,
    pub friends: i64,
    pub last_seen: Option<i64>,
}

impl UserRow {
    fn from_row(r: &StorageRow) -> PlatformResult<Self> {
        Ok(Self {
            id: r.get(0)?,
            name: r.get(1)?,
            avatar: r.get(2)?,
            created_at: r.get(3)?,
            friends: r.get(4)?,
            last_seen: r.get(5)?,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct GroupRow {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub created_at: i64,
    pub approval: bool,
    pub all_muted: bool,
    pub members: i64,
}

impl GroupRow {
    fn from_row(r: &StorageRow) -> PlatformResult<Self> {
        Ok(Self {
            id: r.get(0)?,
            name: r.get(1)?,
            owner_uid: r.get(2)?,
            created_at: r.get(3)?,
            approval: r.get::<_, i64>(4)? != 0,
            all_muted: r.get::<_, i64>(5)? != 0,
            members: r.get(6)?,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AuditRow {
    pub id: i64,
    pub at_ms: i64,
    pub actor: String,
    pub action: String,
    pub target: String,
    pub detail: String,
}

impl AuditRow {
    fn from_row(r: &StorageRow) -> PlatformResult<Self> {
        Ok(Self {
            id: r.get(0)?,
            at_ms: r.get(1)?,
            actor: r.get(2)?,
            action: r.get(3)?,
            target: r.get(4)?,
            detail: r.get(5)?,
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct HeldRow {
    pub id: String,
    pub conv_id: String,
    pub sender: String,
    pub text: String,
    pub labels: Vec<String>,
    pub decision: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct TicketRow {
    pub id: String,
    pub ticket: Ticket,
    pub overdue: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Paged<T> {
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
    pub rows: Vec<T>,
}

impl<T> Paged<T> {
    fn new(total: i64, limit: i64, offset: i64, rows: Vec<T>) -> Self {
        Self {
            total,
            limit,
            offset,
            rows,
        }
    }
}

fn build_ticket(load: TicketRecord) -> Result<Ticket> {
    load.into_ticket()
        .map_err(|err| AdminReadError::BadInput(err.to_string()))
}

fn decode_ticket_row(r: &StorageRow) -> PlatformResult<TicketRecord> {
    let cols: wxlike_report::TicketColumns = (
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
        r.get(9)?,
        r.get(10)?,
        r.get(wxlike_report::LAST_TICKET_COLUMN)?,
    );
    Ok(TicketRecord::from(cols))
}

#[derive(Clone, Debug)]
pub struct ListFilter {
    pub q: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

impl ListFilter {
    pub fn new(q: Option<String>, limit: Option<usize>, offset: Option<i64>) -> Self {
        Self {
            q: clean(q),
            limit: page_limit(limit),
            offset: offset.unwrap_or(0).max(0),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AuditFilter {
    pub actor: Option<String>,
    pub command: Option<String>,
    pub action: Option<String>,
    pub target: Option<String>,
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub limit: i64,
    pub offset: i64,
}

impl AuditFilter {
    pub fn new(q: AuditQuery) -> Result<Self> {
        let f = Self {
            actor: clean(q.actor),
            command: clean(q.command),
            action: clean(q.action),
            target: clean(q.target),
            from_ms: q.from.filter(|v| *v >= 0),
            to_ms: q.to.filter(|v| *v >= 0),
            limit: page_limit(q.limit),
            offset: q.offset.unwrap_or(0).max(0),
        };
        for (name, v) in [
            ("actor", &f.actor),
            ("command", &f.command),
            ("action", &f.action),
            ("target", &f.target),
        ] {
            if let Some(s) = v {
                if s.chars().count() > FILTER_MAX_CHARS {
                    return Err(AdminReadError::BadInput(format!(
                        "参数 {name} 超过 {FILTER_MAX_CHARS} 字符（这些值都是系统生成的短串）"
                    )));
                }
            }
        }
        if let (Some(from), Some(to)) = (f.from_ms, f.to_ms) {
            if from > to {
                return Err(AdminReadError::BadInput(format!(
                    "from({from}) 晚于 to({to})：时间区间是反的"
                )));
            }
        }
        Ok(f)
    }

    fn clause(&self) -> Clause {
        let mut c = Clause::new();
        if let Some(actor) = &self.actor {
            c.add(" actor = ?", Param::Text(actor.clone()));
        }
        if let Some(command) = &self.command {
            c.add(
                " action = ?",
                Param::Text(format!("{COMMAND_ACTION_PREFIX}{command}")),
            );
        }
        if let Some(action) = &self.action {
            c.add(" action = ?", Param::Text(action.clone()));
        }
        if let Some(target) = &self.target {
            c.add(" target = ?", Param::Text(target.clone()));
        }
        if let Some(from) = self.from_ms {
            c.add(" at_ms >= ?", Param::Int(from));
        }
        if let Some(to) = self.to_ms {
            c.add(" at_ms <= ?", Param::Int(to));
        }
        c
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReportFilter {
    pub state: Option<String>,
    pub handler: Option<String>,
    pub target_id: Option<String>,
    pub reporter: Option<String>,
    pub open_only: bool,
    pub limit: i64,
    pub offset: i64,
}

impl ReportFilter {
    pub fn new(q: ReportQuery) -> Result<Self> {
        let state = clean(q.state);
        if let Some(s) = state.as_deref() {
            if !TICKET_STATES.contains(&s) {
                return Err(AdminReadError::BadInput(format!(
                    "未知工单状态 {s:?}，可选：{}",
                    TICKET_STATES.join(" | ")
                )));
            }
        }
        Ok(Self {
            state,
            handler: clean(q.handler),
            target_id: clean(q.target_id),
            reporter: clean(q.reporter),
            open_only: q.open_only.unwrap_or(false),
            limit: page_limit(q.limit),
            offset: q.offset.unwrap_or(0).max(0),
        })
    }

    fn clause(&self) -> Clause {
        let mut c = Clause::new();
        if let Some(s) = &self.state {
            c.add(" state = ?", Param::Text(s.clone()));
        }
        if let Some(h) = &self.handler {
            c.add(" handler = ?", Param::Text(h.clone()));
        }
        if let Some(t) = &self.target_id {
            c.add(" target_id = ?", Param::Text(t.clone()));
        }
        if let Some(r) = &self.reporter {
            c.add(" reporter = ?", Param::Text(r.clone()));
        }
        if self.open_only {
            c.add_raw(OPEN_STATES);
        }
        c
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AuditQuery {
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub from: Option<i64>,
    #[serde(default)]
    pub to: Option<i64>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ReportQuery {
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub handler: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub reporter: Option<String>,
    #[serde(default)]
    pub open_only: Option<bool>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<i64>,
}

struct Clause {
    sql: String,
    binds: Vec<Param>,
    next: usize,
    used: bool,
}

impl Clause {
    fn new() -> Self {
        Self {
            sql: String::new(),
            binds: Vec::new(),
            next: 1,
            used: false,
        }
    }

    fn add(&mut self, fragment: &str, bind: Param) {
        self.sep();
        self.sql.push_str(fragment);
        self.sql.push_str(&self.next.to_string());
        self.binds.push(bind);
        self.next += 1;
    }

    fn add_raw(&mut self, fragment: &str) {
        self.sep();
        self.sql.push_str(fragment);
    }

    fn sep(&mut self) {
        self.sql.push_str(if self.used { " AND" } else { " WHERE" });
        self.used = true;
    }

    fn finish(&mut self, order: &str, limit: i64, offset: i64) -> String {
        let mut sql = std::mem::take(&mut self.sql);
        sql.push_str(order);
        sql.push_str(" LIMIT ?");
        sql.push_str(&self.next.to_string());
        sql.push_str(" OFFSET ?");
        sql.push_str(&(self.next + 1).to_string());
        self.sql = sql.clone();
        self.binds.push(Param::Int(limit));
        self.binds.push(Param::Int(offset));
        sql
    }

    fn params(&self) -> Params {
        Params::new(self.binds.clone())
    }
}

struct Gauge {
    users_total: i64,
    users_created_24h: i64,
    active_sessions: i64,
    groups_total: i64,
    communities_total: i64,
    conversations: i64,
    message_seqs: i64,
    reports_open: i64,
    reports_over_24h: i64,
    moderation_held: i64,
    friend_requests_pending: i64,
}

async fn scalar(c: &StorageConnection, sql: &str) -> PlatformResult<i64> {
    c.query_row(sql, Params::new(Vec::new()), |r| r.get(0))
        .await
}

async fn scalar1(c: &StorageConnection, sql: &str, v: i64) -> PlatformResult<i64> {
    c.query_row(sql, Params::new(vec![Param::Int(v)]), |r| r.get(0))
        .await
}

async fn gauge_counts(c: &StorageConnection, now: i64, day: i64) -> PlatformResult<Gauge> {
    Ok(Gauge {
        users_total: scalar(c, "SELECT COUNT(*) FROM users").await?,
        users_created_24h: scalar1(
            c,
            "SELECT COUNT(*) FROM users WHERE created_at >= ?1",
            now - day,
        )
        .await?,
        active_sessions: scalar1(
            c,
            "SELECT COUNT(*) FROM sessions WHERE expires_at > ?1",
            now,
        )
        .await?,
        groups_total: scalar(c, "SELECT COUNT(*) FROM groups").await?,
        communities_total: scalar(c, "SELECT COUNT(*) FROM communities").await?,
        conversations: scalar(c, "SELECT COUNT(*) FROM owner_seq").await?,
        message_seqs: scalar(c, "SELECT COALESCE(SUM(seq), 0) FROM owner_seq").await?,
        reports_open: scalar(
            c,
            "SELECT COUNT(*) FROM reports WHERE state IN ('open','triaged','actioned')",
        )
        .await?,
        reports_over_24h: scalar1(
            c,
            "SELECT COUNT(*) FROM reports \
             WHERE state IN ('open','triaged','actioned') AND created_at < ?1",
            now - day,
        )
        .await?,
        moderation_held: scalar(c, "SELECT COUNT(*) FROM moderation_queue").await?,
        friend_requests_pending: scalar(
            c,
            "SELECT COUNT(*) FROM friend_requests WHERE status = 'pending'",
        )
        .await?,
    })
}

async fn audit_in_sample(c: &StorageConnection, cutoff: i64) -> PlatformResult<i64> {
    c.query_row(
        "SELECT COUNT(*) FROM (SELECT at_ms FROM audit_log ORDER BY id DESC LIMIT ?1) \
         WHERE at_ms >= ?2",
        Params::new(vec![Param::Int(AUDIT_SAMPLE_ROWS), Param::Int(cutoff)]),
        |r| r.get(0),
    )
    .await
}

/// 只读 PG 连接包装：sqlx 的 `PoolConnection` 在 Drop 时会向 Tokio runtime
/// `spawn` 归还任务，若在同步上下文（测试或普通线程）直接析构会 panic
/// "this functionality requires a Tokio context"；因此把归还放到共享池的
/// 专属 runtime 内完成。
struct PgReadConn {
    conn: Option<Arc<TokioMutex<PoolConnection<Postgres>>>>,
    pool: PostgresPool,
}

impl PgReadConn {
    fn new(conn: PoolConnection<Postgres>, pool: PostgresPool) -> Self {
        Self {
            conn: Some(Arc::new(TokioMutex::new(conn))),
            pool,
        }
    }

    fn port(&self) -> StorageConnection {
        let Some(conn) = self.conn.as_ref() else {
            unreachable!("PgReadConn::conn is emptied only during Drop");
        };
        StorageConnection::PostgresTx {
            conn: Arc::clone(conn),
        }
    }
}

#[async_trait::async_trait]
impl Drop for PgReadConn {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            if let Ok(conn) = Arc::try_unwrap(conn) {
                let conn = conn.into_inner();
                self.pool.shared().block_on(async move { drop(conn) });
            }
        }
    }
}

enum ReadBackend {
    Sqlite(Arc<Mutex<Connection>>),
    Postgres { conn: PgReadConn },
}

struct ReadInner {
    backend: ReadBackend,
    open_mode: &'static str,
    postgres: bool,
}

/// 只读平台库句柄。clone 共享同一连接与锁。
#[derive(Clone)]
pub struct AdminRead {
    inner: Arc<ReadInner>,
}

impl AdminRead {
    pub fn open(path: &Path) -> Result<Self> {
        match Self::open_with(path, true) {
            Ok(read) => Ok(read),
            Err(strict_err) => Self::open_query_only(path, strict_err),
        }
    }

    pub fn from_pool(pool: PostgresPool) -> Result<Self> {
        let pool_for_acquire = pool.clone();
        let conn = pool.shared().block_on(async move {
            let mut conn = pool_for_acquire
                .pool()
                .acquire()
                .await
                .map_err(|e| PlatformError::Storage(format!("postgres connect: {e}")))?;
            sqlx::query("SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY")
                .execute(&mut *conn)
                .await
                .map_err(|e| PlatformError::Storage(format!("postgres read-only: {e}")))?;
            sqlx::query("SET search_path TO public")
                .execute(&mut *conn)
                .await
                .map_err(|e| PlatformError::Storage(format!("postgres search_path: {e}")))?;
            Ok::<_, PlatformError>(conn)
        })?;
        Ok(Self {
            inner: Arc::new(ReadInner {
                backend: ReadBackend::Postgres {
                    conn: PgReadConn::new(conn, pool),
                },
                open_mode: "query_only",
                postgres: true,
            }),
        })
    }

    fn open_query_only(path: &Path, strict_err: AdminReadError) -> Result<Self> {
        match Self::open_with(path, false) {
            Ok(read) => {
                tracing::warn!(
                    "严格只读打开失败（{strict_err}），改用 query_only 回退：\
                     该连接仍然写不进平台库"
                );
                Ok(read)
            }
            Err(err) => {
                tracing::error!("只读打开失败: {strict_err}；query_only 回退也失败: {err}");
                Err(err)
            }
        }
    }

    fn open_with(path: &Path, read_only: bool) -> Result<Self> {
        let flags = if read_only {
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX
        } else {
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX
        };
        let conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(Duration::from_millis(5_000))?;
        conn.pragma_update(None, "query_only", "ON")?;
        Ok(Self {
            inner: Arc::new(ReadInner {
                backend: ReadBackend::Sqlite(Arc::new(Mutex::new(conn))),
                open_mode: if read_only { "read_only" } else { "query_only" },
                postgres: false,
            }),
        })
    }

    pub fn open_mode(&self) -> &'static str {
        self.inner.open_mode
    }

    async fn with_conn<T, F, Fut>(&self, run: F) -> Result<T>
    where
        F: FnOnce(StorageConnection) -> Fut,
        Fut: std::future::Future<Output = PlatformResult<T>>,
    {
        let port = match &self.inner.backend {
            ReadBackend::Sqlite(m) => StorageConnection::SqliteTx {
                conn: Arc::clone(m),
            },
            ReadBackend::Postgres { conn } => conn.port(),
        };
        run(port).await.map_err(AdminReadError::from)
    }

    pub async fn missing_tables(&self) -> Result<Vec<String>> {
        let pg = self.inner.postgres;
        self.with_conn(move |c| async move {
            let mut missing = Vec::new();
            let sql = if pg {
                "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = 'public' AND table_name = ?1"
            } else {
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1"
            };
            for table in REQUIRED_TABLES {
                let one: i64 = c
                    .query_row(
                        sql,
                        Params::new(vec![Param::Text(table.to_string())]),
                        |r| r.get(0),
                    )
                    .await?;
                if one == 0 {
                    missing.push(table.to_string());
                }
            }
            Ok(missing)
        })
        .await
    }

    pub async fn stats(&self) -> Result<Stats> {
        let now = now_ms();
        let day = 24 * 60 * 60 * 1000;
        self.with_conn(move |c| async move {
            let gauge = gauge_counts(&c, now, day).await?;
            let audit_in_sample_24h = audit_in_sample(&c, now - day).await?;
            Ok(Stats {
                at_ms: now,
                users_total: gauge.users_total,
                users_created_24h: gauge.users_created_24h,
                active_sessions: gauge.active_sessions,
                groups_total: gauge.groups_total,
                communities_total: gauge.communities_total,
                conversations: gauge.conversations,
                message_seqs: gauge.message_seqs,
                reports_open: gauge.reports_open,
                reports_over_24h: gauge.reports_over_24h,
                moderation_held: gauge.moderation_held,
                friend_requests_pending: gauge.friend_requests_pending,
                audit_sample_rows: AUDIT_SAMPLE_ROWS,
                audit_in_sample_24h,
            })
        })
        .await
    }

    pub async fn users(&self, filter: &ListFilter) -> Result<Paged<UserRow>> {
        let now = now_ms();
        let filter = filter.clone();
        self.with_conn(move |c| async move {
            let mut sql = String::from(USERS_HEAD);
            let mut pattern: Option<String> = None;
            if let Some(q) = filter.q.as_deref() {
                pattern = Some(format!("{}%", escape_like(q)));
                sql.push_str(" WHERE name LIKE ?4 ESCAPE '\\'");
            }
            sql.push_str(" ORDER BY created_at DESC LIMIT ?1 OFFSET ?2");

            let total: i64 = match &pattern {
                Some(p) => {
                    c.query_row(
                        "SELECT COUNT(*) FROM users WHERE name LIKE ?1 ESCAPE '\\'",
                        Params::new(vec![Param::Text(p.clone())]),
                        |r| r.get(0),
                    )
                    .await?
                }
                None => {
                    c.query_row("SELECT COUNT(*) FROM users", Params::new(Vec::new()), |r| {
                        r.get(0)
                    })
                    .await?
                }
            };
            let binds = match &pattern {
                Some(p) => vec![
                    Param::Int(filter.limit),
                    Param::Int(filter.offset),
                    Param::Int(now),
                    Param::Text(p.clone()),
                ],
                None => vec![
                    Param::Int(filter.limit),
                    Param::Int(filter.offset),
                    Param::Int(now),
                ],
            };
            let stmt = c.prepare(&sql)?;
            let rows = stmt
                .query_map(Params::new(binds), UserRow::from_row)
                .await?;
            let rows = rows.collect::<PlatformResult<Vec<_>>>()?;
            Ok(Paged::new(total, filter.limit, filter.offset, rows))
        })
        .await
    }

    pub async fn groups(&self, filter: &ListFilter) -> Result<Paged<GroupRow>> {
        let filter = filter.clone();
        self.with_conn(move |c| async move {
            let total: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM groups",
                    Params::new(Vec::new()),
                    |r| r.get(0),
                )
                .await?;
            let stmt = c.prepare(GROUPS_SQL)?;
            let rows = stmt
                .query_map(
                    Params::new(vec![Param::Int(filter.limit), Param::Int(filter.offset)]),
                    GroupRow::from_row,
                )
                .await?;
            let rows = rows.collect::<PlatformResult<Vec<_>>>()?;
            Ok(Paged::new(total, filter.limit, filter.offset, rows))
        })
        .await
    }

    pub async fn audit(&self, f: &AuditFilter) -> Result<Paged<AuditRow>> {
        let mut clause = f.clause();
        let (limit, offset) = (f.limit, f.offset);
        self.with_conn(move |c| async move {
            Paged::query(
                &c,
                &mut clause,
                "audit_log",
                "id, at_ms, actor, action, target, detail",
                " ORDER BY id DESC",
                limit,
                offset,
                AuditRow::from_row,
            )
            .await
        })
        .await
    }

    pub async fn reports(&self, f: &ReportFilter) -> Result<Paged<TicketRow>> {
        let mut clause = f.clause();
        let (limit, offset) = (f.limit, f.offset);
        let (total, loads) = self
            .with_conn(move |c| async move {
                let total: i64 = {
                    let sql = format!("SELECT COUNT(*) FROM reports{}", clause.sql);
                    c.query_row(&sql, clause.params(), |r| r.get(0)).await?
                };
                let sql = format!(
                    "{REPORTS_HEAD}{}",
                    clause.finish(" ORDER BY created_at ASC", limit, offset)
                );
                let stmt = c.prepare(&sql)?;
                let loads = stmt
                    .query_map(clause.params(), decode_ticket_row)
                    .await?
                    .collect::<PlatformResult<Vec<_>>>()?;
                Ok((total, loads))
            })
            .await?;
        let mut rows = Vec::with_capacity(loads.len());
        for load in loads {
            let ticket = build_ticket(load)?;
            rows.push(TicketRow {
                id: ticket.id.clone(),
                ticket,
                overdue: false,
            });
        }
        Ok(Paged::new(total, limit, offset, rows))
    }

    pub async fn report(&self, id: &str) -> Result<Option<Ticket>> {
        let sql = format!("{REPORTS_HEAD} WHERE id = ?1");
        let id = id.to_string();
        let res = self
            .with_conn(move |c| async move {
                c.query_row(&sql, Params::new(vec![Param::Text(id)]), decode_ticket_row)
                    .await
            })
            .await;
        match res {
            Ok(load) => Ok(Some(build_ticket(load)?)),
            Err(AdminReadError::NotFound) => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub async fn moderation(&self, filter: &ListFilter) -> Result<Paged<HeldRow>> {
        let filter = filter.clone();
        self.with_conn(move |c| async move {
            let total: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM moderation_queue",
                    Params::new(Vec::new()),
                    |r| r.get(0),
                )
                .await?;
            let stmt = c.prepare(
                "SELECT id, conv_id, sender, text, labels, decision, created_at \
                 FROM moderation_queue ORDER BY created_at ASC LIMIT ?1 OFFSET ?2",
            )?;
            let rows = stmt
                .query_map(
                    Params::new(vec![Param::Int(filter.limit), Param::Int(filter.offset)]),
                    |r| {
                        Ok(HeldRow {
                            id: r.get(0)?,
                            conv_id: r.get(1)?,
                            sender: r.get(2)?,
                            text: r.get(3)?,
                            labels: serde_json::from_str::<Vec<String>>(&r.get::<_, String>(4)?)
                                .unwrap_or_default(),
                            decision: r.get(5)?,
                            created_at: r.get(6)?,
                        })
                    },
                )
                .await?;
            let rows = rows.collect::<PlatformResult<Vec<_>>>()?;
            Ok(Paged::new(total, filter.limit, filter.offset, rows))
        })
        .await
    }

    /// 测试专用同步直写：SQLite 直接锁连接；PG 在共享 runtime 上驱动。
    #[cfg(test)]
    async fn debug_execute(&self, sql: &str) -> Result<usize> {
        match &self.inner.backend {
            ReadBackend::Sqlite(m) => {
                let conn = m.lock().unwrap_or_else(PoisonError::into_inner);
                conn.execute(sql, []).map_err(AdminReadError::from)
            }
            ReadBackend::Postgres { conn } => {
                let port = conn.port();
                let sql = sql.to_string();
                let pool = conn.pool.clone();
                pool.shared()
                    .block_on(async move { port.execute(&sql, Params::new(Vec::new())).await })
                    .map(|_| 0)
                    .map_err(AdminReadError::from)
            }
        }
    }
}

impl<T> Paged<T> {
    async fn query<F>(
        conn: &StorageConnection,
        clause: &mut Clause,
        table: &str,
        cols: &str,
        order: &str,
        limit: i64,
        offset: i64,
        row: F,
    ) -> PlatformResult<Self>
    where
        F: Fn(&StorageRow) -> PlatformResult<T>,
    {
        let total = {
            let sql = format!("SELECT count(*) FROM {table}{}", clause.sql);
            conn.query_row(&sql, clause.params(), |r| r.get(0)).await?
        };
        let sql = format!(
            "SELECT {cols} FROM {table}{}",
            clause.finish(order, limit, offset)
        );
        let stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(clause.params(), |r| row(r))
            .await?
            .collect::<PlatformResult<Vec<_>>>()?;
        Ok(Self::new(total, limit, offset, rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Platform;
    use std::path::PathBuf;

    fn temp_path(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "wxlike-admin-read-{tag}-{}-{nanos}.db",
            std::process::id()
        ))
    }

    fn cleanup(path: &Path) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[tokio::test]
    async fn strict_read_only_path_blocks_writes() {
        let path = temp_path("strict");
        let p = Platform::open(Some(path.to_str().unwrap())).unwrap();
        let read = AdminRead::open(&path).unwrap();
        assert_eq!(read.open_mode(), "read_only");
        let err = read
            .debug_execute("UPDATE users SET name = 'pwned' WHERE name = 'alice'")
            .await
            .unwrap_err();
        let detail = match &err {
            AdminReadError::Sqlite(e) => e.to_string(),
            other => other.to_string(),
        };
        let msg = detail.to_lowercase();
        assert!(
            msg.contains("readonly") || msg.contains("read-only") || msg.contains("read only"),
            "必须被数据库挡住，实际: {detail}"
        );
        drop(p);
        cleanup(&path);
    }

    #[tokio::test]
    async fn reopened_after_clean_close_is_still_unwritable() {
        let path = temp_path("closed");
        {
            let _p = Platform::open(Some(path.to_str().unwrap())).unwrap();
        }
        let read = AdminRead::open(&path).unwrap();
        assert!(
            matches!(read.open_mode(), "read_only" | "query_only"),
            "打开方式必须二选一，实际 {}",
            read.open_mode()
        );
        assert!(read
            .debug_execute("INSERT INTO users(id) VALUES('x')")
            .await
            .is_err());
        cleanup(&path);
    }
}
