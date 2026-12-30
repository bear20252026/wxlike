//! 账本域跨后端 DTO（G00-04 PG repository）。
//!
//! 本模块只放回读行结构，不依赖 rusqlite / sqlx，也不定义端口 trait；账本仓储
//! 异步端口 [`wxlike_ledger::repo::LedgerRepo`] 定义在 `wxlike-ledger`，
//! SQLite 与 PostgreSQL 实现分别为 `SqliteLedgerRepo` / `PgLedgerRepo`。
//!
//! 字段按**业务动作**口径对齐：金额一律最小单位 `i64`，时间一律 Unix 毫秒 `i64`。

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

// 账本仓储端口 trait 已随 A2 异步化迁入 `wxlike-ledger`（`wxlike_ledger::repo::LedgerRepo`，
// 原生 async）；本模块只保留跨后端 DTO，不再定义同步 trait。
