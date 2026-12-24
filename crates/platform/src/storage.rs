//! 存储端口（G00-04 S2 第一步）：把"用哪种存储、怎么连、怎么探活"从 `Db` 里
//! 抽出来，为 SQLite → PostgreSQL 割接留一个唯一入口。
//!
//! # 为什么这一步端口没有完全屏蔽 rusqlite
//!
//! `crates/platform/src/domain/repo/*.rs` 最早有 12 个 feature 文件、共 51 个函数
//! 直接吃 `&rusqlite::Connection`。本波分批迁移后，已有 32 个仓库、353 个函数
//! 改吃 [`StorageConnection`]；尚未迁移的函数仍保留旧签名，靠 `sqlite()` /
//! `sqlite_borrow()` 在同一连接上过渡。因此端口当前仍做三件事：
//!
//! 1. [`StorageProfile`]：从 env 解析"用哪种存储"，非法值受控报错；
//! 2. [`StorageDialect`]：提供方言差异（占位符 `?1` vs `$1`），供后续 repo 改造；
//! 3. [`Storage`] / [`SqliteStorage`]：负责连接创建、pragma、慢查询日志、探活、
//!    schema 迁移（G00-04 S2 把 `Db::open` 的迁移链一并归入存储端口）。
//!
//! `Db` 继续通过 [`SqliteStorage::lock`] 拿到 `MutexGuard<Connection>`，所以既有
//! `db.lock()` / `db.blocking()` 与全部调用方零改动。PG 实现落地、repo 改造把
//! `&Connection` 换成本端口后，rusqlite 才会被挡在端口后面。
//!
//! # env 命名
//!
//! * `WXLIKE_STORAGE`：`sqlite`（缺省）/ `postgres`。非法值 → [`PlatformError::Storage`]。
//! * `WXLIKE_PG_URL`：`WXLIKE_STORAGE=postgres` 时的 DSN（sqlx 风格 URL）。
//!   没有复用 `WXLIKE_DB`：那是 SQLite **文件路径**，让它同时承载 URL 会使得
//!   "切了 profile 忘了改 WXLIKE_DB" 静默把 `/data/wxlike.db` 当 DSN 解析。
//!   专用变量让割接是显式的。
//! * `WXLIKE_DB`：仍只表示 SQLite 路径，镜像进 [`StorageProfile::Sqlite`]，
//!   供后续 `composition/storage-profile.rs` 使用；[`crate::Db::open`] 的
//!   `path` 参数仍是权威（`None` 永远是内存库，`Platform::in_memory()` 不能因为
//!   设了 `WXLIKE_DB` 就悄悄写成文件库）。

use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;
use sqlx::pool::PoolConnection;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Postgres};

use crate::error::{PlatformError, Result};

// G00-02 纯移动拆分：全部建表 SQL 移至子模块 db/schema.rs（内容与 main
// 提交态逐字节一致）。G00-04 S2：随迁移链一起归到存储端口。
mod migrate;
pub(crate) mod pg_upsert;
pub(crate) mod port;
pub(crate) mod sql_port;

// #684 3B-2f：`params!` 与存储行扩展供 server 关系挂载仓储复用，提升为 `pub`。
// `params!` 以 `#[macro_export]` 定义在 port.rs，落在 crate 根后在此再导出到 `storage`。
pub use crate::params;
pub use port::{OptionalExt, StorageRow};
pub use port::{Param, Params, ToParam};
#[path = "db/schema.rs"]
mod schema;

/// 方言：SQL 占位符与名称的差异都在这里，后续 repo 改造只读这一个类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageDialect {
    Sqlite,
    Postgres,
}

impl StorageDialect {
    /// 日志/文档里用的名字（与 `WXLIKE_STORAGE` 的取值一致）。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            StorageDialect::Sqlite => "sqlite",
            StorageDialect::Postgres => "postgres",
        }
    }

    /// 第 `index` 个绑定占位符（1 起，SQL 惯例）。
    ///
    /// SQLite：`?1` / `?2`（既有 repo 的写法）；PostgreSQL：`$1` / `$2`。
    #[must_use]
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
        // 但拼写错误（`sqlte`）仍然报错，不做模糊匹配。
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

/// PostgreSQL 连接句柄（G00-04 S2 的第二段）。
///
/// 现有 `Db` 与仍在迁移中的 repo 批次还只认 `&rusqlite::Connection`，所以这里**不是**
/// `Db` 的替代，而是给新端口（`PostgresUsersRepo` / `PostgresSessionsRepo`）
/// 用的连接池。等 repo 全量改造时，再让 `Db` 持有它并统一 `acquire()` 的返回类型。
///
/// 端口方法目前是同步 trait；sqlx 是异步 API，所以这里在专属 runtime 上
/// `block_on`。生产调用点经 `Db::offload_port` / `Db::blocking` 的 `spawn_blocking`
/// 线程进入（普通线程，走零额外线程的直连路径）；[`PostgresPool::block_on`] 也兼容
/// 在 tokio multi-thread runtime 内被直接调用（`block_in_place` 路径）与
/// current-thread runtime（scoped 线程兜底，见 `block_on_dedicated`）。async 任务里
/// 直接调同步 repo 仍会占用 worker，生产路径应优先走 `Db::offload_port`。
///
/// `Clone` 是廉价的：`PgPool` 与 `Arc<Runtime>` 都只增引用计数，共享同一连接池
/// 与同一专属 runtime。admin commerce 的 PG 仓储（#669 P0）据此复用平台池，
/// 不再为每个仓储实例新建多线程 runtime。
#[derive(Clone)]
pub struct PostgresPool {
    pool: PgPool,
    runtime: Arc<tokio::runtime::Runtime>,
}

/// 同步阻塞桥：把一个 future 驱动到**专属** [`tokio::runtime::Runtime`] 上，
/// 兼容普通线程、tokio multi-thread 与 current-thread runtime 三种调用上下文。
///
/// # 分流策略（fail-safe，不 panic、不嵌套 runtime、不每次起线程）
///
/// * 无当前 runtime（`Handle::try_current` 为 `Err`，即生产 `spawn_blocking`
///   线程或同步 `#[test]`）：直接 `runtime.block_on(future)`，零额外线程。
/// * 当前在 **multi-thread** runtime 的 worker 上：用
///   [`tokio::task::block_in_place`] 把当前 worker 临时切到阻塞区，再在专属
///   runtime 上 `block_on`。`block_in_place` 会先 `exit_runtime` 退出调用方
///   runtime 的进入上下文，因此在**另一个**专属 runtime 上 `block_on` 不会触发
///   "Cannot start a runtime from within a runtime"；也不再像旧实现那样每条 SQL
///   都 `std::thread::scope` 新起一个 OS 线程（#652 HIGH 5 线程风暴）。
/// * 当前在 **current-thread** runtime（`runtime_flavor() == CurrentThread`，
///   典型为默认 `#[tokio::test]`）：`block_in_place` 在此 flavor 会 panic，
///   只能走必要的 fail-safe 线程桥——在 [`std::thread::scope`] 里起一条临时
///   线程驱动专属 runtime，调用线程 `join` 等待。这是测试 / current-thread
///   兜底；生产 multi-thread 路径不经过这里。scoped 线程允许借用调用栈上的非
///   `'static` 数据（如 `&PgPool`、`&mut PgConnection`），无需把 future 克隆成
///   `'static`；调用方线程阻塞在 std `join` 上、不轮询调用方 runtime，因此
///   current-thread 下也不会与被冻结的 executor 死锁。
fn block_on_dedicated<F>(runtime: &tokio::runtime::Runtime, future: F) -> F::Output
where
    F: Future + Send,
    F::Output: Send,
{
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        // 无 runtime：spawn_blocking 线程 / 同步测试线程，直接驱动专属 runtime。
        return runtime.block_on(future);
    };
    if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
        // multi-thread worker：block_in_place 退出调用方 runtime 上下文后，
        // 在专属 runtime 上阻塞驱动；不嵌套 runtime、不新建 OS 线程。
        return tokio::task::block_in_place(|| runtime.block_on(future));
    }
    // current-thread 兜底：block_in_place 不可用，scoped 线程桥驱动专属 runtime。
    std::thread::scope(|scope| {
        scope
            .spawn(|| runtime.block_on(future))
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

impl PostgresPool {
    /// 打开连接池并跑一次 `SELECT 1`。`url` 是 sqlx 风格 DSN。
    pub fn open(url: &str) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| PlatformError::Storage(format!("postgres runtime: {e}")))?;
        let pool = runtime
            .block_on(async { PgPoolOptions::new().max_connections(8).connect(url).await })
            .map_err(|e| PlatformError::Storage(format!("postgres connect: {e}")))?;
        let this = Self {
            pool,
            runtime: Arc::new(runtime),
        };
        this.health()?;
        Ok(this)
    }

    #[must_use]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 在专属 runtime 上执行一个 sqlx future。
    ///
    /// 分流：无 runtime 直连；multi-thread runtime 走 `block_in_place`；
    /// current-thread runtime 走 scoped 线程兜底。详见 `block_on_dedicated`。
    /// future 与输出都要求 `Send`：sqlx 查询 future 与 `()` 均满足。
    pub fn block_on<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        block_on_dedicated(&self.runtime, future)
    }

    pub fn health(&self) -> Result<()> {
        self.block_on(async { sqlx::query("SELECT 1").execute(&self.pool).await })
            .map(|_| ())
            .map_err(|e| PlatformError::Storage(format!("postgres health: {e}")))
    }

    /// 在专属 runtime 上执行一段多语句 DDL 脚本（simple query 协议，支持 `;` 分隔
    /// 与 `BEGIN/COMMIT`）。供服务端启动时幂等补齐身份域 PG 迁移；常规 PG schema
    /// 仍由 `scripts/pg_apply_migrations.sh` 预应用，并由 [`Self::require_objects`]
    /// / [`Self::require_columns`] 在打开连接时守卫。
    pub fn execute_script(&self, sql: &str) -> Result<()> {
        self.block_on(sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&self.pool))
            .map(|_| ())
            .map_err(|e| PlatformError::Storage(format!("postgres script: {e}")))
    }

    /// 启动期 schema 守卫：`public` 里必须存在快照中的每个表/视图。
    ///
    /// 表存在还不够：旧 schema 缺一列，服务能启动、第一条业务查询才炸。
    /// [`Self::require_columns`] 用同一份快照校验 `table.column`。
    pub fn require_objects(&self, names: &[String]) -> Result<()> {
        let missing: String = self
            .block_on(
                sqlx::query_scalar::<_, String>(
                    "SELECT COALESCE(json_agg(name ORDER BY name), '[]')::text FROM unnest($1::text[]) AS name WHERE to_regclass('public.' || name) IS NULL",
                )
                .bind(names.to_vec())
                .fetch_one(&self.pool),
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
            .block_on(
                sqlx::query_scalar::<_, String>(
                    "SELECT COALESCE(json_agg(pair ORDER BY pair), '[]')::text FROM unnest($1::text[]) AS pair WHERE NOT EXISTS ( SELECT 1 FROM information_schema.columns c WHERE c.table_schema = 'public' AND (c.table_name || '.' || c.column_name) = pair )",
                )
                .bind(required.to_vec())
                .fetch_one(&self.pool),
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

    /// 在**同一条**池连接上开事务，闭包同步执行，结束显式 COMMIT / ROLLBACK。
    ///
    /// 这里刻意不用一个外层 `block_on` 包住整个闭包：闭包里的 repo 仍会逐条
    /// 用 `PostgresPool::block_on` 执行语句，外层再包会嵌套 runtime 并死锁。
    /// PG 的事务状态属于那条连接本身，所以逐条 `block_on` 之间事务仍然有效。
    pub fn with_tx<T>(
        &self,
        body: impl for<'b> FnOnce(&StorageConnection<'b>) -> Result<T>,
    ) -> Result<T> {
        let mut conn = self
            .block_on(async { self.pool.acquire().await })
            .map_err(pg_bridge_error)?;
        if let Err(begin_err) = self.block_on(sqlx::query("BEGIN").execute(&mut *conn)) {
            // BEGIN 失败也要在 Tokio 上下文归还连接，避免裸 drop 触发 sqlx panic（#635 P2）。
            self.return_pool_connection(conn);
            return Err(pg_bridge_error(begin_err));
        }
        let tx = Mutex::new(conn);
        let port = StorageConnection::PostgresTx {
            conn: &tx,
            pool: self,
        };
        // 捕获闭包 panic：保证事务连接被 ROLLBACK 并在 Tokio 上下文归还池，
        // 而不是在 unwind 中于无 runtime 的线程 drop（#635 P2）。panic 清理后原样恢复。
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body(&port)));
        drop(port);
        // 无论正常返回还是 panic，都把连接从 Mutex 取出。毒锁只用于取出连接做
        // 清理（#657：不把毒锁恢复当业务成功）；panic 路径随后原样 resume。
        let mut conn = match tx.into_inner() {
            Ok(c) => c,
            Err(poisoned) => poisoned.into_inner(),
        };
        match outcome {
            Ok(out) => {
                let result = self.finish_tx(&mut conn, out);
                self.return_pool_connection(conn);
                result
            }
            Err(payload) => {
                // 闭包 panic：尽力 ROLLBACK，再在 runtime 上下文归还连接，随后恢复 panic。
                self.rollback_after_panic(&mut conn);
                self.return_pool_connection(conn);
                std::panic::resume_unwind(payload);
            }
        }
    }

    /// 归还池连接：`PoolConnection` 的 Drop 会 `rt::spawn` 归还，必须在 Tokio
    /// 上下文内 drop，否则 sqlx 会 panic（#635 P2）。
    fn return_pool_connection(&self, conn: PoolConnection<Postgres>) {
        self.block_on(async move { drop(conn) });
    }

    /// 事务收尾：业务 `Ok` → COMMIT；业务 `Err` → ROLLBACK。
    ///
    /// * COMMIT 失败时显式再发一次 ROLLBACK 兜底（PG 在 COMMIT 报错后通常已中止
    ///   事务，但不能依赖连接归还时的隐式清理）；ROLLBACK 自身失败只记录日志，
    ///   **保留原始 COMMIT 错误**，不吞掉、不替换。
    /// * 业务 `Err` 时执行 ROLLBACK；ROLLBACK 失败只记录，**不覆盖原业务错误**。
    fn finish_tx<T>(&self, conn: &mut PoolConnection<Postgres>, outcome: Result<T>) -> Result<T> {
        match outcome {
            Ok(value) => {
                if let Err(commit_err) = self.block_on(sqlx::query("COMMIT").execute(&mut **conn)) {
                    let rollback = self.block_on(sqlx::query("ROLLBACK").execute(&mut **conn));
                    if let Err(rb_err) = rollback {
                        tracing::warn!(error = %rb_err, "postgres ROLLBACK after failed COMMIT");
                    }
                    return Err(pg_bridge_error(commit_err));
                }
                Ok(value)
            }
            Err(business_err) => {
                let rollback = self.block_on(sqlx::query("ROLLBACK").execute(&mut **conn));
                if let Err(rb_err) = rollback {
                    tracing::warn!(error = %rb_err, "postgres ROLLBACK failed after business error");
                }
                Err(business_err)
            }
        }
    }

    /// panic 路径的尽力 ROLLBACK：失败只记录，随后由调用方 resume 原 panic。
    fn rollback_after_panic(&self, conn: &mut PoolConnection<Postgres>) {
        if let Err(rb_err) = self.block_on(sqlx::query("ROLLBACK").execute(&mut **conn)) {
            tracing::warn!(error = %rb_err, "postgres ROLLBACK after panic");
        }
    }
}

fn pg_bridge_error(e: sqlx::Error) -> PlatformError {
    PlatformError::Storage(format!("postgres: {e}"))
}

/// 连接/事务入口：SQLite 交出旧守卫，PG 交出连接池句柄。
///
/// 为什么还不完全屏蔽 rusqlite：repo 层仍在分批迁移，未迁移的函数直接吃
/// `&Connection`，所以 SQLite 变体只能包 `MutexGuard<'_, Connection>`。等 repo
/// 全量迁移完，`Postgres` 变体再收窄成 sqlx 事务，这个枚举才真正把方言差异挡在端口后面。
pub enum StorageConnection<'a> {
    Sqlite(MutexGuard<'a, Connection>),
    /// 事务内的借用：`with_tx` 闭包只给 `&Transaction`，repo 要能用同一组
    /// 端口签名，就必须有一个不拥有守卫、也不要求 `&mut` 的 SQLite 变体。
    SqliteTx(&'a Connection),
    /// PG 连接池句柄。无事务 repo 直接走池上的一条连接。
    Postgres(&'a PostgresPool),
    /// PG 事务内的同一条池连接；由 `PostgresPool::with_tx` 持有。
    /// 语句仍逐条 `block_on`，但 PG 事务状态属于这条连接，跨调用保持。
    PostgresTx {
        conn: &'a Mutex<PoolConnection<Postgres>>,
        pool: &'a PostgresPool,
    },
}

impl<'a> StorageConnection<'a> {
    /// 当前后端方言：同一份端口 SQL 遇到表名/列名差异时据此分派。
    pub(crate) fn dialect(&self) -> StorageDialect {
        match self {
            Self::Sqlite(_) | Self::SqliteTx(_) => StorageDialect::Sqlite,
            Self::Postgres(_) | Self::PostgresTx { .. } => StorageDialect::Postgres,
        }
    }

    /// 从已借出的 `&Connection` 构造端口值，用于仍以旧签名接收连接的
    /// repo 内部再调用已迁移的端口函数。
    pub(crate) fn sqlite_borrow(conn: &'a Connection) -> Self {
        Self::SqliteTx(conn)
    }

    /// 取出 SQLite 连接。PG 变体明确返回受控错误，而不是 panic 或静默降级。
    ///
    /// 这是测试专用的旧句柄出口：生产 repo 已全部走端口；保留它只为验证
    /// SQLite 事务内的端口与直接连接看到同一状态。
    #[cfg(test)]
    pub(crate) fn sqlite(&self) -> Result<&Connection> {
        match self {
            StorageConnection::Sqlite(c) => Ok(&**c),
            StorageConnection::SqliteTx(c) => Ok(*c),
            StorageConnection::Postgres(_) | StorageConnection::PostgresTx { .. } => {
                Err(PlatformError::Storage(
                    "postgres 连接尚未暴露 SQLite Connection；该 repo 仍在 SQLite 入口".into(),
                ))
            }
        }
    }
}

/// 后端二选一：给需要按后端选择 repo 实现的适配层用。
pub(crate) enum BackendRef<'a> {
    Sqlite(&'a Connection),
    Postgres(PgRef<'a>),
}

/// PG 执行句柄：普通 repo 走池；`with_tx` 闭包里必须走同一条事务连接。
///
/// 这个类型存在的唯一理由是防止 `PostgresTx` 被静默降级成池：一旦降级，
/// repo 的每条 SQL 都会在池上另开连接，外层 `BEGIN` 形同虚设。
pub(crate) enum PgRef<'a> {
    Pool(&'a PostgresPool),
    Tx {
        conn: &'a Mutex<PoolConnection<Postgres>>,
        pool: &'a PostgresPool,
    },
}

impl PgRef<'_> {
    /// 在底层 runtime 上驱动 future。连接由 [`Self::with_conn`] 借出，
    /// 这里的 future 只借用该连接，不再借池。Send 约束与
    /// [`PostgresPool::block_on`] 一致（sqlx future 均为 `Send`）。
    pub(crate) fn block_on<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        match self {
            Self::Pool(pool) | Self::Tx { pool, .. } => pool.block_on(future),
        }
    }

    /// 在“池连接”或“事务连接”上跑一段同步闭包。闭包内部用
    /// [`Self::block_on`] 驱动该连接上的 SQL future。
    ///
    /// 与返回 boxed future 的写法相比，这把连接借用留在 `with_conn` 的栈帧里，
    /// 调用方不需要为每个方法声明 `for<'c>` 生命周期约束。
    pub(crate) fn with_conn<T>(
        &self,
        f: impl FnOnce(&mut sqlx::PgConnection) -> std::result::Result<T, sqlx::Error>,
    ) -> std::result::Result<T, sqlx::Error> {
        match self {
            Self::Pool(pool) => {
                let mut conn = pool.block_on(pool.pool().acquire())?;
                let out = f(&mut conn);
                // `PoolConnection::drop` 会 `rt::spawn` 归还连接；必须在
                // 专属 runtime 的上下文里丢，普通 `#[test]` 线程没有 Tokio
                // 上下文，直接 drop 会 panic（sqlx "requires a Tokio context"）。
                pool.block_on(async move { drop(conn) });
                out
            }
            Self::Tx { conn, .. } => {
                // 毒锁（上一个持锁线程 panic）不得静默恢复后继续在事务连接上执行：
                // 那会掩盖事务状态不确定的事实，与 `PostgresPool::with_tx`/port.rs
                // 遇毒锁即报错的行为保持一致（#635 P2）。
                let mut guard = conn.lock().map_err(|_| {
                    sqlx::Error::Io(std::io::Error::other("postgres transaction mutex poisoned"))
                })?;
                f(&mut guard)
            }
        }
    }

    /// 多语句原子块：池上自己 `BEGIN/COMMIT`；已经在 `with_tx` 里时直接
    /// 复用外层事务，**不再**嵌套 `BEGIN`（PG 会报 `transaction already in progress`）。
    pub(crate) fn with_conn_atomic<T>(
        &self,
        f: impl FnOnce(&mut sqlx::PgConnection) -> std::result::Result<T, sqlx::Error>,
    ) -> std::result::Result<T, sqlx::Error> {
        match self {
            Self::Pool(pool) => {
                let mut conn = pool.block_on(pool.pool().acquire())?;
                pool.block_on(sqlx::query("BEGIN").execute(&mut *conn))?;
                let out = f(&mut conn);
                let commit_error = if out.is_ok() {
                    pool.block_on(sqlx::query("COMMIT").execute(&mut *conn))
                        .err()
                } else {
                    let _ = pool.block_on(sqlx::query("ROLLBACK").execute(&mut *conn));
                    None
                };
                // 同上：连接归还必须在 runtime 上下文内完成；COMMIT 失败也
                // 必须先归还再向上返回，否则 Drop 又会落在没有 Tokio 的线程上。
                pool.block_on(async move { drop(conn) });
                if let Some(error) = commit_error {
                    return Err(error);
                }
                out
            }
            Self::Tx { .. } => self.with_conn(f),
        }
    }
}

/// 把 `StorageConnection` 归一成 SQLite 连接或 PG 执行句柄。
pub(crate) fn backend_ref<'a>(conn: &'a StorageConnection<'_>) -> Result<BackendRef<'a>> {
    match conn {
        StorageConnection::Sqlite(c) => Ok(BackendRef::Sqlite(c)),
        StorageConnection::SqliteTx(c) => Ok(BackendRef::Sqlite(c)),
        StorageConnection::Postgres(p) => Ok(BackendRef::Postgres(PgRef::Pool(p))),
        StorageConnection::PostgresTx { conn, pool } => {
            Ok(BackendRef::Postgres(PgRef::Tx { conn, pool }))
        }
    }
}

/// 存储端口。`Db` 持有具体实现（`SqliteStorage`）；repo 改造后改为持句柄。
pub trait Storage: Send + Sync {
    /// 方言（占位符/名称）。
    fn dialect(&self) -> StorageDialect;

    /// 探活：`SELECT 1`。连接不可用时返回受控错误，不 panic。
    fn health(&self) -> Result<()>;

    /// 连接/事务入口。SQLite 交出互斥锁守卫；PG 后续交出事务句柄。
    fn acquire(&self) -> StorageConnection<'_>;
}

/// SQLite 存储：连接创建、pragma、慢查询日志、探活、schema 迁移。
///
/// 连接仍包在 `Arc<Mutex<Connection>>` 里——这是 `Db::lock()` 的既有形状，
/// 本步不改调用方。`Db::open` 的迁移链也搬了进来（`db/schema.rs` 用
/// `#[path = "db/schema.rs"]` 引用，文件本身未改一字节）。
#[derive(Clone, Debug)]
pub struct SqliteStorage {
    profile: StorageProfile,
    inner: Arc<Mutex<Connection>>,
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

    /// 互斥锁守卫。`Db::lock()` 直接转发，既有调用方零改动。
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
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
    // `FnMut(TraceEvent<'_>)`; we extract the SQL text from
    // `StmtRef::sql()` and the duration from the `Profile` variant.
    conn.trace_v2(
        rusqlite::trace::TraceEventCodes::SQLITE_TRACE_PROFILE,
        Some(slow_sql_log_v2),
    )?;
    Ok(())
}

/// SQLite 快照里的全部业务对象名。PG 启动时必须能在 `public` schema 里
/// 找到同名表/视图；少一个就说明迁移没跑全或连错了库，直接拒绝启动。
const REQUIRED_PG_OBJECTS: &str = include_str!("../tests/schema_snapshot.txt");

/// 引擎自己的记账表：SQLite 有（M-01 的迁移版本表），PG 侧没有同名对象，
/// 也不该有——PG 的迁移账本归 `pg-migration`/导入控制表管。启动校验与
/// `pg_schema_parity` 守卫都必须跳过它，否则 PG profile 永远起不来。
pub const ENGINE_BOOKKEEPING_TABLES: &[&str] = &["schema_migrations"];

/// **本机态 / 操作态**表：SQLite 侧只存在于用户设备（或同一台机器上多进程共享
/// 的同一个 SQLite 库），不参与平台快照启动守卫与 `tests/pg_schema_parity.rs` 的
/// 同名对象校验。它们分两类：
///
/// * 纯设备本机态、PG 侧不建同名对象：`local_history_{cursor,message,retention}`
///   —— 桌面端离线可读的消息副本、同步水位与保留期（`crates/message/src/local_history.rs`
///   明说不冒充服务端真相；服务端权威是 `mailbox`）；
/// * 操作态桶：`identity_qr_create_counter`（扫码建票限流 60s 对齐桶，
///   `crates/features/identity/src/qr_rate.rs`）与 `identity_sms_resend_cooldown`
///   （短信重发冷却 60s 对齐桶，`sms_cooldown.rs`），过期行由 GC 删除；PG 侧虽由
///   G02 `0010`/`0011` 建表，但仍豁免平台 parity 启动守卫与割接行拷贝。
///
/// `session_unread_flag` / `session_local_delete` 曾在本豁免清单内；#571 方向 2 已为
/// 它们补 PG 物理表（G03 `0003` / M030）并从本清单移除：`PgMessageStore::conversations`
/// 直接 LEFT JOIN 读取手动未读基线叠加与本机删除恢复窗口过滤，故 PG 启动守卫与
/// `pg_schema_parity` 现在要求这两张表存在。割接导入器
/// （`composition/data-import/wximport/plan.py` 的 `DEFAULT_SKIP`）仍把它们列为设备
/// 本机行拷贝跳过项——那是数据割接策略（不批量拷贝设备本地视图状态），与运行期 PG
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

    pub fn with_tx<T>(
        &self,
        body: impl for<'b> FnOnce(&StorageConnection<'b>) -> Result<T>,
    ) -> Result<T> {
        self.pool.with_tx(body)
    }
}

impl Storage for PgStorage {
    fn dialect(&self) -> StorageDialect {
        StorageDialect::Postgres
    }

    fn health(&self) -> Result<()> {
        self.pool.health()
    }

    fn acquire(&self) -> StorageConnection<'_> {
        StorageConnection::Postgres(&self.pool)
    }
}

impl Storage for SqliteStorage {
    fn dialect(&self) -> StorageDialect {
        StorageDialect::Sqlite
    }

    fn health(&self) -> Result<()> {
        let c = self.lock();
        c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
            .map(|_| ())
            .map_err(PlatformError::from)
    }

    fn acquire(&self) -> StorageConnection<'_> {
        StorageConnection::Sqlite(self.lock())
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
/// statement reference and its elapsed `Duration`. The SQL text comes from
/// `StmtRef::sql()` (the prepared statement's original SQL).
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

    #[test]
    fn profile_defaults_to_sqlite() {
        let p = StorageProfile::parse(None, None, None).unwrap();
        assert_eq!(p, StorageProfile::Sqlite { path: None });
        assert_eq!(p.dialect(), StorageDialect::Sqlite);
    }

    #[test]
    fn profile_explicit_sqlite_keeps_path() {
        let p = StorageProfile::parse(Some("sqlite"), None, Some("/tmp/wxlike.db")).unwrap();
        let StorageProfile::Sqlite { path } = p else {
            panic!("expected sqlite profile");
        };
        assert_eq!(path, Some(PathBuf::from("/tmp/wxlike.db")));
        // ":memory:" 归一成 None（内存库没有路径）
        let mem = StorageProfile::parse(Some("sqlite"), None, Some(":memory:")).unwrap();
        assert_eq!(mem, StorageProfile::Sqlite { path: None });
    }

    #[test]
    fn profile_postgres_needs_url() {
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

    #[test]
    fn profile_rejects_unknown_storage() {
        assert!(matches!(
            StorageProfile::parse(Some("mysql"), None, None),
            Err(PlatformError::Storage(_))
        ));
        assert!(matches!(
            StorageProfile::parse(Some(" SQLite "), None, None),
            Ok(StorageProfile::Sqlite { path: None })
        ));
    }

    #[test]
    fn dialect_placeholders_and_names() {
        assert_eq!(StorageDialect::Sqlite.placeholder(1), "?1");
        assert_eq!(StorageDialect::Sqlite.placeholder(3), "?3");
        assert_eq!(StorageDialect::Postgres.placeholder(1), "$1");
        assert_eq!(StorageDialect::Postgres.placeholder(3), "$3");
        assert_eq!(StorageDialect::Sqlite.name(), "sqlite");
        assert_eq!(StorageDialect::Postgres.name(), "postgres");
    }

    #[test]
    fn sqlite_storage_health_and_port_entry() {
        let storage = SqliteStorage::open(StorageProfile::Sqlite { path: None }, None).unwrap();
        assert_eq!(storage.dialect(), StorageDialect::Sqlite);
        storage.health().unwrap();

        // 端口入口交出 SQLite 守卫，且守卫能跑 SQL。
        // 末尾分号不能省：`StorageConnection` 含 MutexGuard，match 作为表达式
        // 会让临时值活到块尾，`storage` 先被 drop 就报 E0597。
        match storage.acquire() {
            StorageConnection::Sqlite(c) => {
                assert_eq!(
                    c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0)).unwrap(),
                    1
                );
            }
            StorageConnection::SqliteTx(_) => panic!("acquire must not hand out a transaction"),
            StorageConnection::Postgres(_) => panic!("SqliteStorage must hand out sqlite"),
            StorageConnection::PostgresTx { .. } => panic!("SqliteStorage must not hand out tx"),
        };
    }

    #[test]
    fn sqlite_tx_and_borrowed_ports_reuse_the_same_connection() {
        let storage = SqliteStorage::open(StorageProfile::Sqlite { path: None }, None).unwrap();
        let mut guard = storage.lock();
        let tx = guard.transaction().unwrap();

        // 事务内的端口只借连接，不接管提交/回滚。
        {
            let tx_port = StorageConnection::sqlite_borrow(&tx);
            assert_eq!(
                tx_port
                    .sqlite()
                    .unwrap()
                    .query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
        tx.execute("CREATE TEMP TABLE port_probe(v INTEGER)", [])
            .unwrap();

        // 旧签名调用方用 sqlite_borrow 过渡时，看到的是同一个事务。
        {
            let borrowed = StorageConnection::sqlite_borrow(&tx);
            borrowed
                .sqlite()
                .unwrap()
                .execute("INSERT INTO port_probe(v) VALUES(42)", [])
                .unwrap();
            assert_eq!(
                tx.query_row("SELECT v FROM port_probe", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                42
            );
        }
        tx.rollback().unwrap();
    }

    #[test]
    fn postgres_profile_is_a_controlled_error_not_a_panic() {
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

    #[test]
    fn required_pg_objects_cover_every_snapshot_table() {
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

    #[test]
    fn engine_bookkeeping_tables_are_not_required_from_postgres() {
        // M-01 的版本表是 SQLite 自己的账本：PG profile 不该去找它，
        // 否则打开 PG 时必然"缺表"。
        assert!(!required_pg_objects().contains(&"schema_migrations".to_string()));
        assert!(!required_pg_columns()
            .iter()
            .any(|c| c.starts_with("schema_migrations.")));
        assert!(required_pg_objects().contains(&"users".to_string()));
    }

    #[test]
    fn server_runtime_tables_are_not_required_from_postgres() {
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

    #[test]
    fn required_pg_columns_cover_every_snapshot_column() {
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

    #[test]
    fn pg_storage_exposes_postgres_connection() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let storage = PgStorage::open(StorageProfile::Postgres { url }).expect("postgres storage");
        assert_eq!(storage.dialect(), StorageDialect::Postgres);
        match storage.acquire() {
            StorageConnection::Postgres(pool) => pool.health().expect("pg health"),
            StorageConnection::Sqlite(_) => panic!("PgStorage must not hand out sqlite"),
            StorageConnection::SqliteTx(_) => panic!("PgStorage must not hand out sqlite tx"),
            StorageConnection::PostgresTx { .. } => panic!("PgStorage must not hand out tx"),
        };
    }

    #[test]
    fn pg_url_is_masked_in_logs() {
        let p = StorageProfile::Postgres {
            url: "postgresql://alice:s3cret@localhost:5432/wxlike".into(),
        };
        let s = p.to_string();
        assert!(!s.contains("s3cret"), "DSN 密码不能进日志：{s}");
        assert!(s.contains("alice"), "{s}");
    }

    // ---- #636 P2：PostgresPool::block_on 去 block_in_place 后的上下文桥接 ----

    #[test]
    fn block_on_dedicated_on_plain_thread_uses_runtime_directly() {
        // 同步 #[test] 线程没有 tokio 上下文，等价生产 spawn_blocking 线程：
        // 走 Err 分支，直接在专属 runtime 上驱动，不额外起线程。
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        assert_eq!(block_on_dedicated(&rt, async { 1 + 1 }), 2);
    }

    #[test]
    fn block_on_dedicated_from_spawned_plain_thread() {
        // 显式普通线程（无 runtime），与 Db::blocking 的 spawn_blocking 路径同构。
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let rt2 = rt.clone();
        let handle = std::thread::spawn(move || block_on_dedicated(&rt2, async { "from-thread" }));
        assert_eq!(handle.join().unwrap(), "from-thread");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn block_on_dedicated_inside_multi_thread_runtime() {
        // 调用线程已在 tokio multi-thread runtime 内：走 block_in_place 路径，
        // 在专属 runtime 上驱动 future，不新建 OS 线程、不嵌套 runtime。
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let out = block_on_dedicated(&rt, async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            7
        });
        // Runtime 必须在普通线程上 drop：在 tokio 上下文内 drop 多线程 runtime
        // 会触发 "Cannot drop a runtime in a context where blocking is not allowed"。
        std::thread::spawn(move || drop(rt))
            .join()
            .expect("drop rt");
        assert_eq!(out, 7);
    }

    #[tokio::test]
    async fn block_on_dedicated_inside_current_thread_runtime_does_not_panic() {
        // 默认 #[tokio::test] 是 current-thread：block_in_place 在此 flavor 会
        // panic，必须走 scoped 线程兜底在专属 runtime 驱动并正常返回（无嵌套死锁）。
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let out = block_on_dedicated(&rt, async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            "ok"
        });
        std::thread::spawn(move || drop(rt))
            .join()
            .expect("drop rt");
        assert_eq!(out, "ok");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn block_on_dedicated_multi_thread_path_propagates_panic() {
        // multi-thread 路径（block_in_place）必须保留 panic 传播语义：future panic
        // 应原样冒泡到调用方，而不是被线程桥吞掉。
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            block_on_dedicated(&rt, async { panic!("dedicated boom") });
        }));
        std::thread::spawn(move || drop(rt))
            .join()
            .expect("drop rt");
        assert!(caught.is_err(), "future panic 必须传播");
    }
}
