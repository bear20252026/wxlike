//! G14-04 商户、卡券、资金与对账台。
//!
//! 这个模块处理钱，所以四条规矩写得比别处死：
//!
//! 1. **没有"改余额"的入口**。人工补账只能写 [`JournalEntry`]（借贷分录，必须平），
//!    余额由分录推导。库里也没有任何 `balance` 列可以改（用例直接查 `PRAGMA table_info` 断言）。
//! 2. **审批幂等 + 双人**。同一 `idem` 重放拿回同一张退款单；超过阈值必须两个
//!    **不同**的财务各自批准，同一人批两次不算数。
//! 3. **商户隔离在服务层**。带 [`MerchantScope::Only`] 的调用方查别人的订单得到
//!    `NotFound`（不给 403，避免"存在性探测"）。
//! 4. **导出防公式注入**。`=cmd|...` 这类单元格在 CSV 里会被 Excel 执行：
//!    以 `= + - @` 开头的值一律加 `'` 前缀。

mod backend;
mod helpers;
mod model;
mod pg;
mod repo_error;
mod rules;
mod service;
mod sqlite_repo;

#[cfg(test)]
mod tests;

pub use backend::CommerceBackend;
pub use model::{
    CommerceService, FixtureMoneyPort, HttpMoneyPort, MerchantScope, MoneyPort, OrderFilter,
};
pub(crate) use service::{RequestRefundInput, ReserveRefundInput};
// 运营域 DTO 唯一来源是 persistence 端口层；admin 侧以旧名别名 re-export，
// 保持 service/http 调用点与 JSON 字段名不变。
pub use pg::{PgCommerceRepo, PG_G14_SCHEMA_SQL};
pub use repo_error::CommerceRepoError;
pub use sqlite_repo::SqliteCommerceRepo;
pub use wxlike_persistence::commerce::{
    CommerceCardRow as Card, CommerceJournalEntryRow as JournalEntry,
    CommerceJournalLine as JournalLine, CommerceMerchantRow as Merchant, CommerceOrderRow as Order,
    CommerceReconDiffRow as ReconDiff, CommerceRefundRow as Refund,
};
