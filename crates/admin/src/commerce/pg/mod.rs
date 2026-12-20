//! commerce 运营域的 PostgreSQL 仓储（G00-04）。
//!
//! 物理表名沿用 admin 既有 `g14_*` 命名（`g14_merchant` / `g14_card` /
//! `g14_card_redeem` / `g14_order` / `g14_refund` / `g14_journal` /
//! `g14_recon_diff`）。这些表的权威 SQLite DDL 在
//! `crates/admin/migrations/0001_g14_ops.sql`；仓库内**没有**对应的生产 PG
//! 迁移（`schema/proposals/G06/0001` 里的 `commerce_*` 是另一域：支付意图/充值/
//! 提现/红包，属于 `crates/features/commerce`，与本后台运营域不同）。
//!
//! 因此 [`PG_G14_SCHEMA_SQL`] 是 **测试库专用**的忠实类型翻译（TEXT/BIGINT、
//! 外键、唯一约束、分录只增触发器），供 parity 测试在自建临时 schema/库执行；
//! 生产 PG 迁移由 G00 收口时补到 `ci/jobs/build/pg_migration_asserts_*.sql`，
//! 本任务文件边界不含迁移目录。
//!
//! 并发正确性（对应 SQLite 单写锁 + `IMMEDIATE`）：
//! * 退款：`SELECT ... FROM g14_order WHERE id=$1 FOR UPDATE` 锁订单行后汇总在途
//!   退款容量，`idem` 唯一约束 + `ON CONFLICT DO NOTHING` 兜底并发重复幂等键；
//! * 卡券核销：`SELECT ... FROM g14_card WHERE id=$1 FOR UPDATE` 锁卡行，状态条件
//!   更新 `WHERE state='active'`，同一张卡只核销一次；
//! * 补账分录：`(entry_no, line_no)` 唯一 + `entry_no` 先查，重复凭证拒绝。

use std::future::Future;
use std::sync::Arc;

use sqlx::postgres::{PgPool, PgPoolOptions};
use wxlike_persistence::{
    CommerceCardRow, CommerceJournalEntryRow, CommerceJournalLine, CommerceMerchantRow,
    CommerceOrderRow, CommerceReconDiffRow, CommerceRefundRow, CommerceRepo,
};
use wxlike_platform::storage::PostgresPool;

use super::repo_error::CommerceRepoError;
use super::rules::validate_journal_lines;

mod cards;
mod helpers;
mod mapping;
mod refunds;
mod schema;

use cards::redeem_card_async;
use helpers::*;
use mapping::*;
use refunds::{insert_refund_plain, request_refund_async};
pub use schema::PG_G14_SCHEMA_SQL;

/// 同步阻塞桥的驱动来源（#669 P0）。
///
/// * [`PgCommerceDriver::Owned`]：测试/独立进程经 [`PgCommerceRepo::open`]
///   自建的专属 runtime，仓储持有它的 `Arc`；
/// * [`PgCommerceDriver::Shared`]：生产路径复用平台 [`PostgresPool`] 的共享
///   runtime 与上下文感知 `block_on` 桥，不为每个仓储实例新建 runtime。
#[derive(Clone)]
pub(crate) enum PgCommerceDriver {
    Owned(Arc<tokio::runtime::Runtime>),
    Shared(PostgresPool),
}

impl PgCommerceDriver {
    fn block_on<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        match self {
            Self::Owned(runtime) => runtime.block_on(future),
            Self::Shared(pool) => pool.block_on(future),
        }
    }
}

/// PostgreSQL commerce 仓储。
#[derive(Clone)]
pub struct PgCommerceRepo {
    pub(crate) pool: PgPool,
    pub(crate) driver: PgCommerceDriver,
}

impl PgCommerceRepo {
    pub fn open(url: &str) -> Result<Self, CommerceRepoError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| CommerceRepoError::Pg(sqlx::Error::Io(e)))?;
        let pool = runtime
            .block_on(PgPoolOptions::new().max_connections(8).connect(url))
            .map_err(CommerceRepoError::from)?;
        runtime.block_on(sqlx::query("SELECT 1").execute(&pool))?;
        Ok(Self {
            pool,
            driver: PgCommerceDriver::Owned(Arc::new(runtime)),
        })
    }

    pub fn from_pool(pool: PgPool, runtime: Arc<tokio::runtime::Runtime>) -> Self {
        Self {
            pool,
            driver: PgCommerceDriver::Owned(runtime),
        }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 在驱动 runtime 上阻塞执行异步操作（供同步测试/后端桥接使用）。
    pub fn block_on<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        self.driver.block_on(future)
    }

    pub fn init_schema(&self) -> Result<(), CommerceRepoError> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            sqlx::raw_sql(PG_G14_SCHEMA_SQL).execute(&mut *conn).await?;
            Ok(())
        })
    }
}
impl CommerceRepo for PgCommerceRepo {
    type Error = CommerceRepoError;

    fn insert_merchant(&self, m: &CommerceMerchantRow) -> Result<(), Self::Error> {
        self.block_on(async {
            sqlx::query(
                "INSERT INTO g14_merchant(id, name, state, payout_masked, created_at)
                 VALUES ($1,$2,$3,$4,$5)",
            )
            .bind(&m.id)
            .bind(&m.name)
            .bind(&m.state)
            .bind(&m.payout_masked)
            .bind(m.created_at)
            .execute(&self.pool)
            .await?;
            Ok(())
        })
    }

    fn list_merchants(&self) -> Result<Vec<CommerceMerchantRow>, Self::Error> {
        self.block_on(async {
            let rows = sqlx::query(
                "SELECT id, name, state, payout_masked, created_at FROM g14_merchant ORDER BY created_at, id",
            )
            .fetch_all(&self.pool)
            .await?;
            Ok(rows.iter().map(merchant_from_row).collect())
        })
    }

    fn insert_order(&self, o: &CommerceOrderRow) -> Result<(), Self::Error> {
        self.block_on(async {
            sqlx::query(
                "INSERT INTO g14_order(id, merchant_id, internal_no, external_no, amount_cents, currency, state, created_at)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
            )
            .bind(&o.id)
            .bind(&o.merchant_id)
            .bind(&o.internal_no)
            .bind(&o.external_no)
            .bind(o.amount_cents)
            .bind(&o.currency)
            .bind(&o.state)
            .bind(o.created_at)
            .execute(&self.pool)
            .await?;
            Ok(())
        })
    }

    fn get_order(&self, id: &str) -> Result<Option<CommerceOrderRow>, Self::Error> {
        self.block_on(async {
            let row = sqlx::query(
                "SELECT id, merchant_id, internal_no, external_no, amount_cents, currency, state, created_at
                 FROM g14_order WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
            Ok(row.as_ref().map(order_from_row))
        })
    }

    fn list_orders(
        &self,
        merchant_id: Option<&str>,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<CommerceOrderRow>, Self::Error> {
        self.block_on(async {
            let rows = sqlx::query(
                "SELECT id, merchant_id, internal_no, external_no, amount_cents, currency, state, created_at
                 FROM g14_order
                 WHERE ($1::text IS NULL OR merchant_id = $1)
                   AND ($2::text IS NULL OR state = $2)
                 ORDER BY created_at DESC, id DESC LIMIT $3 OFFSET $4",
            )
            .bind(merchant_id)
            .bind(state)
            .bind(limit)
            .bind(offset)
            .fetch_all(&self.pool)
            .await?;
            Ok(rows.iter().map(order_from_row).collect())
        })
    }

    fn insert_card(&self, c: &CommerceCardRow) -> Result<(), Self::Error> {
        self.block_on(async {
            sqlx::query(
                "INSERT INTO g14_card(id, merchant_id, title, face_value_cents, state, issued_at)
                 VALUES ($1,$2,$3,$4,$5,$6)",
            )
            .bind(&c.id)
            .bind(&c.merchant_id)
            .bind(&c.title)
            .bind(c.face_value_cents)
            .bind(&c.state)
            .bind(c.issued_at)
            .execute(&self.pool)
            .await?;
            Ok(())
        })
    }

    fn get_card(&self, id: &str) -> Result<Option<CommerceCardRow>, Self::Error> {
        self.block_on(async {
            let row = sqlx::query(
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at
                 FROM g14_card WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
            Ok(row.as_ref().map(card_from_row))
        })
    }

    fn list_cards(&self, merchant_id: Option<&str>) -> Result<Vec<CommerceCardRow>, Self::Error> {
        self.block_on(async {
            let rows = sqlx::query(
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at
                 FROM g14_card WHERE ($1::text IS NULL OR merchant_id = $1)
                 ORDER BY issued_at, id",
            )
            .bind(merchant_id)
            .fetch_all(&self.pool)
            .await?;
            Ok(rows.iter().map(card_from_row).collect())
        })
    }

    fn redeem_card(
        &self,
        card_id: &str,
        order_id: &str,
        redeem_id: &str,
        at_ms: i64,
    ) -> Result<i64, Self::Error> {
        self.block_on(redeem_card_async(
            &self.pool, card_id, order_id, redeem_id, at_ms,
        ))
    }

    fn refund_by_idem(&self, idem: &str) -> Result<Option<CommerceRefundRow>, Self::Error> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            refund_by_idem(&mut conn, idem).await.map_err(Into::into)
        })
    }

    fn refund_capacity_used(&self, order_id: &str) -> Result<i64, Self::Error> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            capacity_used(&mut conn, order_id).await.map_err(Into::into)
        })
    }

    fn insert_refund(&self, refund: &CommerceRefundRow) -> Result<(), Self::Error> {
        self.block_on(insert_refund_plain(&self.pool, refund))
    }

    fn request_refund(
        &self,
        refund: &CommerceRefundRow,
    ) -> Result<(CommerceRefundRow, bool), Self::Error> {
        self.block_on(request_refund_async(&self.pool, refund))
    }

    fn get_refund(&self, id: &str) -> Result<Option<CommerceRefundRow>, Self::Error> {
        self.block_on(async {
            let row = sqlx::query(
                "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by,
                        second_approver, idem, created_at, updated_at
                 FROM g14_refund WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
            Ok(row.as_ref().map(refund_from_row))
        })
    }

    fn list_refunds(&self) -> Result<Vec<CommerceRefundRow>, Self::Error> {
        self.block_on(async {
            let rows = sqlx::query(
                "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by,
                        second_approver, idem, created_at, updated_at
                 FROM g14_refund ORDER BY created_at, id",
            )
            .fetch_all(&self.pool)
            .await?;
            Ok(rows.iter().map(refund_from_row).collect())
        })
    }

    fn insert_journal(
        &self,
        entry_no: &str,
        memo: &str,
        source: &str,
        created_by: &str,
        lines: &[CommerceJournalLine],
        now_ms: i64,
    ) -> Result<Vec<CommerceJournalEntryRow>, Self::Error> {
        validate_journal_lines(lines)?;
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let exists: Option<String> = sqlx::query_scalar(
                "SELECT entry_no FROM g14_journal WHERE entry_no = $1 LIMIT 1",
            )
            .bind(entry_no)
            .fetch_optional(&mut *tx)
            .await?;
            if exists.is_some() {
                return Err(CommerceRepoError::conflict("journal entry_no already exists"));
            }
            for (i, line) in lines.iter().enumerate() {
                let line_no = (i + 1) as i64;
                let id = format!("je_{entry_no}_{line_no}");
                sqlx::query(
                    "INSERT INTO g14_journal
                        (id, entry_no, line_no, account, direction, amount_cents, memo, source, created_by, created_at)
                     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
                )
                .bind(id)
                .bind(entry_no)
                .bind(line_no)
                .bind(&line.account)
                .bind(&line.direction)
                .bind(line.amount_cents)
                .bind(memo)
                .bind(source)
                .bind(created_by)
                .bind(now_ms)
                .execute(&mut *tx)
                .await?;
            }
            let rows = sqlx::query(
                "SELECT id, entry_no, line_no, account, direction, amount_cents, memo, source, created_by, created_at
                 FROM g14_journal WHERE entry_no = $1 ORDER BY line_no",
            )
            .bind(entry_no)
            .fetch_all(&mut *tx)
            .await?;
            let out = rows.iter().map(journal_from_row).collect();
            tx.commit().await?;
            Ok(out)
        })
    }

    fn list_journal(&self) -> Result<Vec<CommerceJournalEntryRow>, Self::Error> {
        self.block_on(async {
            let rows = sqlx::query(
                "SELECT id, entry_no, line_no, account, direction, amount_cents, memo, source, created_by, created_at
                 FROM g14_journal ORDER BY created_at, entry_no, line_no",
            )
            .fetch_all(&self.pool)
            .await?;
            Ok(rows.iter().map(journal_from_row).collect())
        })
    }

    fn import_recon_diff(&self, d: &CommerceReconDiffRow) -> Result<bool, Self::Error> {
        self.block_on(async {
            let affected = sqlx::query(
                "INSERT INTO g14_recon_diff
                    (id, batch, external_no, internal_no, kind, amount_delta_cents, state, note,
                     resolved_by, resolved_at)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
                 ON CONFLICT (batch, external_no) DO NOTHING",
            )
            .bind(&d.id)
            .bind(&d.batch)
            .bind(&d.external_no)
            .bind(&d.internal_no)
            .bind(&d.kind)
            .bind(d.amount_delta_cents)
            .bind(&d.state)
            .bind(&d.note)
            .bind(&d.resolved_by)
            .bind(d.resolved_at)
            .execute(&self.pool)
            .await?
            .rows_affected();
            Ok(affected == 1)
        })
    }

    fn list_recon_diffs(
        &self,
        batch: Option<&str>,
    ) -> Result<Vec<CommerceReconDiffRow>, Self::Error> {
        self.block_on(async {
            let rows = sqlx::query(
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, resolved_by, resolved_at
                 FROM g14_recon_diff WHERE ($1::text IS NULL OR batch = $1)
                 ORDER BY id",
            )
            .bind(batch)
            .fetch_all(&self.pool)
            .await?;
            Ok(rows.iter().map(recon_from_row).collect())
        })
    }

    fn get_recon_diff(&self, id: &str) -> Result<Option<CommerceReconDiffRow>, Self::Error> {
        self.block_on(async {
            let row = sqlx::query(
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, resolved_by, resolved_at
                 FROM g14_recon_diff WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
            Ok(row.as_ref().map(recon_from_row))
        })
    }

    fn resolve_recon_diff(
        &self,
        id: &str,
        decision: &str,
        note: &str,
        actor: &str,
        now_ms: i64,
    ) -> Result<(), Self::Error> {
        let _ = decision;
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let state: Option<String> =
                sqlx::query_scalar("SELECT state FROM g14_recon_diff WHERE id = $1")
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await?;
            let state = state.ok_or(CommerceRepoError::NotFound)?;
            if state != "open" {
                return Err(CommerceRepoError::business("recon diff already resolved"));
            }
            let affected = sqlx::query(
                "UPDATE g14_recon_diff SET state = 'resolved', note = $1, resolved_by = $2, resolved_at = $3
                 WHERE id = $4 AND state = 'open'",
            )
            .bind(note)
            .bind(actor)
            .bind(now_ms)
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if affected != 1 {
                return Err(CommerceRepoError::conflict("recon diff state changed concurrently"));
            }
            tx.commit().await?;
            Ok(())
        })
    }
}
