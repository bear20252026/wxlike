//! 卡券核销的 PG 事务编排。
//!
//! 锁卡行、校验卡/订单同商户、幂等检查、写核销记录、状态 CAS 都放在同一个
//! 事务里；[`super::PgCommerceRepo::redeem_card`] 只负责驱动 future。

use sqlx::postgres::{PgConnection, PgPool};
use sqlx::Row;

use super::super::repo_error::CommerceRepoError;
use super::super::rules::{card_already_redeemed, card_order_mismatch};

/// 核销一张卡，返回面值（分）。
pub(super) async fn redeem_card_async(
    pool: &PgPool,
    card_id: &str,
    order_id: &str,
    redeem_id: &str,
    at_ms: i64,
) -> Result<i64, CommerceRepoError> {
    let mut tx = pool.begin().await?;
    let (merchant_id, face_cents) = lock_active_card(&mut tx, card_id).await?;
    ensure_order_merchant(&mut tx, order_id, &merchant_id).await?;
    ensure_not_redeemed(&mut tx, card_id, order_id).await?;
    insert_redeem(&mut tx, redeem_id, card_id, order_id, face_cents, at_ms).await?;
    mark_redeemed(&mut tx, card_id).await?;
    tx.commit().await?;
    Ok(face_cents)
}

async fn lock_active_card(
    conn: &mut PgConnection,
    card_id: &str,
) -> Result<(String, i64), CommerceRepoError> {
    let card = sqlx::query(
        "SELECT merchant_id, face_value_cents, state FROM g14_card WHERE id = $1 FOR UPDATE",
    )
    .bind(card_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(CommerceRepoError::NotFound)?;
    let state: String = card.get(2);
    if state != "active" {
        return Err(CommerceRepoError::business("card is not active"));
    }
    Ok((card.get(0), card.get(1)))
}

async fn ensure_order_merchant(
    conn: &mut PgConnection,
    order_id: &str,
    card_merchant: &str,
) -> Result<(), CommerceRepoError> {
    let order_merchant: Option<String> =
        sqlx::query_scalar("SELECT merchant_id FROM g14_order WHERE id = $1")
            .bind(order_id)
            .fetch_optional(&mut *conn)
            .await?;
    let order_merchant = order_merchant.ok_or(CommerceRepoError::NotFound)?;
    if order_merchant != card_merchant {
        return Err(card_order_mismatch());
    }
    Ok(())
}

async fn ensure_not_redeemed(
    conn: &mut PgConnection,
    card_id: &str,
    order_id: &str,
) -> Result<(), CommerceRepoError> {
    let already: Option<String> =
        sqlx::query_scalar("SELECT 1 FROM g14_card_redeem WHERE card_id = $1 AND order_id = $2")
            .bind(card_id)
            .bind(order_id)
            .fetch_optional(&mut *conn)
            .await?;
    if already.is_some() {
        return Err(card_already_redeemed());
    }
    Ok(())
}

async fn insert_redeem(
    conn: &mut PgConnection,
    redeem_id: &str,
    card_id: &str,
    order_id: &str,
    face_cents: i64,
    at_ms: i64,
) -> Result<(), CommerceRepoError> {
    sqlx::query(
        "INSERT INTO g14_card_redeem(id, card_id, order_id, amount_cents, at_ms)
         VALUES ($1,$2,$3,$4,$5)",
    )
    .bind(redeem_id)
    .bind(card_id)
    .bind(order_id)
    .bind(face_cents)
    .bind(at_ms)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn mark_redeemed(conn: &mut PgConnection, card_id: &str) -> Result<(), CommerceRepoError> {
    let affected =
        sqlx::query("UPDATE g14_card SET state = 'redeemed' WHERE id = $1 AND state = 'active'")
            .bind(card_id)
            .execute(&mut *conn)
            .await?
            .rows_affected();
    if affected != 1 {
        return Err(CommerceRepoError::conflict(
            "card state changed concurrently",
        ));
    }
    Ok(())
}
