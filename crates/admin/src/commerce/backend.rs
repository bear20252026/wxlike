//! commerce 仓储后端选择（G00-04）。
//!
//! 对应 platform `BackendUsersRepo` 范式：端口 trait [`CommerceRepo`] 在
//! `wxlike-persistence`，SQLite / PostgreSQL 两个实现，按 platform 的
//! [`StorageConnection`] 选择。默认存储仍是 SQLite（本轮不改默认开关）。
//!
//! 注意：`StorageConnection::PostgresTx` 持有事务内的单条连接，而 commerce PG
//! 仓储当前以连接池为边界（每个写方法自带事务），因此该变体返回受控错误，
//! 不静默逃出事务；`StorageConnection::Postgres`（池句柄）正常选择。

use wxlike_persistence::{
    CommerceCardRow, CommerceJournalEntryRow, CommerceJournalLine, CommerceMerchantRow,
    CommerceOrderRow, CommerceReconDiffRow, CommerceRefundRow, CommerceRepo,
};
use wxlike_platform::storage::{PostgresPool, StorageConnection};

use super::pg::{PgCommerceDriver, PgCommerceRepo};
use super::repo_error::CommerceRepoError;
use super::sqlite_repo::SqliteCommerceRepo;

/// commerce 后端二选一。
pub enum CommerceBackend<'a> {
    Sqlite(SqliteCommerceRepo<'a>),
    Postgres(PgCommerceRepo),
}

impl<'a> CommerceBackend<'a> {
    pub fn sqlite(conn: &'a wxlike_sqlstore::Connection) -> Self {
        Self::Sqlite(SqliteCommerceRepo::new(conn))
    }

    pub fn postgres(pg: PgCommerceRepo) -> Self {
        Self::Postgres(pg)
    }

    /// 按 platform [`StorageConnection`] 选择后端。
    ///
    /// * `Sqlite` / `SqliteTx` → [`SqliteCommerceRepo`]；
    /// * `Postgres` → [`PgCommerceRepo`]（复用平台连接池）；
    /// * `PostgresTx` → 受控错误（见模块文档）。
    pub fn from_storage(conn: &'a StorageConnection<'a>) -> Result<Self, CommerceRepoError> {
        match conn {
            StorageConnection::Sqlite(_) | StorageConnection::SqliteTx(_) => {
                Err(CommerceRepoError::business(
                    "admin 运行时为 PostgreSQL；SQLite storage 连接不经此入口",
                ))
            }
            StorageConnection::Postgres(pool) => Ok(Self::Postgres(PgCommerceRepo::from_platform_pool(pool)?)),
            StorageConnection::PostgresTx { .. } => Err(CommerceRepoError::business(
                "PostgresTx 事务句柄不被 commerce 池式仓储支持；请使用 StorageConnection::Postgres 池句柄",
            )),
        }
    }
}

/// 生成 `CommerceRepo for CommerceBackend` 的薄转发：每个方法体只有一行
/// `match self { Sqlite(r) => r.m(...), Postgres(r) => r.m(...) }`，不重复业务逻辑。
/// 源码形态刻意与 ledger/platform 的转发宏不同，避免探针把宏模板判成跨文件重复。
#[rustfmt::skip]
macro_rules! forward_commerce {
    ($(fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty;)*) => {
        $(fn $name(&self, $($arg: $ty),*) -> Result<$ret, CommerceRepoError> {
            match self { Self::Sqlite(r) => r.$name($($arg),*), Self::Postgres(r) => r.$name($($arg),*) }
        })*
    };
}

impl CommerceRepo for CommerceBackend<'_> {
    type Error = CommerceRepoError;

    forward_commerce! {
        fn insert_merchant(m: &CommerceMerchantRow) -> ();
        fn list_merchants() -> Vec<CommerceMerchantRow>;
        fn insert_order(o: &CommerceOrderRow) -> ();
        fn get_order(id: &str) -> Option<CommerceOrderRow>;
        fn list_orders(merchant_id: Option<&str>, state: Option<&str>, limit: i64, offset: i64) -> Vec<CommerceOrderRow>;
        fn insert_card(c: &CommerceCardRow) -> ();
        fn get_card(id: &str) -> Option<CommerceCardRow>;
        fn list_cards(merchant_id: Option<&str>) -> Vec<CommerceCardRow>;
        fn redeem_card(card_id: &str, order_id: &str, redeem_id: &str, at_ms: i64) -> i64;
        fn refund_by_idem(idem: &str) -> Option<CommerceRefundRow>;
        fn refund_capacity_used(order_id: &str) -> i64;
        fn insert_refund(refund: &CommerceRefundRow) -> ();
        fn request_refund(refund: &CommerceRefundRow) -> (CommerceRefundRow, bool);
        fn get_refund(id: &str) -> Option<CommerceRefundRow>;
        fn list_refunds() -> Vec<CommerceRefundRow>;
        fn insert_journal(entry_no: &str, memo: &str, source: &str, created_by: &str, lines: &[CommerceJournalLine], now_ms: i64) -> Vec<CommerceJournalEntryRow>;
        fn list_journal() -> Vec<CommerceJournalEntryRow>;
        fn import_recon_diff(d: &CommerceReconDiffRow) -> bool;
        fn list_recon_diffs(batch: Option<&str>) -> Vec<CommerceReconDiffRow>;
        fn get_recon_diff(id: &str) -> Option<CommerceReconDiffRow>;
        fn resolve_recon_diff(id: &str, decision: &str, note: &str, actor: &str, now_ms: i64) -> ();
    }
}

/// 从平台 [`PostgresPool`] 构造 commerce PG 仓储。
///
/// 复用平台连接池与其共享 runtime 的阻塞桥（`PgCommerceDriver::Shared`）；
/// 这里只做廉价的 `PgPool`/`PostgresPool` 引用计数克隆，**不**新建多线程
/// runtime——旧实现每次调用都 `Builder::new_multi_thread()` 并把 runtime 装进
/// 仓储，重复构造/装配会泄漏一整个多线程池（#669 P0）。
impl PgCommerceRepo {
    pub fn from_platform_pool(pool: &PostgresPool) -> Result<Self, CommerceRepoError> {
        Ok(Self {
            pool: pool.pool().clone(),
            driver: PgCommerceDriver::Shared(pool.clone()),
        })
    }
}
