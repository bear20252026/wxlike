//! 账本仓储（G00-04）——单一异步端口。
//!
//! 端口 trait [`LedgerRepo`] 定义在本 crate；SQLite 实现 [`SqliteLedgerRepo`] 与
//! PostgreSQL 实现 [`pg::PgLedgerRepo`] 是同一 async 端口的两个后端，不存在第二套
//! 同步写法或同步桥。
//!
//! * [`SqliteLedgerRepo`]：委托既有 `store::*_in` 自由函数（SQLite 语义逐字保留）；
//! * [`pg::PgLedgerRepo`]：sqlx + 真实 PostgreSQL，原生 async，物理表 `ledger_*`。
//!
//! ledger 是底层 crate，不依赖 `wxlike-platform`。PG 仓储直接在 `self.pool` 上
//! `.await`，不再持有专属同步桥 runtime。

pub(crate) mod pg;

use rusqlite::Connection;
use wxlike_persistence::{
    LedgerAccountRow, LedgerApplyOutcome, LedgerClosingBalance, LedgerClosingReport,
    LedgerEntryRow, LedgerHoldRow, LedgerPostReport, LedgerPostingInput, LedgerStatementPage,
    LedgerTransactionRow,
};

use crate::model::{
    AccountSpec, AccountType, Asset, ClosingBalance, ClosingReport, Entry, FundClass, Hold,
    LedgerTransaction, Metadata, PostingLine, PostingRequest, StatementPage,
};
use crate::{
    available_minor, balance_minor, capture_hold_in, close_range_in, closing_balances_in,
    closings_in, create_account_in, hold_in, load_account, locked_minor, post_checked_in,
    release_hold_in, statement_in, stored_request_digest, total_sum_is_zero, transaction_by_key,
    verify_closing_in, verify_journals, LedgerError, Result,
};
use wxlike_types::{Currency, Money};

pub use pg::PgLedgerRepo;

/// 账本唯一异步端口。SQLite / PostgreSQL 各自决定表名、占位符与并发控制；
/// 方法语义（余额口径、幂等摘要、available/locked 计算、日结校验）必须一致。
#[allow(async_fn_in_trait)] // 单一 async 端口，调用方均为 async 上下文；见 A2 方案
pub trait LedgerRepo {
    /// 开户；同参数幂等，异参数返回冲突错误。
    async fn create_account(
        &self,
        name: &str,
        kind: &str,
        currency: &str,
        fund_class: &str,
        owner_id: &str,
        now_ms: i64,
    ) -> Result<()>;

    async fn load_account(&self, name: &str) -> Result<Option<LedgerAccountRow>>;

    /// 已入账余额（不含锁额）= 该账户全部分录金额之和。
    async fn balance_minor(&self, account: &str) -> Result<i64>;

    /// 冻结中金额 = `status='held'` 的锁额之和。
    async fn locked_minor(&self, account: &str) -> Result<i64>;

    /// 可用余额 = 已入账 - 冻结（溢出即拒绝）。
    async fn available_minor(&self, account: &str) -> Result<i64>;

    /// 记账并区分新入账 / 幂等重放；同键异参返回幂等冲突。
    async fn post_checked(&self, req: &LedgerPostingInput, now_ms: i64)
        -> Result<LedgerPostReport>;

    async fn transaction_by_key(&self, business_key: &str) -> Result<Option<LedgerTransactionRow>>;

    /// 只读回业务键冻结的请求摘要（不加载分录）。
    async fn stored_request_digest(&self, business_key: &str) -> Result<Option<String>>;

    /// 冻结可用余额；同键同参幂等返回既有锁额。
    async fn hold(
        &self,
        key: &str,
        account: &str,
        amount_minor: i64,
        currency: &str,
        now_ms: i64,
    ) -> Result<LedgerHoldRow>;

    /// 解冻；重复解冻幂等，已捕获返回错误。
    async fn release_hold(&self, key: &str, now_ms: i64) -> Result<()>;

    /// 锁额转正式分录；请求必须含一条借记该账户、金额等于锁额的分录。
    async fn capture_hold(
        &self,
        hold_key: &str,
        req: &LedgerPostingInput,
        now_ms: i64,
    ) -> Result<LedgerTransactionRow>;

    async fn statement(
        &self,
        account: &str,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<LedgerStatementPage>;

    /// 全账本按币种守恒：每个币种分录和为 0。
    async fn total_sum_is_zero(&self) -> Result<bool>;

    /// 校验每笔 journal 内部借贷相抵。
    async fn verify_journals(&self) -> Result<()>;

    /// 写不可变日结快照；同一天重复日结参数必须完全一致。
    async fn close_range(
        &self,
        day: &str,
        start_ms: i64,
        end_ms: i64,
        now_ms: i64,
    ) -> Result<Vec<LedgerClosingReport>>;

    async fn closings(&self, day: &str) -> Result<Vec<LedgerClosingReport>>;

    /// 复核日结快照与当前分录一致。
    async fn verify_closing(&self, day: &str) -> Result<()>;

    async fn closing_balances(
        &self,
        day: &str,
        currency: &str,
    ) -> Result<Vec<LedgerClosingBalance>>;
}

/// SQLite 实现。所有 SQL 与既有 `crates/ledger/src/store/*.rs` 完全一致，
/// 这里只做端口 DTO 与账本模型之间的转换，不重写业务规则。
pub struct SqliteLedgerRepo<'a> {
    conn: &'a Connection,
}

impl<'a> SqliteLedgerRepo<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }
}

fn account_to_row(a: crate::model::Account) -> LedgerAccountRow {
    LedgerAccountRow {
        name: a.name,
        kind: a.kind.as_str().to_string(),
        currency: a.currency.as_str().to_string(),
        fund_class: a.fund_class.as_str().to_string(),
        owner_id: a.owner_id,
        created_at: a.created_at,
    }
}

fn entry_to_row(e: &Entry) -> LedgerEntryRow {
    LedgerEntryRow {
        id: e.id,
        journal_id: e.journal_id.clone(),
        seq: e.seq,
        account: e.account.clone(),
        amount_minor: e.amount,
        currency: e.currency.as_str().to_string(),
        memo: e.memo.clone(),
        created_at: e.created_at,
    }
}

fn transaction_to_row(t: LedgerTransaction) -> LedgerTransactionRow {
    LedgerTransactionRow {
        id: t.id,
        business_key: t.business_key,
        kind: t.kind,
        currency: t.currency.as_str().to_string(),
        asset: t.asset.map(|a| a.canonical()),
        metadata: t
            .metadata
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        created_at: t.created_at,
        entries: t.entries.iter().map(entry_to_row).collect(),
    }
}

fn hold_to_row(h: Hold) -> LedgerHoldRow {
    LedgerHoldRow {
        business_key: h.business_key,
        account: h.account,
        amount_minor: h.amount.minor(),
        currency: h.amount.currency().as_str().to_string(),
        status: h.status.as_str().to_string(),
        journal_id: h.journal_id,
        created_at: h.created_at,
        updated_at: h.updated_at,
    }
}

fn statement_to_row(p: StatementPage) -> LedgerStatementPage {
    LedgerStatementPage {
        items: p.items.iter().map(entry_to_row).collect(),
        next_cursor: p.next_cursor,
        has_more: p.has_more,
        currency: p.currency.as_str().to_string(),
    }
}

fn closing_to_row(r: ClosingReport) -> LedgerClosingReport {
    LedgerClosingReport {
        day: r.day,
        currency: r.currency.as_str().to_string(),
        start_ms: r.start_ms,
        end_ms: r.end_ms,
        debits: r.debits,
        credits: r.credits,
        entry_count: r.entry_count,
        locked: r.locked,
        balance_total: r.balance_total,
        checksum: r.checksum,
        closed_at: r.closed_at,
    }
}

fn closing_balance_to_row(b: ClosingBalance) -> LedgerClosingBalance {
    LedgerClosingBalance {
        account: b.account,
        balance_minor: b.balance_minor,
    }
}

/// 端口输入 → 账本 `PostingRequest`（复用既有构造/校验/摘要管道）。
///
/// `pub(crate)`：`pg_tx` 外部事务内联 API 复用同一套输入校验，避免在
/// 公共异步函数里另抄一份币种/资产/元数据解析。
pub(crate) fn build_request(req: &LedgerPostingInput) -> Result<PostingRequest> {
    let currency = Currency::parse(&req.currency)?;
    let lines = req
        .lines
        .iter()
        .map(|l| PostingLine {
            account: l.account.clone(),
            amount: l.amount_minor,
        })
        .collect();
    let mut out = PostingRequest::new(req.business_key.clone(), req.kind.clone(), currency, lines)
        .with_memo(req.memo.clone());
    if let Some(asset) = &req.asset {
        out = out.with_asset(Asset::parse(asset)?);
    }
    if !req.metadata.is_empty() {
        out = out.with_metadata(Metadata::from_pairs(req.metadata.clone())?);
    }
    Ok(out)
}

impl LedgerRepo for SqliteLedgerRepo<'_> {
    async fn create_account(
        &self,
        name: &str,
        kind: &str,
        currency: &str,
        fund_class: &str,
        owner_id: &str,
        now_ms: i64,
    ) -> Result<()> {
        let spec = AccountSpec::new(
            name,
            AccountType::parse(kind).ok_or(LedgerError::BadAccountType)?,
            Currency::parse(currency)?,
        )
        .with_fund_class(FundClass::parse(fund_class).ok_or(LedgerError::BadInput("fund class"))?)
        .with_owner(owner_id);
        create_account_in(self.conn, &spec, now_ms)
    }

    async fn load_account(&self, name: &str) -> Result<Option<LedgerAccountRow>> {
        Ok(load_account(self.conn, name)?.map(account_to_row))
    }

    async fn balance_minor(&self, account: &str) -> Result<i64> {
        balance_minor(self.conn, account)
    }

    async fn locked_minor(&self, account: &str) -> Result<i64> {
        locked_minor(self.conn, account)
    }

    async fn available_minor(&self, account: &str) -> Result<i64> {
        available_minor(self.conn, account)
    }

    async fn post_checked(
        &self,
        req: &LedgerPostingInput,
        now_ms: i64,
    ) -> Result<LedgerPostReport> {
        let model_req = build_request(req)?;
        let report = post_checked_in(self.conn, &model_req, now_ms)?;
        Ok(LedgerPostReport {
            transaction: transaction_to_row(report.transaction),
            outcome: match report.outcome {
                crate::ApplyOutcome::Applied => LedgerApplyOutcome::Applied,
                crate::ApplyOutcome::Replayed => LedgerApplyOutcome::Replayed,
            },
        })
    }

    async fn transaction_by_key(&self, business_key: &str) -> Result<Option<LedgerTransactionRow>> {
        Ok(transaction_by_key(self.conn, business_key)?.map(transaction_to_row))
    }

    async fn stored_request_digest(&self, business_key: &str) -> Result<Option<String>> {
        stored_request_digest(self.conn, business_key)
    }

    async fn hold(
        &self,
        key: &str,
        account: &str,
        amount_minor: i64,
        currency: &str,
        now_ms: i64,
    ) -> Result<LedgerHoldRow> {
        let money = Money::from_minor(amount_minor, Currency::parse(currency)?);
        Ok(hold_to_row(hold_in(
            self.conn, key, account, money, now_ms,
        )?))
    }

    async fn release_hold(&self, key: &str, now_ms: i64) -> Result<()> {
        release_hold_in(self.conn, key, now_ms)
    }

    async fn capture_hold(
        &self,
        hold_key: &str,
        req: &LedgerPostingInput,
        now_ms: i64,
    ) -> Result<LedgerTransactionRow> {
        let model_req = build_request(req)?;
        Ok(transaction_to_row(capture_hold_in(
            self.conn, hold_key, &model_req, now_ms,
        )?))
    }

    async fn statement(
        &self,
        account: &str,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<LedgerStatementPage> {
        Ok(statement_to_row(statement_in(
            self.conn, account, cursor, limit,
        )?))
    }

    async fn total_sum_is_zero(&self) -> Result<bool> {
        total_sum_is_zero(self.conn)
    }

    async fn verify_journals(&self) -> Result<()> {
        verify_journals(self.conn)
    }

    async fn close_range(
        &self,
        day: &str,
        start_ms: i64,
        end_ms: i64,
        now_ms: i64,
    ) -> Result<Vec<LedgerClosingReport>> {
        Ok(close_range_in(self.conn, day, start_ms, end_ms, now_ms)?
            .into_iter()
            .map(closing_to_row)
            .collect())
    }

    async fn closings(&self, day: &str) -> Result<Vec<LedgerClosingReport>> {
        Ok(closings_in(self.conn, day)?
            .into_iter()
            .map(closing_to_row)
            .collect())
    }

    async fn verify_closing(&self, day: &str) -> Result<()> {
        verify_closing_in(self.conn, day)
    }

    async fn closing_balances(
        &self,
        day: &str,
        currency: &str,
    ) -> Result<Vec<LedgerClosingBalance>> {
        Ok(
            closing_balances_in(self.conn, day, Currency::parse(currency)?)?
                .into_iter()
                .map(closing_balance_to_row)
                .collect(),
        )
    }
}
