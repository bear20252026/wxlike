//! SQLite access for the platform data plane.
//!
//! 连接生命周期（打开/pragma/慢查询日志/探活/迁移）已抽到 `storage` 端口
//! （G00-04 S2）；`Db` 仍是平台侧句柄。
//!
//! A2 共享存储 async 端口：`Db::acquire()` 返回 owned、Clone、Send + Sync 的
//! [`StorageConnection`]；`Db::with_tx` 是真正的 async 事务——SQLite 在专属
//! gate 内复用同一连接，PG 原生 sqlx `BEGIN/COMMIT/ROLLBACK` 跑在同一条池连接上。
//! SQLite 单条语句由端口内部收进 `spawn_blocking`，不会占住 tokio worker。

use std::future::Future;
use std::sync::Arc;

use rusqlite::Connection;
use tokio::sync::Mutex as TokioMutex;

use crate::error::{PlatformError, Result};
use crate::storage::{PgStorage, SqliteStorage, Storage, StorageConnection, StorageProfile};

#[derive(Clone)]
pub struct Db {
    /// 后端二选一：SQLite 仍是既有主路径，PG 由 `StorageProfile` 显式选择。
    ///
    /// `PgStorage` 包 `Arc` 是因为 `Db` 需要 `Clone`（`PlatformState` 会克隆
    /// 句柄），而连接池本身不该被复制成两份。
    storage: DbStorage,
}

#[derive(Clone)]
enum DbStorage {
    Sqlite(SqliteStorage),
    Postgres(Arc<PgStorage>),
}

impl Db {
    /// `None` opens an in-memory database (tests, single-process demos).
    ///
    /// 打开路径经过 [`StorageProfile`]：`WXLIKE_STORAGE=postgres` 或非法值
    /// 都会返回受控错误（G00-04 S2 只落 SQLite 实现），不 panic、不 `unwrap`。
    pub fn open(path: Option<&str>) -> Result<Self> {
        let profile = StorageProfile::from_env()?;
        Self::open_profile(profile, path)
    }

    /// 按显式 profile 打开。env 解析留给 [`Self::open`]，测试与组合根可以直接传。
    pub fn open_profile(profile: StorageProfile, path: Option<&str>) -> Result<Self> {
        let storage = match profile {
            p @ StorageProfile::Sqlite { .. } => DbStorage::Sqlite(SqliteStorage::open(p, path)?),
            p @ StorageProfile::Postgres { .. } => {
                DbStorage::Postgres(Arc::new(PgStorage::open(p)?))
            }
        };
        Ok(Self { storage })
    }

    /// 按组合根显式注入的 PostgreSQL 共享池打开（不按 DSN 再建第二份池）。
    pub fn open_postgres_shared(shared: wxlike_pg_runtime::SharedPg) -> Result<Self> {
        let profile = StorageProfile::Postgres {
            url: shared.url().unwrap_or_default().to_owned(),
        };
        let storage = DbStorage::Postgres(Arc::new(PgStorage::with_shared(profile, shared)?));
        Ok(Self { storage })
    }

    /// 后端探活：SQLite 跑 `SELECT 1`，PG 走共享池健康检查。
    pub fn health(&self) -> Result<()> {
        match &self.storage {
            DbStorage::Sqlite(s) => <SqliteStorage as crate::storage::Storage>::health(s),
            DbStorage::Postgres(s) => <PgStorage as crate::storage::Storage>::health(s.as_ref()),
        }
    }

    /// 当前后端是否是 PostgreSQL。迁移期只给明确的 PG 分支用。
    #[cfg(test)]
    pub(crate) fn is_postgres(&self) -> bool {
        matches!(&self.storage, DbStorage::Postgres(_))
    }

    /// SQLite 维护段（仅启动迁移 / 停机 checkpoint）：闭包在存储层内部取守卫，
    /// 守卫在闭包返回后立即释放、不离开存储层，调用方拿不到跨 `.await` 的
    /// `MutexGuard`。业务请求路径一律走 [`Self::acquire`] 异步端口，不用本方法。
    ///
    /// PG 后端没有 SQLite 连接守卫；非 SQLite 维护段这里返回受控错误，
    /// 不 panic、不静默降级。
    pub fn sqlite_maintain<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T>,
    {
        match &self.storage {
            DbStorage::Sqlite(s) => s.with_conn(f),
            DbStorage::Postgres(_) => Err(PlatformError::Storage(
                "postgres 后端无 SQLite 连接守卫；该维护段须改用 Db::acquire".into(),
            )),
        }
    }

    /// 停机 WAL checkpoint：守卫与重试循环都在存储层内部；PG 后端跳过。
    /// 失败只记录，不上抛阻塞关闭流程。
    pub fn checkpoint_wal(&self) -> Result<()> {
        match &self.storage {
            DbStorage::Sqlite(s) => s.checkpoint_wal(),
            DbStorage::Postgres(_) => Ok(()),
        }
    }

    /// 端口入口：返回 owned、可克隆、跨 `.await` 安全的 [`StorageConnection`]。
    pub fn acquire(&self) -> StorageConnection {
        match &self.storage {
            DbStorage::Sqlite(s) => s.acquire(),
            DbStorage::Postgres(s) => s.acquire(),
        }
    }

    /// 当前后端的 PG 连接池句柄（SQLite 返回 `None`）。
    pub fn postgres_pool(&self) -> Option<Arc<crate::storage::PostgresPool>> {
        match &self.storage {
            DbStorage::Sqlite(_) => None,
            DbStorage::Postgres(s) => Some(s.pool_arc()),
        }
    }

    /// 双后端 async 事务入口：闭包拿到 owned [`StorageConnection`]，成功才提交。
    ///
    /// * SQLite：先取异步 gate 独占，`BEGIN IMMEDIATE` 与 COMMIT/ROLLBACK 都在
    ///   同一阻塞任务上复用同一 `Connection`；gate guard 活到事务结束。
    /// * PG：在一条池连接上原生 `BEGIN`，闭包内语句走同一句柄，结束显式
    ///   COMMIT/ROLLBACK。
    pub async fn with_tx<T, F, Fut>(&self, body: F) -> Result<T>
    where
        F: FnOnce(StorageConnection) -> Fut,
        Fut: Future<Output = Result<T>>,
        T: Send,
    {
        match &self.storage {
            DbStorage::Sqlite(s) => {
                let gate = s.gate();
                let conn = s.inner();
                let _guard = gate.lock_owned().await;
                crate::storage::sqlite_blocking(conn.clone(), None, |c| {
                    c.execute_batch("BEGIN IMMEDIATE")
                        .map_err(PlatformError::from)
                })
                .await?;
                let outcome = body(StorageConnection::SqliteTx { conn: conn.clone() }).await;
                let commit = outcome.is_ok();
                crate::storage::sqlite_blocking(conn.clone(), None, move |c| {
                    if commit {
                        c.execute_batch("COMMIT")
                    } else {
                        c.execute_batch("ROLLBACK")
                    }
                    .map_err(PlatformError::from)
                })
                .await?;
                outcome
            }
            DbStorage::Postgres(s) => {
                let pool = s.pool_arc();
                let mut c = pool
                    .pool()
                    .acquire()
                    .await
                    .map_err(|e| PlatformError::Storage(format!("postgres: {e}")))?;
                if let Err(e) = sqlx::query("BEGIN").execute(&mut *c).await {
                    return Err(PlatformError::Storage(format!("postgres: {e}")));
                }
                let arc = Arc::new(TokioMutex::new(c));
                let outcome = body(StorageConnection::PostgresTx { conn: arc.clone() }).await;
                {
                    let mut guard = arc.lock().await;
                    match &outcome {
                        Ok(_) => {
                            if let Err(e) = sqlx::query("COMMIT").execute(&mut **guard).await {
                                let _ = sqlx::query("ROLLBACK").execute(&mut **guard).await;
                                return Err(PlatformError::Storage(format!("postgres: {e}")));
                            }
                        }
                        Err(_) => {
                            let _ = sqlx::query("ROLLBACK").execute(&mut **guard).await;
                        }
                    }
                }
                outcome
            }
        }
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
        match &self.storage {
            DbStorage::Sqlite(s) => s.blocking(f).await,
            DbStorage::Postgres(_) => Err(PlatformError::Storage(
                "postgres 后端尚未接 blocking(&mut Connection)；该调用点须改走 acquire".into(),
            )),
        }
    }

    /// 端口版 offload：闭包在 async 上下文里拿 owned [`StorageConnection`]，
    /// 内部 SQL 由端口各自收进阻塞池（SQLite）或原生 await（PG）。
    pub async fn offload_port<T, F, Fut>(&self, f: F) -> Result<T>
    where
        F: FnOnce(StorageConnection) -> Fut,
        Fut: Future<Output = Result<T>>,
        T: Send,
    {
        let conn = self.acquire();
        f(conn).await
    }
}

/// `UPDATE` / `DELETE` 影响行数为 0 → `NotFound`：**唯一**的一处判定。
///
/// 写语句的 `WHERE` 里带着归属条件（`AND user_id = ?`、`AND author = ?`），
/// 所以"没这行"与"不是你的"落进同一个 0。这时候**必须**回同一个 404：
/// 分开回（403 vs 404）就等于告诉对方"这个 id 存在，只是不属于你"——
/// 一个可枚举的账号/内容id 列表就这么送出去了。
///
/// 这条规则原来是 `page::ensure_updated`，但它是任何写操作共用的
/// 列表语义（`page` 只讲列表，写路径的判定只有一处）。搬到这里，
/// 让 `page` 只讲列表，写路径的判定只有一处。
///
/// 各 feature 里曾各自手抄一遍 `if changed == 0 { NotFound }`（17 处），
/// 抄错的形式不是编译失败而是**语义漂移**：把 0 行当成"冲突"或"禁止"，
/// 于是同一张表出现两种 404/409 口径，客户端分流跟着分叉。
pub fn ensure_updated(changed: usize) -> Result<()> {
    if changed == 0 {
        return Err(PlatformError::NotFound);
    }
    Ok(())
}

#[cfg(test)]
mod adr28_evidence {
    //! #326 验收第 3、4 条：并发证据与改前/改后数字。
    //!
    //! 两种写法跑在**同一个 runtime、同一份内存库**里，所以"改前/改后"的 tick 数
    //! 来自同一次运行，不是两次环境对比。runtime 只给 1 个 worker：一条 250 ms 的
    //! 同步事务占住 worker 时，旁边的计时任务**拿不到调度**——这正是 ADR-26 里
    //! 那句"换 PostgreSQL 不会自动治好它"要治的东西（连接池同样会串行）。

    use super::Db;
    use crate::error::PlatformError;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use wxlike_core::tx::ConnectionTx as _;

    const HOLD: Duration = Duration::from_millis(250);
    const TICK: Duration = Duration::from_millis(10);
    /// `armed` 还没被 handler 写入时的哨兵值。
    const NOT_ARMED: u64 = u64::MAX;

    fn one_worker_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("single-worker tokio runtime")
    }

    fn fresh_db() -> Db {
        Db::open(None).expect("in-memory platform db")
    }

    /// 交给 handler 的"报到"句柄：`Window` 借不到 `'static`，所以单独给一份可克隆的。
    #[derive(Clone)]
    struct Arm(Arc<AtomicU64>, Instant);

    impl Arm {
        /// 记下"我从这一刻起占住 worker"。调用点与占用之间**不许有 await**，
        /// 否则计时任务能插进一次调度，窗口就又开早了。
        fn now(&self) {
            self.0
                .store(self.1.elapsed().as_millis() as u64, Ordering::SeqCst);
        }
    }

    /// 一次测量的现场：只在 handler 占用 worker 的那段窗口里数计时步。
    struct Window {
        ticks: Arc<AtomicUsize>,
        armed_at: Arc<AtomicU64>,
        start: Instant,
    }

    impl Window {
        fn new() -> Self {
            Self {
                ticks: Arc::new(AtomicUsize::new(0)),
                armed_at: Arc::new(AtomicU64::new(NOT_ARMED)),
                start: Instant::now(),
            }
        }

        fn arm(&self) -> Arm {
            Arm(Arc::clone(&self.armed_at), self.start)
        }

        /// 每 `TICK` 一跳，只数 `armed_at .. armed_at + HOLD`。
        ///
        /// 关键改动：窗口**不再**从"计时任务开工"算起，而是从 handler 自己报到的
        /// 那一刻算起。旧写法里 worker 被占死，计时任务在窗口内一次都排不上；等它
        /// 醒来窗口已经关掉 ⇒ `ticks == 0` 是**构造出来的**，不是调出来的。
        ///
        /// 原实现把 deadline 取在计时任务自己开工时，于是它与 handler 抢同一个
        /// worker，谁先被调度是个竞态——慢一点的 runner 上它能先攒 4~7 跳，
        /// `old_ticks <= 3` 就无端红了（main 的 ci run 42409122864，windows job）。
        /// 那类"把等时间改成等事件"的修法只能用注入延迟验证，加压复跑验不出来。
        fn start_driver(&self) -> tokio::task::JoinHandle<()> {
            let ticks = Arc::clone(&self.ticks);
            let armed_at = Arc::clone(&self.armed_at);
            let start = self.start;
            let hold = HOLD.as_millis() as u64;
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(TICK).await;
                    let now = start.elapsed().as_millis() as u64;
                    let armed = armed_at.load(Ordering::SeqCst);
                    // 失控护栏：handler 一直没报到也别把用例挂死。不参与改前/改后比较。
                    let base = if armed == NOT_ARMED { 0 } else { armed };
                    if now - base >= 4 * hold {
                        return;
                    }
                    if armed != NOT_ARMED && now - armed < hold {
                        ticks.fetch_add(1, Ordering::SeqCst);
                    }
                }
            })
        }

        fn ticks(&self) -> usize {
            self.ticks.load(Ordering::SeqCst)
        }
    }

    /// 把 handler 作为**任务**放上唯一的 worker——这才是 axum handler 的形状。
    /// （早先我把它写在 `block_on` 的 future 里，结果测的是调用线程，数字全是假的。）
    async fn old_case(db: Db) -> (i64, usize) {
        let window = Window::new();
        let driver = window.start_driver();
        let arm = window.arm();
        let handler = tokio::spawn(async move {
            arm.now();
            // 旧基线：同步守卫闭包直接占住 worker 线程（守卫不离开存储层）。
            db.sqlite_maintain(|c| -> Result<i64, PlatformError> {
                std::thread::sleep(HOLD);
                c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
                    .map_err(PlatformError::from)
            })
            .unwrap()
        });
        let value = handler.await.unwrap();
        let _ = driver.await;
        (value, window.ticks())
    }

    async fn new_case(db: Db) -> (i64, usize) {
        let window = Window::new();
        let driver = window.start_driver();
        let arm = window.arm();
        let handler = tokio::spawn(async move {
            arm.now();
            db.blocking(move |c| -> std::result::Result<i64, PlatformError> {
                std::thread::sleep(HOLD);
                c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
                    .map_err(PlatformError::from)
            })
            .await
            .unwrap()
        });
        let value = handler.await.unwrap();
        let _ = driver.await;
        (value, window.ticks())
    }

    #[test]
    fn the_blocking_entrypoint_frees_the_worker_that_sync_sql_occupied() {
        // 同一个 runtime、同一次运行里量两种写法 ⇒ "改前/改后"不跨环境比较。
        let rt = one_worker_runtime();
        let (old_value, old_ticks, new_value, new_ticks) = rt.block_on(async {
            let (v_old, t_old) = old_case(fresh_db()).await;
            let (v_new, t_new) = new_case(fresh_db()).await;
            (v_old, t_old, v_new, t_new)
        });
        println!(
            "ADR-28 并发证据：持有 {}ms / 计时步长 {}ms ⇒ 占用窗口内 tick：改前={old_ticks}，改后={new_ticks}",
            HOLD.as_millis(),
            TICK.as_millis()
        );
        assert_eq!((old_value, new_value), (1, 1), "两条路径必须读出同一个结果");
        assert_eq!(
            old_ticks, 0,
            "旧写法把唯一的 worker 占死，计时任务在占用窗口内一次都排不上；实测 {old_ticks} 跳 \
             ⇒ 窗口又开早了（计时与 handler 在抢同一个 worker）。这是测量形状的问题，\
             放宽阈值只会让这个用例不再测量它声称的东西"
        );
        // 名义上 HOLD/TICK 跳；留 5 倍调度余量。旧写法再怎么抖都到不了这个量级，
        // 因为窗口关着；所以这条断言仍然能抓住"blocking 入口退回 worker 上跑"的回归。
        let floor = HOLD.as_millis() as usize / TICK.as_millis() as usize / 5;
        assert!(
            new_ticks >= floor,
            "改后 worker 应当空出来、计时任务能跑：期望至少 {floor} 跳，实测 {new_ticks}"
        );
    }

    #[test]
    fn the_transaction_boundary_stays_inside_one_closure() {
        let rt = one_worker_runtime();
        let rows = rt
            .block_on(async {
                let db = fresh_db();
                db.blocking(|c| {
                    c.with_tx(|tx| -> std::result::Result<i64, PlatformError> {
                        tx.execute_batch(
                            "CREATE TABLE IF NOT EXISTS adr28_probe(x INTEGER PRIMARY KEY);
                             INSERT INTO adr28_probe VALUES (1), (2);",
                        )?;
                        Ok(tx.query_row("SELECT COUNT(*) FROM adr28_probe", [], |r| r.get(0))?)
                    })
                })
                .await
            })
            .expect("transaction on the blocking pool");
        assert_eq!(rows, 2);
    }

    #[test]
    fn a_panicking_critical_section_is_internal_not_a_leaked_panic() {
        let rt = one_worker_runtime();
        let outcome = rt.block_on(async {
            let db = fresh_db();
            db.blocking::<_, i64>(|_| panic!("boom: sql 里不该发生的崩溃"))
                .await
        });
        assert!(
            matches!(outcome, Err(PlatformError::Internal(_))),
            "阻塞池里的崩溃必须归成 Internal（可重试与否由调用方判），实际 {outcome:?}"
        );
    }
}

#[cfg(test)]
mod zero_rows_rule {
    //! [`super::ensure_updated`] 的规则钉桩：**0 行只能有一种解释**。
    //!
    //! 这条规则的价值全在"统一"上——`ensure_updated` 是任何写操作共用的
    //! 列表语义（`page` 只讲列表，写路径的判定只有一处）。

    use super::ensure_updated;
    use crate::error::PlatformError;

    #[tokio::test]
    async fn zero_rows_is_always_not_found() {
        assert!(
            matches!(ensure_updated(0), Err(PlatformError::NotFound)),
            "0 行必须回 NotFound；回 Conflict/Forbidden 等于承认这个 id 存在"
        );
    }

    #[tokio::test]
    async fn non_zero_rows_passes() {
        assert!(ensure_updated(1).is_ok(), "影响 1 行是成功");
        assert!(ensure_updated(7).is_ok(), "影响多行同样是成功，不是错误");
    }
}

#[cfg(test)]
mod pg_profile_tests {
    use super::Db;
    use crate::storage::params;
    use crate::storage::{StorageConnection, StorageProfile};

    /// SQLite 事务：成功提交、错误回滚。
    #[tokio::test]
    async fn with_tx_commits_on_success_and_rolls_back_on_error() {
        let db = Db::open(None).expect("db");
        db.with_tx(|port| async move {
            port.execute(
                "INSERT INTO idempotency(key, response, created_at) VALUES(?1, ?2, ?3)",
                params!["k1", "r1", 1_i64],
            )
            .await?;
            Ok::<(), crate::error::PlatformError>(())
        })
        .await
        .expect("commit");
        let rows: i64 = db
            .acquire()
            .query_row(
                "SELECT COUNT(*) FROM idempotency WHERE key = ?1",
                params!["k1"],
                |r| r.get(0),
            )
            .await
            .expect("count");
        assert_eq!(rows, 1);

        let out: crate::error::Result<()> = db
            .with_tx(|port| async move {
                port.execute(
                    "INSERT INTO idempotency(key, response, created_at) VALUES(?1, ?2, ?3)",
                    params!["k2", "r2", 2_i64],
                )
                .await?;
                Err(crate::error::PlatformError::Storage("boom".into()))
            })
            .await;
        assert!(out.is_err());
        let rows: i64 = db
            .acquire()
            .query_row(
                "SELECT COUNT(*) FROM idempotency WHERE key = ?1",
                params!["k2"],
                |r| r.get(0),
            )
            .await
            .expect("count");
        assert_eq!(rows, 0);
    }

    /// PG 事务：成功提交、错误回滚。只有 `WXLIKE_TEST_PG_URL` 存在时跑。
    #[tokio::test]
    async fn pg_with_tx_commits_and_rolls_back() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let db = Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db");
        db.with_tx(|port| async move {
            port.execute(
                "INSERT INTO idempotency(key, response, created_at) VALUES(?1, ?2, ?3) \
                 ON CONFLICT(user_id, key) DO UPDATE SET response = excluded.response",
                params!["tx_commit", "ok", 1_i64],
            )
            .await?;
            Ok::<(), crate::error::PlatformError>(())
        })
        .await
        .expect("commit");
        let count: i64 = db
            .acquire()
            .query_row(
                "SELECT COUNT(*) FROM idempotency WHERE key = ?1",
                params!["tx_commit"],
                |r| r.get(0),
            )
            .await
            .expect("count");
        assert_eq!(count, 1);

        let out: crate::error::Result<()> = db
            .with_tx(|port| async move {
                port.execute(
                    "INSERT INTO idempotency(key, response, created_at) VALUES(?1, ?2, ?3)",
                    params!["tx_rollback", "no", 2_i64],
                )
                .await?;
                Err(crate::error::PlatformError::Storage("boom".into()))
            })
            .await;
        assert!(out.is_err());
        let count: i64 = db
            .acquire()
            .query_row(
                "SELECT COUNT(*) FROM idempotency WHERE key = ?1",
                params!["tx_rollback"],
                |r| r.get(0),
            )
            .await
            .expect("count");
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn pg_profile_opens_and_hands_out_postgres() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let db = Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db");
        assert!(db.is_postgres());
        match db.acquire() {
            StorageConnection::Postgres(pool) => pool.health().expect("pg health"),
            _ => panic!("PG profile 必须交出 Postgres 端口"),
        }
    }
}
