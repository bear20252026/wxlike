//! 退款申请的 PG 事务编排。
//!
//! 先查幂等、锁订单行、复查幂等、校验容量，再以 `ON CONFLICT (idem)` 兜底
//! 并发同键；[`super::PgCommerceRepo::request_refund`] 只负责驱动 future。

use sqlx::postgres::{PgConnection, PgPool};
use wxlike_persistence::CommerceRefundRow;

use super::super::repo_error::CommerceRepoError;
use super::helpers::{capacity_used, refund_by_idem};

const INSERT_REFUND_SQL: &str = "INSERT INTO g14_refund (id, order_id, amount_cents, state, reason, requested_by, approved_by, second_approver, idem, created_at, updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)";
const INSERT_REFUND_ON_CONFLICT_SQL: &str = "INSERT INTO g14_refund (id, order_id, amount_cents, state, reason, requested_by, approved_by, second_approver, idem, created_at, updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT (idem) DO NOTHING";

pub(super) async fn insert_refund_plain(
    pool: &PgPool,
    refund: &CommerceRefundRow,
) -> Result<(), CommerceRepoError> {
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
        .execute(pool)
        .await?;
    Ok(())
}

pub(super) async fn request_refund_async(
    pool: &PgPool,
    refund: &CommerceRefundRow,
) -> Result<(CommerceRefundRow, bool), CommerceRepoError> {
    let mut tx = pool.begin().await?;
    if let Some(existing) = refund_by_idem(&mut tx, &refund.idem).await? {
        tx.commit().await?;
        return Ok((existing, true));
    }
    let order_amount = lock_order_amount(&mut tx, &refund.order_id).await?;
    // 锁订单行后复查：并发同键赢家可能已提交，不能在容量已满时误判。
    if let Some(existing) = refund_by_idem(&mut tx, &refund.idem).await? {
        tx.commit().await?;
        return Ok((existing, true));
    }
    ensure_refund_capacity(&mut tx, refund, order_amount).await?;
    if let Some(existing) = insert_refund(&mut tx, refund).await? {
        tx.commit().await?;
        return Ok((existing, true));
    }
    tx.commit().await?;
    Ok((refund.clone(), false))
}

async fn lock_order_amount(
    conn: &mut PgConnection,
    order_id: &str,
) -> Result<i64, CommerceRepoError> {
    sqlx::query_scalar("SELECT amount_cents FROM g14_order WHERE id = $1 FOR UPDATE")
        .bind(order_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(CommerceRepoError::NotFound)
}

async fn ensure_refund_capacity(
    conn: &mut PgConnection,
    refund: &CommerceRefundRow,
    order_amount: i64,
) -> Result<(), CommerceRepoError> {
    if refund.amount_cents <= 0 {
        return Err(CommerceRepoError::business(
            "refund amount must be positive",
        ));
    }
    let used = capacity_used(conn, &refund.order_id).await?;
    if used
        .checked_add(refund.amount_cents)
        .is_none_or(|total| total > order_amount)
    {
        return Err(CommerceRepoError::business("refund capacity exceeded"));
    }
    Ok(())
}

async fn insert_refund(
    conn: &mut PgConnection,
    refund: &CommerceRefundRow,
) -> Result<Option<CommerceRefundRow>, CommerceRepoError> {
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
        .execute(&mut *conn)
        .await?
        .rows_affected();
    if affected > 0 {
        return Ok(None);
    }
    refund_by_idem(conn, &refund.idem)
        .await?
        .map(Some)
        .ok_or_else(|| CommerceRepoError::Conflict("idem race".into()))
}
