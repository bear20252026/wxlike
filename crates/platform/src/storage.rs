//! 存储端口（G00-04 S2 第一步）：把"用哪种存储、怎么连、怎么探活"从 `Db` 里
//! 抽出来，为 SQLite → PostgreSQL 割接留一个唯一入口。
//!
//! 共享连接句柄 [`StorageConnection`] 是 **owned、Clone、Send + Sync、无生命周期**：
//! SQLite 侧包 `Arc<Mutex<Connection>>` + 异步 gate；PG 侧包 `Arc<PostgresPool>` 或
//! 事务句柄 `Arc<tokio::sync::Mutex<PoolConnection>>`。所有 SQL 方法都是 `async fn`：
//! SQLite 语句收进 `spawn_blocking`，物化 owned 行后回 async 线程映射；PG 原生
//! sqlx `.await`。这样 axum handler / `tokio::spawn` 持有的 future 满足 `Send`。

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::params_from_iter;
use rusqlite::Connection;
use sqlx::pool::PoolConnection;
use sqlx::{PgPool, Postgres};
use tokio::sync::Mutex as TokioMutex;

use crate::error::{PlatformError, Result};

// G00-02 纯移动拆分：全部建表 SQL 移至子模块 db/schema.rs（内容与 main
// 提交态逐字节一致）。G00-04 S2：随迁移链一起归到存储端口。
mod migrate;
pub(crate) mod pg_upsert;
pub(crate) mod port;
pub mod sql_port;

// #684 3B-2f：`params!` 与存储行扩展供 server 关系挂载仓储复用，提升为 `pub`。
// `params!` 以 `#[macro_export]` 定义在 port.rs，落在 crate 根后在此再导出到 `storage`。
pub use crate::params;
pub use port::{OptionalExt, OwnedRow, Param, Params, SqliteValue, StorageRow, ToParam};
#[path = "db/schema.rs"]
mod schema;

/// 方言：SQL 占位符与名称的差异都在这里，后续 repo 改造只读这一个类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageDialect {
    Sqlite,
    Postgres,
}

impl StorageDialect {
    /// 日志/文档里的名字（与 `WXLIKE_STORAGE` 的取值一致）。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            StorageDialect::Sqlite => "sqlite",
            StorageDialect::Postgres => "postgres",
        }
    }

    /// 按后端选择 SQL 方言占位符（`?N` vs `$N`）。
    pub fn placeholder(self, index: usize) -> String {
        match self {
            StorageDialect::Sqlite => format!("?{index}"),
            StorageDialect::Postgres => format!("${index}"),
        }
    }
}

/// `WXLIKE_STORAGE=postgres` 但没给 DSN 时的受控错误文案。
const PG_URL_MISSING: &str = "WXLIKE_STORAGE=postgres 需要 WXLIKE_PG_URL（sqlx 风格 DSN）";

/// 存储配置：profile 决定方言，连接信息按方言分开。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageProfile {
    /// SQLite：`path = None` 是内存库；`Some` 是文件路径（镜像 `WXLIKE_DB`）。
    Sqlite { path: Option<PathBuf> },
    /// PostgreSQL：sqlx 风格 URL / DSN。
    Postgres { url: String },
}

impl StorageProfile {
    /// 缺省 = sqlite。`storage` 取自 `WXLIKE_STORAGE`，`pg_url` 取自
    /// `WXLIKE_PG_URL`，`sqlite_path` 取自 `WXLIKE_DB`。
    ///
    /// 抽成纯函数是为了让"缺省/显式/非法"可测，不必动进程级 env。
    pub fn parse(
        storage: Option<&str>,
        pg_url: Option<&str>,
        sqlite_path: Option<&str>,
    ) -> Result<Self> {
        let storage = storage.map(str::trim).filter(|s| !s.is_empty());
        // 大小写不敏感：env 由人写，`SQLITE` 与 `SQLite` 都当作 sqlite；
        // 拼写错误（`sqlte`）仍然报错，不做模糊匹配。
        let kind = storage.unwrap_or("sqlite");
        if kind.eq_ignore_ascii_case("sqlite") {
            Ok(Self::Sqlite {
                path: sqlite_path
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != ":memory:")
                    .map(PathBuf::from),
            })
        } else if kind.eq_ignore_ascii_case("postgres") {
            let url = pg_url
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| PlatformError::Storage(PG_URL_MISSING.to_string()))?;
            Ok(Self::Postgres {
                url: url.to_string(),
            })
        } else {
            Err(PlatformError::Storage(format!(
                "WXLIKE_STORAGE={kind:?} 无法解析：只接受 sqlite / postgres"
            )))
        }
    }

    /// 从进程 env 解析。缺省 sqlite。
    ///
    /// 为什么读 env 的函数和纯解析分开：`Db::open` 走这里，测试走 [`Self::parse`]，
    /// 避免并行测试互相改 env。
    pub fn from_env() -> Result<Self> {
        Self::parse(
            std::env::var("WXLIKE_STORAGE").ok().as_deref(),
            std::env::var("WXLIKE_PG_URL").ok().as_deref(),
            std::env::var("WXLIKE_DB").ok().as_deref(),
        )
    }

    #[must_use]
    pub fn dialect(&self) -> StorageDialect {
        match self {
            StorageProfile::Sqlite { .. } => StorageDialect::Sqlite,
            StorageProfile::Postgres { .. } => StorageDialect::Postgres,
        }
    }
}

impl fmt::Display for StorageProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StorageProfile::Sqlite { path } => match path {
                Some(p) => write!(f, "sqlite({})", p.display()),
                None => write!(f, "sqlite(:memory:)"),
            },
            // URL 可能带密码：只留 scheme+user，凭据不进日志。
            StorageProfile::Postgres { url } => write!(f, "postgres({})", mask_pg_url(url)),
        }
    }
}

/// 抹掉 DSN 的密码（`postgres://user:pass@host/...` → `postgres://user:***@host/...`）。
fn mask_pg_url(url: &str) -> String {
    if let Some(scheme_end) = url.find("://") {
        let rest = &url[scheme_end + 3..];
        if let Some(at) = rest.find('@') {
            let userinfo = &rest[..at];
            if let Some(colon) = userinfo.find(':') {
                let user = &userinfo[..colon];
                return format!("{}://{}:***@{}", &url[..scheme_end], user, &rest[at + 1..]);
            }
        }
    }
    url.to_string()
}

/// PostgreSQL 连接句柄：委托给进程级共享池 [`wxlike_pg_runtime::SharedPg`]。
///
/// 服务端所有 PG 仓储共用同一个 `PgPool`。`Clone` 只是引用计数增加。生产
/// 业务路径不再经过同步 runtime 桥：端口方法直接在当前 tokio 上下文 `.await`；
/// 下面保留的内部 runtime 桥只供启动期探活 / schema 守卫 / DDL 脚本使用。
#[derive(Clone)]
pub struct PostgresPool {
    inner: wxlike_pg_runtime::SharedPg,
}

impl PostgresPool {
    /// 建立该 DSN 的独立共享池并跑一次 `SELECT 1`（测试/独立工具入口）。
    ///
    /// 服务端组合根应先建立 `SharedPg` 再经 [`Self::from_shared`] 注入，
    /// 避免同一进程反复建池。
    pub fn open(url: &str) -> Result<Self> {
        let inner = wxlike_pg_runtime::SharedPg::open(url)
            .map_err(|e| PlatformError::Storage(format!("postgres connect: {e}")))?;
        Ok(Self { inner })
    }

    /// 从组合根已建立的 [`wxlike_pg_runtime::SharedPg`] 构造，不建新池/runtime。
    #[must_use]
    pub fn from_shared(inner: wxlike_pg_runtime::SharedPg) -> Self {
        Self { inner }
    }

    /// 取底层显式共享句柄（供需要继续注入下一代适配器的组合根复用）。
    #[must_use]
    pub fn shared(&self) -> &wxlike_pg_runtime::SharedPg {
        &self.inner
    }

    #[must_use]
    pub fn pool(&self) -> &PgPool {
        self.inner.pool()
    }

    /// 启动期专用：在共享专属 runtime 上驱动一个 sqlx future。
    ///
    /// 明确收窄：只允许组合根同步装配阶段的连接探活 / schema 守卫 / DDL
    /// 脚本调用。任何 async handler、仓储方法或业务请求路径一律走端口原生
    /// `.await`，不得经过此桥。
    fn startup_block_on<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        self.inner.startup_block_on(future)
    }

    pub fn health(&self) -> Result<()> {
        self.inner
            .health()
            .map_err(|e| PlatformError::Storage(format!("postgres health: {e}")))
    }

    /// 在专属 runtime 上执行一段多语句 DDL 脚本（simple query 协议，支持 `;` 分隔
    /// 与 `BEGIN/COMMIT`）。供服务端启动时幂等补齐身份域 PG 迁移；常规 PG schema
    /// 仍由 `scripts/pg_apply_root_migrations.sh` 预应用，并由 [`Self::require_objects`]
    /// / [`Self::require_columns`] 在打开连接时守卫。
    pub fn execute_script(&self, sql: &str) -> Result<()> {
        // Multi-instance startup runs the same idempotent DDL from every node.
        // Serialize each script with a transaction-scoped advisory lock on the
        // same connection and wrap it in one transaction: concurrent
        // CREATE TABLE/INDEX IF NOT EXISTS on PostgreSQL otherwise deadlock
        // against each other (observed when a second server starts while the
        // first is still ensuring its identity schema). The lock releases on
        // COMMIT or ROLLBACK, so a failed script cannot leak it.
        let sql = sql.to_owned();
        self.startup_block_on(async move {
            let mut conn = self.pool().acquire().await?;
            sqlx::query("BEGIN").execute(&mut *conn).await?;
            if let Err(err) =
                sqlx::query("SELECT pg_advisory_xact_lock(hashtext('wxlike_startup_ddl')::bigint)")
                    .execute(&mut *conn)
                    .await
            {
                let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                return Err(err);
            }
            match sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                .execute(&mut *conn)
                .await
            {
                Ok(_) => sqlx::query("COMMIT").execute(&mut *conn).await.map(|_| ()),
                Err(err) => {
                    let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
                    Err(err)
                }
            }
        })
        .map_err(|e| PlatformError::Storage(format!("postgres script: {e}")))
    }

    /// 启动期 schema 守卫：`public` 里必须存在快照中的每个表/视图。
    ///
    /// 表存在还不够：旧 schema 缺一列，服务能启动、第一条业务查询才炸。
    /// [`Self::require_columns`] 用同一份快照校验 `table.column`。
    pub fn require_objects(&self, names: &[String]) -> Result<()> {
        let missing: String = self
            .startup_block_on(
                sqlx::query_scalar::<_, String>(
                    "SELECT COALESCE(json_agg(name ORDER BY name), '[]')::text FROM unnest($1::text[]) AS name WHERE to_regclass('public.' || name) IS NULL",
                )
                .bind(names.to_vec())
                .fetch_one(self.pool()),
            )
            .map_err(|e| PlatformError::Storage(format!("postgres schema probe: {e}")))?;
        let missing: Vec<String> = serde_json::from_str(&missing)
            .map_err(|e| PlatformError::Storage(format!("postgres schema probe decode: {e}")))?;
        if missing.is_empty() {
            return Ok(());
        }
        Err(PlatformError::Storage(format!(
            "postgres schema incomplete: missing {} of {} objects: {}",
            missing.len(),
            names.len(),
            missing.join(", ")
        )))
    }

    /// 启动期列守卫：快照里的每个 `table.column` 都必须存在。
    ///
    /// 查询用 `information_schema.columns`，不依赖 PG 版本私有 catalog。
    /// 缺失列会直接拒绝启动，而不是把错误拖到第一次读写。
    pub fn require_columns(&self, required: &[String]) -> Result<()> {
        let missing: String = self
            .startup_block_on(
                sqlx::query_scalar::<_, String>(
                    "SELECT COALESCE(json_agg(pair ORDER BY pair), '[]')::text FROM unnest($1::text[]) AS pair WHERE NOT EXISTS ( SELECT 1 FROM information_schema.columns c WHERE c.table_schema = 'public' AND (c.table_name || '.' || c.column_name) = pair )",
                )
                .bind(required.to_vec())
                .fetch_one(self.pool()),
            )
            .map_err(|e| PlatformError::Storage(format!("postgres column probe: {e}")))?;
        let missing: Vec<String> = serde_json::from_str(&missing)
            .map_err(|e| PlatformError::Storage(format!("postgres column probe decode: {e}")))?;
        if missing.is_empty() {
            return Ok(());
        }
        let preview: Vec<&str> = missing.iter().take(20).map(String::as_str).collect();
        let more = missing.len().saturating_sub(preview.len());
        Err(PlatformError::Storage(format!(
            "postgres schema incomplete: missing {} of {} columns: {}{}",
            missing.len(),
            required.len(),
            preview.join(", "),
            if more > 0 {
                format!(" (+{more} more)")
            } else {
                String::new()
            }
        )))
    }
}

/// 共享、owned、可跨 `.await` 移动的存储连接句柄。
///
/// 枚举本身不带生命周期：SQLite 连接包在 `Arc<Mutex<_>>` 里，事务句柄包在
/// `Arc<tokio::sync::Mutex<_>>` 里；Clone 只增引用计数。普通 SQLite 操作在
/// 进入阻塞任务前先拿异步 `gate`，保证与事务互斥；`SqliteTx` 由外层 `with_tx`
/// 持 gate，句柄不再重复取。
#[derive(Clone)]
pub enum StorageConnection {
    Sqlite {
        conn: Arc<Mutex<Connection>>,
        gate: Arc<TokioMutex<()>>,
    },
    /// 事务内连接：外层 `with_tx` 已持有 gate 与事务边界。
    SqliteTx { conn: Arc<Mutex<Connection>> },
    /// PG 连接池句柄。无事务 repo 直接走池上的一条连接。
    Postgres(Arc<PostgresPool>),
    /// PG 事务内的同一条池连接；由 [`crate::Db::with_tx`] 持有。
    PostgresTx {
        conn: Arc<TokioMutex<PoolConnection<Postgres>>>,
    },
}

/// SQLite 阻塞任务：先在 async 侧取 gate（普通操作），再把 rusqlite 闭包
/// 丢到阻塞池执行；闭包产出 owned 值后回 async 线程。
pub(crate) async fn sqlite_blocking<T, F>(
    conn: Arc<Mutex<Connection>>,
    gate: Option<Arc<TokioMutex<()>>>,
    f: F,
) -> Result<T>
where
    F: FnOnce(&Connection) -> Result<T> + Send + 'static,
    T: Send + 'static,
{
    let _guard = match gate {
        Some(g) => Some(g.lock_owned().await),
        None => None,
    };
    let ran = tokio::task::spawn_blocking(move || {
        let guard = conn.lock().unwrap_or_else(PoisonError::into_inner);
        f(&guard)
    })
    .await;
    join_blocking(ran)
}

/// SQLite 单行查询：阻塞任务物化 owned 行，回 async 线程后再交映射闭包。
pub(crate) async fn sqlite_query_row(
    conn: Arc<Mutex<Connection>>,
    gate: Option<Arc<TokioMutex<()>>>,
    sql: String,
    params: Params,
) -> Result<OwnedRow> {
    sqlite_blocking(conn, gate, move |c| {
        let mut stmt = c.prepare(&sql)?;
        let n = stmt.column_count();
        let mut rows = stmt.query(params_from_iter(params.as_slice().iter()))?;
        let Some(row) = rows.next()? else {
            return Err(PlatformError::NotFound);
        };
        let mut vals = Vec::with_capacity(n);
        for i in 0..n {
            vals.push(port::sqlite_value(row.get_ref(i)?));
        }
        Ok(OwnedRow::Sqlite(vals))
    })
    .await
}

/// SQLite 多行查询：阻塞任务物化全部 owned 行，回 async 线程后再交映射闭包。
pub(crate) async fn sqlite_blocking_rows(
    conn: Arc<Mutex<Connection>>,
    gate: Option<Arc<TokioMutex<()>>>,
    sql: String,
    params: Params,
) -> Result<Vec<OwnedRow>> {
    sqlite_blocking(conn, gate, move |c| {
        let mut stmt = c.prepare(&sql)?;
        let n = stmt.column_count();
        let mut rows = stmt.query(params_from_iter(params.as_slice().iter()))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let mut vals = Vec::with_capacity(n);
            for i in 0..n {
                vals.push(port::sqlite_value(row.get_ref(i)?));
            }
            out.push(OwnedRow::Sqlite(vals));
        }
        Ok(out)
    })
    .await
}

/// 存储端口。`Db` 持有具体实现（`SqliteStorage` / `PgStorage`）。
pub trait Storage: Send + Sync {
    /// 方言（占位符/名称）。
    fn dialect(&self) -> StorageDialect;

    /// 探活：`SELECT 1`。连接不可用时返回受控错误，不 panic。
    fn health(&self) -> Result<()>;

    /// 连接/事务入口：返回 owned 可克隆句柄。
    fn acquire(&self) -> StorageConnection;
}

/// SQLite 存储：连接创建、pragma、慢查询日志、探活、schema 迁移。
#[derive(Clone, Debug)]
pub struct SqliteStorage {
    profile: StorageProfile,
    inner: Arc<Mutex<Connection>>,
    gate: Arc<TokioMutex<()>>,
}

impl SqliteStorage {
    /// 按 profile 打开连接。`path` 参数是权威（`None` = 内存库）。
    ///
    /// PG profile 本步不实现：返回受控错误，不 panic、不 `todo!()`。
    pub fn open(profile: StorageProfile, path: Option<&str>) -> Result<Self> {
        if profile.dialect() != StorageDialect::Sqlite {
            return Err(PlatformError::Storage(format!(
                "postgres profile 尚未实现（G00-04 S2）：{profile}"
            )));
        }
        let mut conn = open_sqlite(path)?;
        configure_sqlite(&mut conn)?;
        let storage = Self {
            profile,
            inner: Arc::new(Mutex::new(conn)),
            gate: Arc::new(TokioMutex::new(())),
        };
        // 打开即探活：连接真的能跑 `SELECT 1` 才交给调用方，避免把"连不上"
        // 拖到第一次业务查询才暴露。
        storage.health()?;
        // schema 演进：迁移链随打开路径一起归到存储端口（G00-04 S2）。
        storage.run_all()?;
        tracing::debug!(
            dialect = storage.dialect().name(),
            profile = %storage.profile,
            "storage ready"
        );
        Ok(storage)
    }

    /// SQLite 维护段（启动迁移 / 停机 checkpoint）：闭包在存储层内部取守卫，
    /// 守卫不离开存储层，调用方拿不到跨 `.await` 的 `MutexGuard`。
    pub(crate) fn with_conn<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T>,
    {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard)
    }

    /// 停机 WAL checkpoint：守卫与重试循环都在存储层内部，不向外暴露同步锁入口。
    ///
    /// 停机时 worker 循环内可能仍有 detached `spawn_blocking` 短写段在途；
    /// `wal_checkpoint(TRUNCATE)` 遇写者占用返回 busy=1，这里有限重试等待写者
    /// 释放（等价等在途写落盘后再截断）。超时仍忙则记录并继续关闭（WAL 下次
    /// 启动重放，不阻塞停机）。错误只记录、不上抛：关闭路径不该因磁盘问题卡住。
    pub(crate) fn checkpoint_wal(&self) -> Result<()> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let outcome = self.with_conn(|c| {
                let busy = c
                    .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                        r.get::<_, i64>(0)
                    })
                    .map_err(PlatformError::from)?;
                Ok(busy)
            });
            match outcome {
                Ok(0) => return Ok(()),
                Ok(1) => {
                    if std::time::Instant::now() >= deadline {
                        tracing::warn!("WAL checkpoint 等待写者超时（继续关闭，WAL 下次启动重放）");
                        return Ok(());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Ok(other) => {
                    tracing::warn!("WAL checkpoint 异常 busy={other}（继续关闭）");
                    return Ok(());
                }
                Err(err) => {
                    tracing::warn!(%err, "WAL checkpoint 失败（继续关闭）");
                    return Ok(());
                }
            }
        }
    }

    #[must_use]
    pub fn profile(&self) -> &StorageProfile {
        &self.profile
    }

    /// ADR-28: run one synchronous SQLite critical section on the blocking pool.
    ///
    /// The `Mutex<Connection>` guard is acquired *inside* the closure and
    /// dropped there, so a caller cannot carry a guard — or an open transaction
    /// — back across an `await`. The whole transaction has to fit in `f`, which
    /// is exactly the point: moving the thread must not move the atomic boundary.
    pub async fn blocking<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        let ran = tokio::task::spawn_blocking(move || {
            let mut conn = inner.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut conn)
        })
        .await;
        join_blocking(ran)
    }

    pub(crate) fn gate(&self) -> Arc<TokioMutex<()>> {
        Arc::clone(&self.gate)
    }

    pub(crate) fn inner(&self) -> Arc<Mutex<Connection>> {
        Arc::clone(&self.inner)
    }
}

/// 建连接：`None` 是内存库；文件路径先建父目录，再交给 SQLite。
fn open_sqlite(path: Option<&str>) -> Result<Connection> {
    let Some(p) = path else {
        return Ok(Connection::open_in_memory()?);
    };
    ensure_parent_dir(p)?;
    Ok(Connection::open(p)?)
}

fn ensure_parent_dir(path: &str) -> Result<()> {
    if let Some(dir) = std::path::Path::new(path).parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    Ok(())
}

/// 连接级设置：WAL、外键、忙等，以及慢查询 trace；必须在迁移链之前完成。
fn configure_sqlite(conn: &mut Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;
        PRAGMA busy_timeout = 5000;
        "#,
    )?;
    // WP-13 slow-query log: SQLite itself times every statement, so the
    // threshold applies to what actually ran, not to lock acquisition.
    //
    // rusqlite 0.41: `Connection::profile` was removed. The replacement is
    // `trace_v2` with an event-code mask — we register only
    // `SQLITE_TRACE_PROFILE` (statement-finished events), so the callback
    // fires once per completed statement with its wall time.
    //
    // The callback signature changed from `fn(&str, Duration)` to
    // `FnMut(TraceEvent<'_>)`; we extract the SQL text from `StmtRef::sql()`
    // and the duration from the `Profile` variant.
    conn.trace_v2(
        rusqlite::trace::TraceEventCodes::SQLITE_TRACE_PROFILE,
        Some(slow_sql_log_v2),
    )?;
    Ok(())
}

/// SQLite 参考快照里的全部业务对象名（割接导入器 reviewed catalog 夹具，单份
/// 真值，位于 `composition/data-import/inventory/sqlite_snapshot.txt`）。PG 启动时
/// 必须能在 `public` schema 里找到同名表/视图；少一个就说明迁移没跑全或连错了
/// 库，直接拒绝启动。
const REQUIRED_PG_OBJECTS: &str =
    include_str!("../../../composition/data-import/inventory/sqlite_snapshot.txt");

/// 引擎自己的记账表：SQLite 有（M-01 的迁移版本表），PG 侧没有同名对象，
/// 也不该有——PG 的迁移账本归 `pg-migration`/导入控制表管。启动校验与
/// `pg_schema_parity` 守卫都必须跳过它，否则 PG profile 永远起不来。
pub const ENGINE_BOOKKEEPING_TABLES: &[&str] = &["schema_migrations"];

/// **本机态 / 操作态**表：SQLite 侧只存在于用户设备（或同一台机器上多进程共享
/// 的同一个 SQLite 库），不参与平台快照启动守卫与 `tests/pg_schema_parity.rs` 的
/// 同名对象校验。
///
/// `session_unread_flag` / `session_local_delete` 曾在本豁免清单内；#571 方向 2 已为
/// 它们补 PG 物理表（G03 `0003` / M030）并从本清单移除：`PgMessageStore::conversations`
/// 直接 LEFT JOIN 读取手动未读基线叠加与本机删除恢复窗口过滤，故 PG 启动守卫与
/// `pg_schema_parity` 现在要求这两张表存在。割接导入器
/// （`composition/data-import/wximport/plan.py` 的 `DEFAULT_SKIP`）仍把它们列为
/// 设备本地行拷贝跳过项——那是数据割接策略（不批量拷贝设备本地视图状态），与运行期 PG
/// parity 豁免相互独立，不强制与本常量逐字一致。
///
/// 启动期 schema 守卫（本文件 `required_pg_objects` / `required_pg_columns`）与
/// `tests/pg_schema_parity.rs` 共用本常量；导入器 skip 清单是独立的割接策略。
pub const DEVICE_LOCAL_TABLES: &[&str] = &[
    "identity_qr_create_counter",
    "identity_sms_resend_cooldown",
    "local_history_cursor",
    "local_history_message",
    "local_history_retention",
];

/// **服务端运行期状态表**：服务端信令域的实时状态机（一通电话一行
/// `ringing→accepted→ended/...`），生命周期等于单次通话，终态后没有列表/历史
/// 读 API；PG 侧没有同名对象（PG 通话历史是异名异构的 G09 `calls` 表，由 RTC
/// `CallRecordSink` 写）。它不是割接行拷贝源，PG profile 启动守卫与
/// `pg_schema_parity` 都必须豁免。与 [`DEVICE_LOCAL_TABLES`]（设备本机态）语义
/// 不同，单独成单；导入器侧对应 `RUNTIME_STATE_TABLES`（A1 裁决）。
pub const SERVER_RUNTIME_TABLES: &[&str] = &["call_session"];

/// 该对象是否需要在 PG 侧存在同名表/视图。
fn needs_pg_counterpart(table: &str) -> bool {
    !ENGINE_BOOKKEEPING_TABLES.contains(&table)
        && !DEVICE_LOCAL_TABLES.contains(&table)
        && !SERVER_RUNTIME_TABLES.contains(&table)
}

fn required_pg_objects() -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for line in REQUIRED_PG_OBJECTS.lines() {
        if let Some((table, _column)) = line.split_once('.') {
            if !table.is_empty() && needs_pg_counterpart(table) {
                names.insert(table.to_string());
            }
        }
    }
    names.into_iter().collect()
}

fn required_pg_columns() -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    for line in REQUIRED_PG_OBJECTS.lines() {
        if let Some((table, rest)) = line.split_once('.') {
            if let Some(column) = rest.split_whitespace().next() {
                if !table.is_empty() && !column.is_empty() && needs_pg_counterpart(table) {
                    names.insert(format!("{table}.{column}"));
                }
            }
        }
    }
    names.into_iter().collect()
}

/// PostgreSQL 存储实现：池 + 专属 runtime，打开时探活并校验 schema。
pub struct PgStorage {
    profile: StorageProfile,
    pool: Arc<PostgresPool>,
}

impl PgStorage {
    pub fn open(profile: StorageProfile) -> Result<Self> {
        let StorageProfile::Postgres { url } = &profile else {
            return Err(PlatformError::Storage(format!(
                "PgStorage 只接受 postgres profile：{profile}"
            )));
        };
        let pool = PostgresPool::open(url)?;
        Self::with_pool(profile, pool)
    }

    /// 从组合根显式注入的共享池构造，复用同一 `PgPool` 与同步桥 runtime。
    pub fn with_shared(
        profile: StorageProfile,
        shared: wxlike_pg_runtime::SharedPg,
    ) -> Result<Self> {
        if !matches!(profile, StorageProfile::Postgres { .. }) {
            return Err(PlatformError::Storage(format!(
                "PgStorage 只接受 postgres profile：{profile}"
            )));
        }
        Self::with_pool(profile, PostgresPool::from_shared(shared))
    }

    fn with_pool(profile: StorageProfile, pool: PostgresPool) -> Result<Self> {
        pool.require_objects(&required_pg_objects())?;
        pool.require_columns(&required_pg_columns())?;
        Ok(Self {
            pool: Arc::new(pool),
            profile,
        })
    }

    #[must_use]
    pub fn pool(&self) -> &PostgresPool {
        &self.pool
    }

    pub(crate) fn pool_arc(&self) -> Arc<PostgresPool> {
        Arc::clone(&self.pool)
    }

    #[must_use]
    pub fn profile(&self) -> &StorageProfile {
        &self.profile
    }
}

impl Storage for PgStorage {
    fn dialect(&self) -> StorageDialect {
        StorageDialect::Postgres
    }

    fn health(&self) -> Result<()> {
        self.pool.health()
    }

    fn acquire(&self) -> StorageConnection {
        StorageConnection::Postgres(Arc::clone(&self.pool))
    }
}

impl Storage for SqliteStorage {
    fn dialect(&self) -> StorageDialect {
        StorageDialect::Sqlite
    }

    fn health(&self) -> Result<()> {
        self.with_conn(|c| {
            c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
                .map(|_| ())
                .map_err(PlatformError::from)
        })
    }

    fn acquire(&self) -> StorageConnection {
        StorageConnection::Sqlite {
            conn: self.inner(),
            gate: self.gate(),
        }
    }
}

/// A blocking task that panicked or was cancelled is an internal failure, not a
/// client error: the SQL either completed or did not, and the caller cannot
/// retry it by fixing its input.
pub(crate) fn join_blocking<T: Send>(
    ran: std::result::Result<Result<T>, tokio::task::JoinError>,
) -> Result<T> {
    ran.map_err(|err| PlatformError::Internal(format!("blocking db task failed: {err}")))?
}

/// Statements slower than this land in the log with their text (truncated).
const SLOW_SQL_MS: u64 = 100;

/// Trace callback for rusqlite 0.41+ (`trace_v2`). Replaces the old
/// `Connection::profile` hook. Only registered for `SQLITE_TRACE_PROFILE`
/// events, so this fires once per completed statement.
///
/// The callback receives a `TraceEvent` enum; we match on `Profile` to get the
/// statement reference and its elapsed `Duration`.
fn slow_sql_log_v2(event: rusqlite::trace::TraceEvent<'_>) {
    if let rusqlite::trace::TraceEvent::Profile(stmt_ref, elapsed) = event {
        if elapsed.as_millis() >= SLOW_SQL_MS as u128 {
            let text: String = stmt_ref.sql().chars().take(160).collect();
            tracing::warn!(elapsed_ms = elapsed.as_millis() as u64, stmt = %text, "slow sql");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn profile_defaults_to_sqlite() {
        let p = StorageProfile::parse(None, None, None).unwrap();
        assert_eq!(p, StorageProfile::Sqlite { path: None });
        assert_eq!(p.dialect(), StorageDialect::Sqlite);
    }

    #[tokio::test]
    async fn profile_explicit_sqlite_keeps_path() {
        let p = StorageProfile::parse(Some("sqlite"), None, Some("/tmp/wxlike.db")).unwrap();
        let StorageProfile::Sqlite { path } = p else {
            panic!("expected sqlite profile");
        };
        assert_eq!(path, Some(PathBuf::from("/tmp/wxlike.db")));
        // ":memory:" 归一成 None（内存库没有路径）
        let mem = StorageProfile::parse(Some("sqlite"), None, Some(":memory:")).unwrap();
        assert_eq!(mem, StorageProfile::Sqlite { path: None });
    }

    #[tokio::test]
    async fn profile_postgres_needs_url() {
        let url = "postgresql://u:p@localhost:5432/wxlike";
        let p = StorageProfile::parse(Some("postgres"), Some(url), None).unwrap();
        assert_eq!(p.dialect(), StorageDialect::Postgres);
        let StorageProfile::Postgres { url } = p else {
            panic!("expected postgres profile");
        };
        assert_eq!(url, "postgresql://u:p@localhost:5432/wxlike");

        // 缺 DSN / 空白 DSN 必须受控报错
        for bad in [None, Some(""), Some("   ")] {
            assert!(
                matches!(
                    StorageProfile::parse(Some("postgres"), bad, None),
                    Err(PlatformError::Storage(_))
                ),
                "postgres 缺 DSN 必须报错，实际 {bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn profile_rejects_unknown_storage() {
        assert!(matches!(
            StorageProfile::parse(Some("mysql"), None, None),
            Err(PlatformError::Storage(_))
        ));
        assert!(matches!(
            StorageProfile::parse(Some(" SQLite "), None, None),
            Ok(StorageProfile::Sqlite { path: None })
        ));
    }

    #[tokio::test]
    async fn dialect_placeholders_and_names() {
        assert_eq!(StorageDialect::Sqlite.placeholder(1), "?1");
        assert_eq!(StorageDialect::Sqlite.placeholder(3), "?3");
        assert_eq!(StorageDialect::Postgres.placeholder(1), "$1");
        assert_eq!(StorageDialect::Postgres.placeholder(3), "$3");
        assert_eq!(StorageDialect::Sqlite.name(), "sqlite");
        assert_eq!(StorageDialect::Postgres.name(), "postgres");
    }

    #[tokio::test]
    async fn sqlite_storage_health_and_port_entry() {
        let storage = SqliteStorage::open(StorageProfile::Sqlite { path: None }, None).unwrap();
        assert_eq!(storage.dialect(), StorageDialect::Sqlite);
        storage.health().unwrap();

        // 端口入口交出 owned SQLite 句柄，且端口能跑 SQL。
        let conn = storage.acquire();
        let n: i64 = conn
            .query_row("SELECT 1", Params::new(vec![]), |r| r.get(0))
            .await
            .unwrap();
        assert_eq!(n, 1);
    }

    #[tokio::test]
    async fn postgres_profile_is_a_controlled_error_not_a_panic() {
        let profile = StorageProfile::Postgres {
            url: "postgresql://localhost/wxlike".into(),
        };
        let err = SqliteStorage::open(profile, None).unwrap_err();
        assert!(matches!(err, PlatformError::Storage(_)));
        assert!(
            err.to_string().contains("postgres profile 尚未实现"),
            "错误文案要说明是未实现，实际：{err}"
        );
    }

    #[tokio::test]
    async fn required_pg_objects_cover_every_snapshot_table() {
        let objects = required_pg_objects();
        assert!(objects.len() >= 100, "快照表数异常：{}", objects.len());
        for required in ["users", "sessions", "conversation_event", "identity_job"] {
            assert!(
                objects.contains(&required.to_string()),
                "快照缺少关键对象 {required}"
            );
        }
        let mut deduped = objects.clone();
        deduped.dedup();
        assert_eq!(deduped, objects, "表名必须去重且有序");
    }

    #[tokio::test]
    async fn engine_bookkeeping_tables_are_not_required_from_postgres() {
        // M-01 的版本表是 SQLite 自己的账本：PG profile 不该去找它，
        // 打开 PG 时必然"缺表"。
        assert!(!required_pg_objects().contains(&"schema_migrations".to_string()));
        assert!(!required_pg_columns()
            .iter()
            .any(|c| c.starts_with("schema_migrations.")));
        assert!(required_pg_objects().contains(&"users".to_string()));
    }

    #[tokio::test]
    async fn server_runtime_tables_are_not_required_from_postgres() {
        // call_session 是服务端通话信令运行期状态机（A1），PG 侧无同名落点，
        // 启动守卫与 pg_schema_parity 都必须豁免；group_mentions 有 PG 落点，
        // 不得加入豁免。
        assert!(!required_pg_objects().contains(&"call_session".to_string()));
        assert!(!required_pg_columns()
            .iter()
            .any(|c| c.starts_with("call_session.")));
        assert!(required_pg_objects().contains(&"group_mentions".to_string()));
        assert!(SERVER_RUNTIME_TABLES.contains(&"call_session"));
    }

    #[tokio::test]
    async fn required_pg_columns_cover_every_snapshot_column() {
        let columns = required_pg_columns();
        // #684 删除旧 wallets/ledger/redpackets/reconcile_runs 后快照 730→691 列。
        assert!(columns.len() >= 690, "快照列数异常：{}", columns.len());
        for required in [
            "users.id",
            "conversation_event.conv_id",
            "identity_job.status",
        ] {
            assert!(
                columns.contains(&required.to_string()),
                "快照缺少关键列 {required}"
            );
        }
        let mut deduped = columns.clone();
        deduped.dedup();
        assert_eq!(deduped, columns, "列名必须去重且有序");
    }
}
