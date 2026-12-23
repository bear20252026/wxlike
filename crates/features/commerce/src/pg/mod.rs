//! PostgreSQL 后端（#684 Stage 3B-1d）。
//!
//! `Commerce` 保持同步公开面（server 的 `spawn_blocking` worker、dev faucet 与
//! `AccountFundsGate` 同步 trait 都按同步调用）。这里用独立 tokio runtime 驱动
//! sqlx，并兼容三种调用上下文：
//! * 无当前 runtime（生产 `spawn_blocking` 线程 / 同步测试）：直接 `block_on`；
//! * multi-thread runtime worker：`block_in_place` 退出调用方上下文后在专属
//!   runtime 驱动（不嵌套 runtime）；
//! * current-thread runtime：`std::thread::scope` 临时线程兜底。
//!
//! 资金写入与 `wxlike-ledger::pg_tx` 共用同一个 `sqlx::Transaction`，保证
//! commerce_* 业务表与 ledger_* 分录原子提交/回滚。

mod cards_entitlements;
mod orders;
mod payments;
mod settlement;
mod settlement_recon;
mod transfers_redpackets;

pub(crate) use cards_entitlements::{CardIssueCtx, EntitlementIssueCtx};
pub(crate) use transfers_redpackets::RedPacketCreate;

use std::future::Future;
use std::sync::Arc;

use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::PgConnection;
use tokio::runtime::{Handle, Runtime, RuntimeFlavor};
use wxlike_ledger::{Currency, Entry, LedgerError, PostingLine, PostingRequest, StatementPage};
use wxlike_persistence::{LedgerPostingInput, LedgerPostingLine};

use crate::accounts::WalletBalance;
use crate::error::{CommerceError, Result};
use crate::store;
use crate::FundClass;

pub(crate) struct PgBackend {
    pub(crate) pool: PgPool,
    runtime: Arc<Runtime>,
}

fn block_on_dedicated<F>(runtime: &Runtime, future: F) -> F::Output
where
    F: Future + Send,
    F::Output: Send,
{
    let Ok(handle) = Handle::try_current() else {
        return runtime.block_on(future);
    };
    if handle.runtime_flavor() == RuntimeFlavor::MultiThread {
        return tokio::task::block_in_place(|| runtime.block_on(future));
    }
    std::thread::scope(|scope| {
        scope
            .spawn(|| runtime.block_on(future))
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

impl PgBackend {
    /// 打开连接池并跑 `SELECT 1`；在 tokio 上下文中会先切到独立线程构建
    /// 专属 runtime，避免 "Cannot start a runtime from within a runtime"。
    pub(crate) fn open(url: &str) -> Result<Self> {
        if Handle::try_current().is_ok() {
            return std::thread::scope(|scope| {
                scope
                    .spawn(|| Self::open_fresh(url))
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            });
        }
        Self::open_fresh(url)
    }

    fn open_fresh(url: &str) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|error| CommerceError::PgStorage(sqlx::Error::Io(error)))?;
        let pool = runtime
            .block_on(async { PgPoolOptions::new().max_connections(8).connect(url).await })
            .map_err(CommerceError::PgStorage)?;
        let this = Self {
            pool,
            runtime: Arc::new(runtime),
        };
        this.block_on(async {
            sqlx::query("SELECT 1").execute(&this.pool).await?;
            Ok(())
        })?;
        Ok(this)
    }

    /// 在专属 runtime 上驱动一个 commerce 结果 future。
    ///
    /// 返回类型固定为 `Result<T, CommerceError>`：这样各域 `self.block_on(async {
    /// ... ? ... Ok(x) })` 里的 `?` 有唯一目标错误类型（`CommerceError`），
    /// 避免 async block 错误类型推断歧义；sqlx/ledger 错误经 `From` 自动归类。
    pub(crate) fn block_on<F, T>(&self, future: F) -> Result<T>
    where
        F: Future<Output = Result<T>> + Send,
        T: Send,
    {
        block_on_dedicated(&self.runtime, future)
    }

    pub(crate) fn verify_books(&self) -> Result<()> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            wxlike_ledger::pg_tx::verify_journals(&mut conn).await?;
            if !wxlike_ledger::pg_tx::total_sum_is_zero(&mut conn).await? {
                return Err(CommerceError::Ledger(LedgerError::ConservationViolated(
                    "currency total".into(),
                )));
            }
            Ok(())
        })
    }

    pub(crate) fn wallet_balance(&self, name: &str, currency: Currency) -> Result<WalletBalance> {
        let (total, locked) = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let Some(total) = wxlike_ledger::pg_tx::balance_minor(&mut conn, name).await? else {
                return Ok((0, 0));
            };
            let locked = if total == 0 {
                0
            } else {
                wxlike_ledger::pg_tx::locked_minor(&mut conn, name)
                    .await?
                    .unwrap_or(0)
            };
            Ok((total, locked))
        })?;
        Ok(WalletBalance {
            currency,
            total_minor: total,
            locked_minor: locked,
            available_minor: total - locked,
        })
    }

    pub(crate) fn wallet_statement(
        &self,
        name: &str,
        currency: Currency,
        cursor: Option<i64>,
        limit: u32,
    ) -> Result<StatementPage> {
        let page = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let exists = wxlike_ledger::pg_tx::account_exists(&mut conn, name).await?;
            if !exists {
                return Ok(None);
            }
            Ok(Some(
                wxlike_ledger::pg_tx::statement(&mut conn, name, cursor, limit).await?,
            ))
        })?;
        let Some(page) = page else {
            return Ok(StatementPage {
                items: Vec::new(),
                next_cursor: None,
                has_more: false,
                currency,
            });
        };
        let mut items = Vec::with_capacity(page.items.len());
        for item in page.items {
            items.push(Entry {
                id: item.id,
                journal_id: item.journal_id,
                seq: item.seq,
                account: item.account,
                amount: item.amount_minor,
                currency: Currency::parse(&item.currency)?,
                memo: item.memo,
                created_at: item.created_at,
            });
        }
        Ok(StatementPage {
            items,
            next_cursor: page.next_cursor,
            has_more: page.has_more,
            currency: Currency::parse(&page.currency)?,
        })
    }

    pub(crate) fn sandbox_credit(
        &self,
        owner: &str,
        amount: wxlike_ledger::Money,
        business_key: &str,
        fund_class: FundClass,
        provider: &str,
        now: i64,
    ) -> Result<WalletBalance> {
        let currency = amount.currency();
        let key = format!("grant:{owner}:{business_key}");
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let wallet = ensure_wallet(&mut tx, owner, currency, fund_class, now).await?;
            let external = store::external_account(provider, currency);
            wxlike_ledger::pg_tx::create_account(
                &mut tx,
                &external,
                wxlike_ledger::AccountType::Revenue.as_str(),
                currency.as_str(),
                fund_class.as_str(),
                "",
                now,
            )
            .await?;
            let req = PostingRequest::new(
                key,
                "wallet.grant",
                currency,
                vec![
                    PostingLine::debit(external, amount.minor()),
                    PostingLine::credit(wallet.clone(), amount.minor()),
                ],
            )
            .with_memo("sandbox credit");
            let digest = wxlike_ledger::request_digest(&req)?;
            let input = posting_input(&req);
            wxlike_ledger::pg_tx::post_checked(&mut tx, &input, now, &digest).await?;
            let total = wxlike_ledger::pg_tx::balance_minor(&mut tx, &wallet)
                .await?
                .unwrap_or(0);
            let locked = wxlike_ledger::pg_tx::locked_minor(&mut tx, &wallet)
                .await?
                .unwrap_or(0);
            tx.commit().await?;
            Ok(WalletBalance {
                currency,
                total_minor: total,
                locked_minor: locked,
                available_minor: total - locked,
            })
        })
    }
}

/// 幂等建钱包（与 SQLite `store::ensure_wallet` 同参数）。
pub(crate) async fn ensure_wallet(
    conn: &mut PgConnection,
    owner: &str,
    currency: Currency,
    fund_class: FundClass,
    now: i64,
) -> Result<String> {
    store::validate_id("owner", owner)?;
    let name = store::wallet_account(owner, currency);
    wxlike_ledger::pg_tx::create_account(
        conn,
        &name,
        wxlike_ledger::AccountType::Wallet.as_str(),
        currency.as_str(),
        fund_class.as_str(),
        owner,
        now,
    )
    .await?;
    Ok(name)
}

/// 账本模型 `PostingRequest` → persistence DTO（PG 仓储/内联 API 入参）。
pub(crate) fn posting_input(req: &PostingRequest) -> LedgerPostingInput {
    LedgerPostingInput {
        business_key: req.business_key.clone(),
        kind: req.kind.clone(),
        currency: req.currency.as_str().to_string(),
        memo: req.memo.clone(),
        asset: req.asset.map(|asset| asset.canonical()),
        metadata: req
            .metadata
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        lines: req
            .lines
            .iter()
            .map(|line| LedgerPostingLine {
                account: line.account.clone(),
                amount_minor: line.amount,
            })
            .collect(),
    }
}
