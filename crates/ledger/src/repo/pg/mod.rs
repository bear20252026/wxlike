//! PostgreSQL 账本仓储（G00-04）原生 async 实现。
//!
//! 物理表名沿用 `schema/proposals/G06/0001_ledger_commerce.sql` 的 `ledger_*`
//! （`ledger_accounts` / `ledger_journals` / `ledger_entries` / `ledger_holds` /
//! `ledger_closings` / `ledger_closing_balances`），不臆造表名。
//!
//! # 与 SQLite 语义对齐的并发手段
//!
//! SQLite 侧靠 `IMMEDIATE` 事务把"先查可用余额再写锁额/分录"串行化；PG 侧用：
//!
//! * 借记账户 `SELECT ... FROM ledger_accounts WHERE name=$1 FOR UPDATE` 行锁，
//!   串行化同一资产账户的并发透支检查；
//! * `ledger_journals.business_key` 唯一约束 + `INSERT ... ON CONFLICT DO NOTHING`
//!   处理并发重复幂等键，冲突后回查摘要分流重放/参数冲突；
//! * 锁额/捕获的状态条件更新（`WHERE status='held'`，`rows_affected==1`）做 CAS。
//!
//! 所有写操作在一个 PG 事务内完成（`BEGIN/COMMIT`），与 SQLite `IMMEDIATE` 事务
//! 的原子边界对应。
//!
//! 本实现是 [`super::LedgerRepo`] 异步端口的 PostgreSQL 后端：方法直接 `self.pool`
//! 上 `.await`，不持有专属同步桥 runtime，也不在同步上下文内驱动 future。

pub(crate) mod helpers;
pub(crate) mod hold;
pub(crate) mod posting;
mod schema;

use sqlx::postgres::PgPool;
use sqlx::Row;
use wxlike_persistence::{
    LedgerAccountRow, LedgerClosingBalance, LedgerClosingReport, LedgerHoldRow, LedgerPostReport,
    LedgerPostingInput, LedgerStatementPage, LedgerTransactionRow,
};

use crate::model::AccountType;
use crate::repo::LedgerRepo;
use crate::{LedgerError, Result};

use helpers::*;
use hold::*;
use posting::*;
use schema::PG_LEDGER_SCHEMA_SQL;

/// PostgreSQL 账本仓储：内部只持有共享连接池，方法全部原生 async。
#[derive(Clone)]
pub struct PgLedgerRepo {
    pool: PgPool,
}

impl PgLedgerRepo {
    /// 从已存在的池构造（测试共享池时用）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 懒打开连接池并跑 `SELECT 1` 健康检查。`url` 为 sqlx 风格 DSN。
    ///
    /// 懒建池不触碰 runtime；健康检查在调用方当前 async 上下文内 `.await`。
    pub async fn open(url: &str) -> Result<Self> {
        let pool = PgPool::connect_lazy(url).map_err(LedgerError::PgStorage)?;
        sqlx::query("SELECT 1")
            .execute(&pool)
            .await
            .map_err(LedgerError::PgStorage)?;
        Ok(Self { pool })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 在当前连接的 search_path 下执行账本 DDL（测试建表用）。
    pub async fn init_schema(&self) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        sqlx::raw_sql(PG_LEDGER_SCHEMA_SQL)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }
}

impl LedgerRepo for PgLedgerRepo {
    async fn create_account(
        &self,
        name: &str,
        kind: &str,
        currency: &str,
        fund_class: &str,
        owner_id: &str,
        now_ms: i64,
    ) -> Result<()> {
        if name.is_empty() || name.len() > 200 {
            return Err(LedgerError::BadInput("account name"));
        }
        if owner_id.len() > 200 {
            return Err(LedgerError::BadInput("account owner"));
        }
        AccountType::parse(kind).ok_or(LedgerError::BadAccountType)?;
        crate::model::FundClass::parse(fund_class).ok_or(LedgerError::BadInput("fund class"))?;
        // 与 SQLite `create_account_in` 对齐：币种必须先解析，非法币种不得落库。
        wxlike_types::Currency::parse(currency)?;
        let mut conn = self.pool.acquire().await?;
        helpers::create_account_on(
            &mut conn, name, kind, currency, fund_class, owner_id, now_ms,
        )
        .await
    }

    async fn load_account(&self, name: &str) -> Result<Option<LedgerAccountRow>> {
        let mut conn = self.pool.acquire().await?;
        let row = sqlx::query(
            "SELECT kind, currency, fund_class, owner_id, created_at
             FROM ledger_accounts WHERE name = $1",
        )
        .bind(name)
        .fetch_optional(&mut *conn)
        .await?;
        Ok(row.map(|r| LedgerAccountRow {
            name: name.to_string(),
            kind: r.get(0),
            currency: r.get(1),
            fund_class: r.get(2),
            owner_id: r.get(3),
            created_at: r.get(4),
        }))
    }

    async fn balance_minor(&self, account: &str) -> Result<i64> {
        let mut conn = self.pool.acquire().await?;
        // 与 SQLite 一致：账户不存在先报 UnknownAccount。
        load_account_meta(&mut conn, account)
            .await?
            .ok_or_else(|| LedgerError::UnknownAccount(account.to_string()))?;
        balance_sum(&mut conn, account).await
    }

    async fn locked_minor(&self, account: &str) -> Result<i64> {
        let mut conn = self.pool.acquire().await?;
        load_account_meta(&mut conn, account)
            .await?
            .ok_or_else(|| LedgerError::UnknownAccount(account.to_string()))?;
        locked_sum(&mut conn, account).await
    }

    async fn available_minor(&self, account: &str) -> Result<i64> {
        // 单事务：先锁账户行，再在同一快照内读 booked/locked，避免两次独立查询
        // 各自取快照导致的撕裂读（余额与冻结来自不同时间点）。
        let mut tx = self.pool.begin().await?;
        load_account_meta(&mut tx, account)
            .await?
            .ok_or_else(|| LedgerError::UnknownAccount(account.to_string()))?;
        sqlx::query("SELECT 1 FROM ledger_accounts WHERE name = $1 FOR UPDATE")
            .bind(account)
            .execute(&mut *tx)
            .await?;
        let booked = balance_sum(&mut tx, account).await?;
        let held = locked_sum(&mut tx, account).await?;
        let available = booked
            .checked_sub(held)
            .ok_or(LedgerError::VolumeOverflow {
                account: account.to_string(),
                current: booked,
                amount: -held,
            })?;
        tx.commit().await?;
        Ok(available)
    }

    async fn post_checked(
        &self,
        req: &LedgerPostingInput,
        now_ms: i64,
    ) -> Result<LedgerPostReport> {
        let model_req = super::build_request(req)?;
        let digest = crate::request_digest(&model_req)?;
        post_checked_async(&self.pool, req, now_ms, &digest).await
    }

    async fn transaction_by_key(&self, business_key: &str) -> Result<Option<LedgerTransactionRow>> {
        let mut conn = self.pool.acquire().await?;
        load_transaction_by_key(&mut conn, business_key).await
    }

    async fn stored_request_digest(&self, business_key: &str) -> Result<Option<String>> {
        let v: Option<String> = sqlx::query_scalar(
            "SELECT request_digest FROM ledger_journals WHERE business_key = $1",
        )
        .bind(business_key)
        .fetch_optional(&self.pool)
        .await?;
        Ok(v)
    }

    async fn hold(
        &self,
        key: &str,
        account: &str,
        amount_minor: i64,
        currency: &str,
        now_ms: i64,
    ) -> Result<LedgerHoldRow> {
        if key.is_empty() || key.len() > 200 {
            return Err(LedgerError::BadInput("hold key"));
        }
        if amount_minor <= 0 {
            return Err(LedgerError::NonPositiveAmount);
        }
        let amount_str = amount_minor.to_string();
        let digest = crate::request_digest_hex(&["hold", account, currency, amount_str.as_str()]);
        hold_async(
            &self.pool,
            key,
            account,
            amount_minor,
            currency,
            now_ms,
            &digest,
        )
        .await
    }

    async fn release_hold(&self, key: &str, now_ms: i64) -> Result<()> {
        release_hold_async(&self.pool, key, now_ms).await
    }

    async fn capture_hold(
        &self,
        hold_key: &str,
        req: &LedgerPostingInput,
        now_ms: i64,
    ) -> Result<LedgerTransactionRow> {
        let model_req = super::build_request(req)?;
        let digest = crate::request_digest(&model_req)?;
        capture_hold_async(&self.pool, hold_key, req, now_ms, &digest).await
    }

    async fn statement(
        &self,
        account: &str,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<LedgerStatementPage> {
        let limit = limit.clamp(1, crate::MAX_PAGE);
        let cursor = cursor.unwrap_or(0).max(0);
        let mut conn = self.pool.acquire().await?;
        helpers::statement_on(&mut conn, account, cursor, limit).await
    }

    async fn total_sum_is_zero(&self) -> Result<bool> {
        let mut conn = self.pool.acquire().await?;
        helpers::total_sum_is_zero_on(&mut conn).await
    }

    async fn verify_journals(&self) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        helpers::verify_journals_on(&mut conn).await
    }

    async fn close_range(
        &self,
        day: &str,
        start_ms: i64,
        end_ms: i64,
        now_ms: i64,
    ) -> Result<Vec<LedgerClosingReport>> {
        if day.is_empty() || day.len() > 10 || start_ms >= end_ms {
            return Err(LedgerError::BadInput("closing day/range"));
        }
        let mut tx = self.pool.begin().await?;
        let currencies: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT currency FROM ledger_entries
             WHERE created_at >= $1 AND created_at < $2 ORDER BY currency",
        )
        .bind(start_ms)
        .bind(end_ms)
        .fetch_all(&mut *tx)
        .await?;
        let mut reports = Vec::new();
        for currency in currencies {
            // 与 SQLite `Currency::parse` 对齐：拒绝库里/入参的非法币种字符串。
            let _ = crate::Currency::parse(&currency)?;
            let report = build_closing(&mut tx, day, &currency, start_ms, end_ms, now_ms).await?;
            // 幂等重放时 save_closing 返回首次落库报告（保留原始 closed_at）。
            let saved = save_closing(&mut tx, &report).await?;
            reports.push(saved);
        }
        tx.commit().await?;
        Ok(reports)
    }

    async fn closings(&self, day: &str) -> Result<Vec<LedgerClosingReport>> {
        let mut conn = self.pool.acquire().await?;
        let currencies: Vec<String> = sqlx::query_scalar(
            "SELECT currency FROM ledger_closings WHERE day = $1 ORDER BY currency",
        )
        .bind(day)
        .fetch_all(&mut *conn)
        .await?;
        let mut out = Vec::new();
        for currency in currencies {
            let _ = crate::Currency::parse(&currency)?;
            if let Some(r) = closing_report(&mut conn, day, &currency).await? {
                out.push(r);
            }
        }
        Ok(out)
    }

    async fn verify_closing(&self, day: &str) -> Result<()> {
        let mut conn = self.pool.acquire().await?;
        let currencies: Vec<String> = sqlx::query_scalar(
            "SELECT currency FROM ledger_closings WHERE day = $1 ORDER BY currency",
        )
        .bind(day)
        .fetch_all(&mut *conn)
        .await?;
        for currency in currencies {
            let _ = crate::Currency::parse(&currency)?;
            let Some(report) = closing_report(&mut conn, day, &currency).await? else {
                continue;
            };
            let balances = balances_as_of(&mut conn, &report.currency, report.end_ms).await?;
            let checksum = balances_checksum(&balances);
            if checksum != report.checksum {
                return Err(LedgerError::ClosingMismatch(format!(
                    "{} {}",
                    report.day, report.currency
                )));
            }
            let (_, _, _, net) =
                period_totals(&mut conn, &report.currency, report.start_ms, report.end_ms).await?;
            if net != 0 {
                return Err(LedgerError::ConservationViolated(report.day.clone()));
            }
        }
        Ok(())
    }

    async fn closing_balances(
        &self,
        day: &str,
        currency: &str,
    ) -> Result<Vec<LedgerClosingBalance>> {
        let _ = crate::Currency::parse(currency)?;
        let rows = sqlx::query(
            "SELECT account, balance_minor FROM ledger_closing_balances
             WHERE day = $1 AND currency = $2 ORDER BY account",
        )
        .bind(day)
        .bind(currency)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(closing_balance_from_row).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::LedgerRepo;

    #[tokio::test]
    async fn closing_balances_rejects_bad_currency_before_touching_db() {
        let pool = PgPool::connect_lazy("postgresql://postgres:postgres@127.0.0.1:1/wxlike")
            .expect("lazy pool");
        let repo = PgLedgerRepo::from_pool(pool);
        let outcome = repo.closing_balances("2026-01-01", "NOT_A_CURRENCY").await;
        match outcome {
            Err(LedgerError::BadCurrency(raw)) => assert_eq!(raw, "NOT_A_CURRENCY"),
            Ok(_) => panic!("invalid currency must be rejected"),
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
}
