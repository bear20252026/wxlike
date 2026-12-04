//! 持久化端口（G00-04 S2）。
//!
//! 这里只放 **跨 crate 的 trait 与 DTO**，不放任何 SQL、不放 rusqlite/sqlx。
//! 这样 `wxlike-platform`、`wxlike-ledger`、`wxlike-admin` 可以各自实现同一个
//! 端口，而调用方只依赖端口，不依赖某个数据库驱动。
//!
//! 第一批只有身份域的两个端口：
//!
//! - [`users::UsersRepo`]：注册、登录校验、资料读写、注销、密码/TOTP 写入。
//! - [`sessions::SessionsRepo`]：访问会话的增删查、按 sid/设备撤销、过期清理。
//!
//! G00-04 PG repository 补齐：
//!
//! - [`ledger::LedgerRepo`]：账户/余额、记账与幂等、锁额、流水、日结。
//! - [`commerce::CommerceRepo`]：admin commerce 的商户/订单/卡券/退款/分录/对账。
//!
//! 错误类型用关联类型 `Error`，不把平台错误或业务错误硬编码进端口。

pub mod commerce;
pub mod ledger;
pub mod sessions;
pub mod users;

pub use commerce::{
    CommerceCardRow, CommerceJournalEntryRow, CommerceJournalLine, CommerceMerchantRow,
    CommerceOrderRow, CommerceReconDiffRow, CommerceRefundRow, CommerceRepo,
};
pub use ledger::{
    LedgerAccountRow, LedgerApplyOutcome, LedgerClosingBalance, LedgerClosingReport,
    LedgerEntryRow, LedgerHoldRow, LedgerPostReport, LedgerPostingInput, LedgerPostingLine,
    LedgerRepo, LedgerStatementPage, LedgerTransactionRow,
};
pub use sessions::{NewSession, SessionRecord, SessionsRepo};
pub use users::{NewUser, UserCredentials, UserProfileRow, UsersRepo};
