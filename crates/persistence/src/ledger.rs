//! 账本域跨后端端口（G00-04 PG repository）。
//!
//! 与 [`crate::users::UsersRepo`] 同风格：这里只放 **trait + DTO**，不依赖
//! rusqlite / sqlx。SQLite 实现在 `wxlike-ledger`（`SqliteLedgerRepo`，委托
//! 既有 `store::*_in`），PostgreSQL 实现同样在 `wxlike-ledger`（`PgLedgerRepo`，
//! 物理表沿用 `schema/proposals/G06/0001_ledger_commerce.sql` 的 `ledger_*`）。
//!
//! 方法按**业务动作**命名，覆盖账户/余额、记账与幂等、锁额、流水、日结六块；
//! 金额一律最小单位 `i64`，时间一律 Unix 毫秒 `i64`，与 SQLite 实现口径一致。

/// 账户元数据行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerAccountRow {
    pub name: String,
    /// `wallet` / `advertiser` / `marketing` / `revenue` / `escrow` / `clearing`。
    pub kind: String,
    pub currency: String,
    /// `virtual` / `real`。
    pub fund_class: String,
    pub owner_id: String,
    pub created_at: i64,
}

/// 一条记账分录输入：正数贷记（资产增加），负数借记。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerPostingLine {
    pub account: String,
    pub amount_minor: i64,
}

/// 一次记账请求（与 `wxlike_ledger::PostingRequest` 字段一一对应）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerPostingInput {
    pub business_key: String,
    pub kind: String,
    pub currency: String,
    pub memo: String,
    /// 规范 typed asset（如 `CNY/2`）；`None` 表示未声明。
    pub asset: Option<String>,
    /// 规范化后的元数据键值对（实现侧负责排序/编码/摘要）。
    pub metadata: Vec<(String, String)>,
    pub lines: Vec<LedgerPostingLine>,
}

/// 分录行（流水/交易回读）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntryRow {
    pub id: i64,
    pub journal_id: String,
    pub seq: i64,
    pub account: String,
    pub amount_minor: i64,
    pub currency: String,
    pub memo: String,
    pub created_at: i64,
}

/// 一笔已入账交易头 + 全部分录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerTransactionRow {
    pub id: String,
    pub business_key: String,
    pub kind: String,
    pub currency: String,
    pub asset: Option<String>,
    pub metadata: Vec<(String, String)>,
    pub created_at: i64,
    pub entries: Vec<LedgerEntryRow>,
}

/// 入账结果：新入账或幂等重放。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LedgerApplyOutcome {
    Applied,
    Replayed,
}

/// 记账返回：交易 + 本次是否重放。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerPostReport {
    pub transaction: LedgerTransactionRow,
    pub outcome: LedgerApplyOutcome,
}

/// 锁额记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerHoldRow {
    pub business_key: String,
    pub account: String,
    pub amount_minor: i64,
    pub currency: String,
    /// `held` / `captured` / `released`。
    pub status: String,
    pub journal_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 账户流水页。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerStatementPage {
    pub items: Vec<LedgerEntryRow>,
    pub next_cursor: Option<i64>,
    pub has_more: bool,
    pub currency: String,
}

/// 日结报告（不可变快照）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerClosingReport {
    pub day: String,
    pub currency: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub debits: i64,
    pub credits: i64,
    pub entry_count: i64,
    pub locked: i64,
    pub balance_total: i64,
    pub checksum: String,
    pub closed_at: i64,
}

/// 日结账户余额快照行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerClosingBalance {
    pub account: String,
    pub balance_minor: i64,
}

/// 账本唯一端口。SQLite / PostgreSQL 各自决定表名、占位符与并发控制；
/// 方法语义（余额口径、幂等摘要、available/locked 计算、日结校验）必须一致。
pub trait LedgerRepo {
    type Error;

    // -- 账户与余额 ---------------------------------------------------------

    /// 开户；同参数幂等，异参数返回冲突错误。
    fn create_account(
        &self,
        name: &str,
        kind: &str,
        currency: &str,
        fund_class: &str,
        owner_id: &str,
        now_ms: i64,
    ) -> Result<(), Self::Error>;

    fn load_account(&self, name: &str) -> Result<Option<LedgerAccountRow>, Self::Error>;

    /// 已入账余额（不含锁额）= 该账户全部分录金额之和。
    fn balance_minor(&self, account: &str) -> Result<i64, Self::Error>;

    /// 冻结中金额 = `status='held'` 的锁额之和。
    fn locked_minor(&self, account: &str) -> Result<i64, Self::Error>;

    /// 可用余额 = 已入账 - 冻结（溢出即拒绝）。
    fn available_minor(&self, account: &str) -> Result<i64, Self::Error>;

    // -- 记账与幂等 ---------------------------------------------------------

    /// 记账并区分新入账 / 幂等重放；同键异参返回幂等冲突。
    fn post_checked(
        &self,
        req: &LedgerPostingInput,
        now_ms: i64,
    ) -> Result<LedgerPostReport, Self::Error>;

    fn transaction_by_key(
        &self,
        business_key: &str,
    ) -> Result<Option<LedgerTransactionRow>, Self::Error>;

    /// 只读回业务键冻结的请求摘要（不加载分录）。
    fn stored_request_digest(&self, business_key: &str) -> Result<Option<String>, Self::Error>;

    // -- 锁额 ---------------------------------------------------------------

    /// 冻结可用余额；同键同参幂等返回既有锁额。
    fn hold(
        &self,
        key: &str,
        account: &str,
        amount_minor: i64,
        currency: &str,
        now_ms: i64,
    ) -> Result<LedgerHoldRow, Self::Error>;

    /// 解冻；重复解冻幂等，已捕获返回错误。
    fn release_hold(&self, key: &str, now_ms: i64) -> Result<(), Self::Error>;

    /// 锁额转正式分录；请求必须含一条借记该账户、金额等于锁额的分录。
    fn capture_hold(
        &self,
        hold_key: &str,
        req: &LedgerPostingInput,
        now_ms: i64,
    ) -> Result<LedgerTransactionRow, Self::Error>;

    // -- 流水与守恒 ---------------------------------------------------------

    fn statement(
        &self,
        account: &str,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<LedgerStatementPage, Self::Error>;

    /// 全账本按币种守恒：每个币种分录和为 0。
    fn total_sum_is_zero(&self) -> Result<bool, Self::Error>;

    /// 校验每笔 journal 内部借贷相抵。
    fn verify_journals(&self) -> Result<(), Self::Error>;

    // -- 日结 ---------------------------------------------------------------

    /// 写不可变日结快照；同一天重复日结参数必须完全一致。
    fn close_range(
        &self,
        day: &str,
        start_ms: i64,
        end_ms: i64,
        now_ms: i64,
    ) -> Result<Vec<LedgerClosingReport>, Self::Error>;

    fn closings(&self, day: &str) -> Result<Vec<LedgerClosingReport>, Self::Error>;

    /// 复核日结快照与当前分录一致。
    fn verify_closing(&self, day: &str) -> Result<(), Self::Error>;

    fn closing_balances(
        &self,
        day: &str,
        currency: &str,
    ) -> Result<Vec<LedgerClosingBalance>, Self::Error>;
}
