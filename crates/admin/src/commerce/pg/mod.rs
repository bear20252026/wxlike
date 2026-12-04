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
use sqlx::Row;
use wxlike_persistence::{
    CommerceCardRow, CommerceJournalEntryRow, CommerceJournalLine, CommerceMerchantRow,
    CommerceOrderRow, CommerceReconDiffRow, CommerceRefundRow, CommerceRepo,
};

use super::repo_error::CommerceRepoError;
use super::rules::validate_journal_lines;

mod helpers;
mod mapping;
mod schema;

use helpers::*;
use mapping::*;
pub use schema::PG_G14_SCHEMA_SQL;

const INSERT_REFUND_SQL: &str = "INSERT INTO g14_refund (id, order_id, amount_cents, state, reason, requested_by, approved_by, second_approver, idem, created_at, updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)";
const INSERT_REFUND_ON_CONFLICT_SQL: &str = "INSERT INTO g14_refund (id, order_id, amount_cents, state, reason, requested_by, approved_by, second_approver, idem, created_at, updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT (idem) DO NOTHING";

/// PostgreSQL commerce 仓储。
#[derive(Clone)]
pub struct PgCommerceRepo {
    pub(crate) pool: PgPool,
    pub(crate) runtime: Arc<tokio::runtime::Runtime>,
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
            runtime: Arc::new(runtime),
        })
    }

    pub fn from_pool(pool: PgPool, runtime: Arc<tokio::runtime::Runtime>) -> Self {
        Self { pool, runtime }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 在专属 runtime 上阻塞执行异步操作（供同步测试/后端桥接使用）。
    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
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
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            // 锁卡行：并发核销同一卡时串行，第二个看到非 active。
            let card = sqlx::query(
                "SELECT merchant_id, face_value_cents, state FROM g14_card WHERE id = $1 FOR UPDATE",
            )
            .bind(card_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(CommerceRepoError::NotFound)?;
            let card_merchant: String = card.get(0);
            let face: i64 = card.get(1);
            let card_state: String = card.get(2);
            if card_state != "active" {
                return Err(CommerceRepoError::business("card is not active"));
            }
            let order_merchant: Option<String> = sqlx::query_scalar(
                "SELECT merchant_id FROM g14_order WHERE id = $1",
            )
            .bind(order_id)
            .fetch_optional(&mut *tx)
            .await?;
            let order_merchant = order_merchant.ok_or(CommerceRepoError::NotFound)?;
            if order_merchant != card_merchant {
                return Err(CommerceRepoError::business(
                    "card and order belong to different merchants",
                ));
            }
            let already: Option<String> = sqlx::query_scalar(
                "SELECT 1 FROM g14_card_redeem WHERE card_id = $1 AND order_id = $2",
            )
            .bind(card_id)
            .bind(order_id)
            .fetch_optional(&mut *tx)
            .await?;
            if already.is_some() {
                return Err(CommerceRepoError::business(
                    "card already redeemed for this order",
                ));
            }
            sqlx::query(
                "INSERT INTO g14_card_redeem(id, card_id, order_id, amount_cents, at_ms)
                 VALUES ($1,$2,$3,$4,$5)",
            )
            .bind(redeem_id)
            .bind(card_id)
            .bind(order_id)
            .bind(face)
            .bind(at_ms)
            .execute(&mut *tx)
            .await?;
            let affected = sqlx::query(
                "UPDATE g14_card SET state = 'redeemed' WHERE id = $1 AND state = 'active'",
            )
            .bind(card_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if affected != 1 {
                return Err(CommerceRepoError::conflict("card state changed concurrently"));
            }
            tx.commit().await?;
            Ok(face)
        })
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
        self.block_on(async {
            sqlx::query(INSERT_REFUND_SQL)
                .bind(&refund.id)
                .bind(&refund.order_id)
                .bind(refund.amount_cents)
                .bind(&refund.state)
                .bind(&refund.reason)
                .bind(&refund.requested_by)
                .bind(&refund.approved_by)
                .bind(&refund.second_approver)
                .bind(&refund.idem)
                .bind(refund.created_at)
                .bind(refund.updated_at)
                .execute(&self.pool)
                .await?;
            Ok(())
        })
    }

    fn request_refund(
        &self,
        refund: &CommerceRefundRow,
    ) -> Result<(CommerceRefundRow, bool), Self::Error> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            // 1) 幂等命中：直接重放。
            if let Some(existing) = refund_by_idem(&mut tx, &refund.idem).await? {
                tx.commit().await?;
                return Ok((existing, true));
            }
            // 2) 锁订单行，串行化同一订单的并发退款容量检查。
            let order_amount: Option<i64> =
                sqlx::query_scalar("SELECT amount_cents FROM g14_order WHERE id = $1 FOR UPDATE")
                    .bind(&refund.order_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            let order_amount = order_amount.ok_or(CommerceRepoError::NotFound)?;
            // 锁订单行后复查幂等：并发同键赢家可能已提交，先分流重放，
            // 避免在容量已满时把重复幂等键误判成容量错误（对齐 SQLite 先查 idem）。
            if let Some(existing) = refund_by_idem(&mut tx, &refund.idem).await? {
                tx.commit().await?;
                return Ok((existing, true));
            }
            if refund.amount_cents <= 0 {
                return Err(CommerceRepoError::business(
                    "refund amount must be positive",
                ));
            }
            let used = capacity_used(&mut tx, &refund.order_id).await?;
            if used
                .checked_add(refund.amount_cents)
                .is_none_or(|total| total > order_amount)
            {
                return Err(CommerceRepoError::business("refund capacity exceeded"));
            }
            // 3) 插入；ON CONFLICT 兜底并发同键（不同事务同时通过检查）。
            let affected = sqlx::query(INSERT_REFUND_ON_CONFLICT_SQL)
                .bind(&refund.id)
                .bind(&refund.order_id)
                .bind(refund.amount_cents)
                .bind(&refund.state)
                .bind(&refund.reason)
                .bind(&refund.requested_by)
                .bind(&refund.approved_by)
                .bind(&refund.second_approver)
                .bind(&refund.idem)
                .bind(refund.created_at)
                .bind(refund.updated_at)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            if affected == 0 {
                let existing = refund_by_idem(&mut tx, &refund.idem)
                    .await?
                    .ok_or(CommerceRepoError::Conflict("idem race".into()))?;
                tx.commit().await?;
                return Ok((existing, true));
            }
            tx.commit().await?;
            Ok((refund.clone(), false))
        })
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
