//! PostgreSQL 账本仓储（G00-04）。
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
//! 本文件只保留仓储结构、连接池/runtime 构造与 [`LedgerRepo`] trait 实现（薄调度）；
//! 具体 SQL 与校验在 [`schema`]（DDL 常量）与 [`helpers`]（自由异步函数）中。

mod helpers;
mod hold;
mod posting;
mod schema;

use std::future::Future;
use std::sync::Arc;

use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::Row;
use wxlike_persistence::{
    LedgerAccountRow, LedgerClosingBalance, LedgerClosingReport, LedgerEntryRow, LedgerHoldRow,
    LedgerPostReport, LedgerPostingInput, LedgerRepo, LedgerStatementPage, LedgerTransactionRow,
};

use crate::model::AccountType;
use crate::{LedgerError, Result};

use helpers::*;
use hold::*;
use posting::*;
use schema::PG_LEDGER_SCHEMA_SQL;

/// PostgreSQL 账本仓储。内部持有连接池与专属 runtime（同步 trait 方法用
/// `block_on` 驱动 sqlx future，与 platform `PostgresPool` 同形）。
#[derive(Clone)]
pub struct PgLedgerRepo {
    pool: PgPool,
    runtime: Arc<tokio::runtime::Runtime>,
}

impl PgLedgerRepo {
    /// 打开连接池并跑 `SELECT 1`。`url` 为 sqlx 风格 DSN。
    ///
    /// 同步构造函数只能在非 Tokio 上下文调用：若当前线程已在某个 Tokio
    /// runtime 内，`runtime.block_on` 会 panic（Cannot block the current
    /// thread from within a runtime）。这里 fail-closed 返回错误，调用方应
    /// 用 `spawn_blocking` 或 [`PgLedgerRepo::from_pool`] 走异步池路径。
    pub fn open(url: &str) -> Result<Self> {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(LedgerError::PgStorage(sqlx::Error::Configuration(
                "PgLedgerRepo::open must run outside a Tokio runtime; use spawn_blocking or from_pool"
                    .into(),
            )));
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| LedgerError::PgStorage(sqlx::Error::Io(e)))?;
        let pool = runtime
            .block_on(PgPoolOptions::new().max_connections(8).connect(url))
            .map_err(LedgerError::from)?;
        runtime.block_on(sqlx::query("SELECT 1").execute(&pool))?;
        Ok(Self {
            pool,
            runtime: Arc::new(runtime),
        })
    }

    /// 从已存在的池/runtime 构造（测试共享池时用）。
    pub fn from_pool(pool: PgPool, runtime: Arc<tokio::runtime::Runtime>) -> Self {
        Self { pool, runtime }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 在仓储专属 runtime 上驱动一个 sqlx future（测试建/拆 schema 用）。
    ///
    /// 这是底层逃逸口，**不做**运行时上下文守卫；生产 trait 方法统一走
    /// 私有 `run` 守卫。
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    /// 同步 `LedgerRepo` trait 方法的安全驱动：仅在非 Tokio 上下文用专属
    /// runtime `block_on`；若在 async 运行时内被误调，返回明确的
    /// [`LedgerError::PgStorage`] 而不是让 `block_on` panic。
    fn run<F, T>(&self, future: F) -> Result<T>
    where
        F: Future<Output = Result<T>>,
    {
        if tokio::runtime::Handle::try_current().is_ok() {
            return Err(LedgerError::PgStorage(sqlx::Error::Configuration(
                "PgLedgerRepo sync method called inside a Tokio runtime; use the async pool path or spawn_blocking"
                    .into(),
            )));
        }
        self.runtime.block_on(future)
    }

    /// 在当前连接的 search_path 下执行账本 DDL（测试建表用）。
    pub fn init_schema(&self) -> Result<()> {
        self.run(async {
            let mut conn = self.pool.acquire().await?;
            sqlx::raw_sql(PG_LEDGER_SCHEMA_SQL)
                .execute(&mut *conn)
                .await?;
            Ok(())
        })
    }
}
impl LedgerRepo for PgLedgerRepo {
    type Error = LedgerError;

    fn create_account(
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
        self.run(async {
            let mut conn = self.pool.acquire().await?;
            // 先插后查：`ON CONFLICT (name) DO NOTHING` 让并发同名开户败者
            // 0 行受影响，再回查胜者参数比对——同参幂等、异参 DuplicateAccount，
            // 消除"先 SELECT 无行、并发双插"的唯一约束竞态。
            sqlx::query(
                "INSERT INTO ledger_accounts(name, kind, currency, fund_class, owner_id, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (name) DO NOTHING",
            )
            .bind(name)
            .bind(kind)
            .bind(currency)
            .bind(fund_class)
            .bind(owner_id)
            .bind(now_ms)
            .execute(&mut *conn)
            .await?;
            let existing = sqlx::query(
                "SELECT kind, currency, fund_class, owner_id FROM ledger_accounts WHERE name = $1",
            )
            .bind(name)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| LedgerError::PgStorage(sqlx::Error::RowNotFound))?;
            let same = existing.get::<String, _>(0) == kind
                && existing.get::<String, _>(1) == currency
                && existing.get::<String, _>(2) == fund_class
                && existing.get::<String, _>(3) == owner_id;
            if same {
                return Ok(());
            }
            Err(LedgerError::DuplicateAccount(name.to_string()))
        })
    }

    fn load_account(&self, name: &str) -> Result<Option<LedgerAccountRow>> {
        self.run(async {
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
        })
    }

    fn balance_minor(&self, account: &str) -> Result<i64> {
        self.run(async {
            let mut conn = self.pool.acquire().await?;
            // 与 SQLite 一致：账户不存在先报 UnknownAccount。
            load_account_meta(&mut conn, account)
                .await?
                .ok_or_else(|| LedgerError::UnknownAccount(account.to_string()))?;
            balance_sum(&mut conn, account).await
        })
    }

    fn locked_minor(&self, account: &str) -> Result<i64> {
        self.run(async {
            let mut conn = self.pool.acquire().await?;
            load_account_meta(&mut conn, account)
                .await?
                .ok_or_else(|| LedgerError::UnknownAccount(account.to_string()))?;
            locked_sum(&mut conn, account).await
        })
    }

    fn available_minor(&self, account: &str) -> Result<i64> {
        self.run(async {
            // 单事务：先锁账户行，再在同一快照内读 booked/locked，避免两次
            // 独立 block_on 各自取快照导致的撕裂读（余额与冻结来自不同时间点）。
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
        })
    }

    fn post_checked(&self, req: &LedgerPostingInput, now_ms: i64) -> Result<LedgerPostReport> {
        let model_req = super::build_request(req)?;
        let digest = crate::request_digest(&model_req)?;
        self.run(post_checked_async(&self.pool, req, now_ms, &digest))
    }

    fn transaction_by_key(&self, business_key: &str) -> Result<Option<LedgerTransactionRow>> {
        self.run(async {
            let mut conn = self.pool.acquire().await?;
            load_transaction_by_key(&mut conn, business_key).await
        })
    }

    fn stored_request_digest(&self, business_key: &str) -> Result<Option<String>> {
        self.run(async {
            let v: Option<String> = sqlx::query_scalar(
                "SELECT request_digest FROM ledger_journals WHERE business_key = $1",
            )
            .bind(business_key)
            .fetch_optional(&self.pool)
            .await?;
            Ok(v)
        })
    }

    fn hold(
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
        self.run(hold_async(
            &self.pool,
            key,
            account,
            amount_minor,
            currency,
            now_ms,
            &digest,
        ))
    }

    fn release_hold(&self, key: &str, now_ms: i64) -> Result<()> {
        self.run(release_hold_async(&self.pool, key, now_ms))
    }

    fn capture_hold(
        &self,
        hold_key: &str,
        req: &LedgerPostingInput,
        now_ms: i64,
    ) -> Result<LedgerTransactionRow> {
        let model_req = super::build_request(req)?;
        let digest = crate::request_digest(&model_req)?;
        self.run(capture_hold_async(
            &self.pool, hold_key, req, now_ms, &digest,
        ))
    }

    fn statement(
        &self,
        account: &str,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<LedgerStatementPage> {
        let limit = limit.clamp(1, crate::MAX_PAGE);
        let cursor = cursor.unwrap_or(0).max(0);
        self.run(async {
            let mut conn = self.pool.acquire().await?;
            let meta = load_account_meta(&mut conn, account)
                .await?
                .ok_or_else(|| LedgerError::UnknownAccount(account.to_string()))?;
            let rows = sqlx::query(
                "SELECT id, journal_id, seq, account, amount_minor, currency, memo, created_at
                 FROM ledger_entries WHERE account = $1 AND id > $2
                 ORDER BY id ASC LIMIT $3",
            )
            .bind(account)
            .bind(cursor)
            .bind((limit as i64) + 1)
            .fetch_all(&mut *conn)
            .await?;
            let mut items = Vec::with_capacity(rows.len());
            for r in &rows {
                items.push(LedgerEntryRow {
                    id: r.get(0),
                    journal_id: r.get(1),
                    seq: r.get::<i32, _>(2) as i64,
                    account: r.get(3),
                    amount_minor: r.get(4),
                    currency: r.get(5),
                    memo: r.get(6),
                    created_at: r.get(7),
                });
            }
            let has_more = items.len() > limit as usize;
            if has_more {
                items.truncate(limit as usize);
            }
            let next_cursor = items.last().map(|e| e.id);
            Ok(LedgerStatementPage {
                items,
                next_cursor,
                has_more,
                currency: meta.currency,
            })
        })
    }

    fn total_sum_is_zero(&self) -> Result<bool> {
        self.run(async {
            let bad: Option<String> = sqlx::query_scalar(
                "SELECT currency FROM ledger_entries
                 GROUP BY currency HAVING SUM(amount_minor)::bigint <> 0 LIMIT 1",
            )
            .fetch_optional(&self.pool)
            .await?;
            Ok(bad.is_none())
        })
    }

    fn verify_journals(&self) -> Result<()> {
        self.run(async {
            let bad: Option<String> = sqlx::query_scalar(
                "SELECT journal_id FROM ledger_entries
                 GROUP BY journal_id HAVING SUM(amount_minor)::bigint <> 0 LIMIT 1",
            )
            .fetch_optional(&self.pool)
            .await?;
            match bad {
                Some(id) => Err(LedgerError::ConservationViolated(id)),
                None => Ok(()),
            }
        })
    }

    fn close_range(
        &self,
        day: &str,
        start_ms: i64,
        end_ms: i64,
        now_ms: i64,
    ) -> Result<Vec<LedgerClosingReport>> {
        if day.is_empty() || day.len() > 10 || start_ms >= end_ms {
            return Err(LedgerError::BadInput("closing day/range"));
        }
        self.run(async {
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
                let report =
                    build_closing(&mut tx, day, &currency, start_ms, end_ms, now_ms).await?;
                // 幂等重放时 save_closing 返回首次落库报告（保留原始 closed_at）。
                let saved = save_closing(&mut tx, &report).await?;
                reports.push(saved);
            }
            tx.commit().await?;
            Ok(reports)
        })
    }

    fn closings(&self, day: &str) -> Result<Vec<LedgerClosingReport>> {
        self.run(async {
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
        })
    }

    fn verify_closing(&self, day: &str) -> Result<()> {
        self.run(async {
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
                    period_totals(&mut conn, &report.currency, report.start_ms, report.end_ms)
                        .await?;
                if net != 0 {
                    return Err(LedgerError::ConservationViolated(report.day.clone()));
                }
            }
            Ok(())
        })
    }

    fn closing_balances(&self, day: &str, currency: &str) -> Result<Vec<LedgerClosingBalance>> {
        let _ = crate::Currency::parse(currency)?;
        self.run(async {
            let rows = sqlx::query(
                "SELECT account, balance_minor FROM ledger_closing_balances
                 WHERE day = $1 AND currency = $2 ORDER BY account",
            )
            .bind(day)
            .bind(currency)
            .fetch_all(&self.pool)
            .await?;
            Ok(rows.iter().map(closing_balance_from_row).collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_persistence::LedgerRepo;

    #[test]
    fn open_inside_tokio_runtime_fails_closed() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            match PgLedgerRepo::open("postgresql://postgres:postgres@127.0.0.1:1/wxlike") {
                Err(LedgerError::PgStorage(_)) => {}
                Ok(_) => panic!("open inside tokio runtime must fail closed"),
                Err(other) => panic!("unexpected open error: {other:?}"),
            }
        });
    }

    #[test]
    fn closing_balances_rejects_bad_currency_before_touching_db() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let pool = {
            let _guard = runtime.enter();
            PgPoolOptions::new()
                .connect_lazy("postgresql://postgres:postgres@127.0.0.1:1/wxlike")
                .expect("lazy pool")
        };
        let repo = PgLedgerRepo {
            pool,
            runtime: Arc::new(runtime),
        };
        match repo.closing_balances("2026-01-01", "NOT_A_CURRENCY") {
            Err(LedgerError::BadCurrency(raw)) => assert_eq!(raw, "NOT_A_CURRENCY"),
            Ok(_) => panic!("invalid currency must be rejected"),
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn sync_run_inside_tokio_runtime_fails_closed() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("inner runtime");
        let pool = {
            let _guard = runtime.enter();
            PgPoolOptions::new()
                .connect_lazy("postgresql://postgres:postgres@127.0.0.1:1/wxlike")
                .expect("lazy pool")
        };
        let repo = PgLedgerRepo {
            pool,
            runtime: Arc::new(runtime),
        };
        let rt = tokio::runtime::Runtime::new().expect("outer runtime");
        rt.block_on(async {
            match repo.load_account("alice") {
                Err(LedgerError::PgStorage(_)) => {}
                Ok(_) => panic!("sync trait call inside tokio runtime must fail closed"),
                Err(other) => panic!("unexpected run error: {other:?}"),
            }
        });
        drop(repo);
    }
}
