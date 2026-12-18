//! PG 仓储自由异步 helper：连接上的退款容量汇总与按幂等键查退款。

use wxlike_persistence::CommerceRefundRow;

use super::mapping::refund_from_row;

pub(super) const REFUND_CAPACITY_STATES: &str =
    "('pending','partially_approved','processing','approved')";

pub(super) async fn capacity_used(
    conn: &mut sqlx::PgConnection,
    order_id: &str,
) -> Result<i64, sqlx::Error> {
    let v: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COALESCE(SUM(amount_cents),0)::bigint FROM g14_refund
         WHERE order_id = $1 AND state IN {REFUND_CAPACITY_STATES}"
    )))
    .bind(order_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(v)
}

pub(super) async fn refund_by_idem(
    conn: &mut sqlx::PgConnection,
    idem: &str,
) -> Result<Option<CommerceRefundRow>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by,
                second_approver, idem, created_at, updated_at
         FROM g14_refund WHERE idem = $1",
    )
    .bind(idem)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.as_ref().map(refund_from_row))
}
