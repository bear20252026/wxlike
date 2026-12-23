use wxlike_sqlstore::{params, Row};

use crate::error::{AdminError, Result};

use super::*;

pub(super) fn redeem_value(
    conn: &wxlike_sqlstore::Connection,
    card_id: &str,
    order_id: &str,
) -> Result<i64> {
    let (face, state, merchant_id) = conn
        .query_row(
            "SELECT face_value_cents, state, merchant_id FROM g14_card WHERE id = ?1",
            [&card_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .map_err(|_| AdminError::NotFound)?;
    if state != "active" {
        return Err(AdminError::bad_input(format!(
            "卡券状态是 {state}，不能核销"
        )));
    }
    let order_merchant: String = conn
        .query_row(
            "SELECT merchant_id FROM g14_order WHERE id = ?1",
            [&order_id],
            |r| r.get(0),
        )
        .map_err(|_| AdminError::NotFound)?;
    if order_merchant != merchant_id {
        return Err(AdminError::bad_input(
            "卡券与订单不属于同一个商户：跨商户核销是资金事故，直接拒",
        ));
    }
    Ok(face)
}

/// 同一 idem 重放返回原单；只有“确实没有”才返回 None，
/// 数据库损坏/锁失败必须冒泡，不能静默当成新申请。
pub(super) fn refund_by_idem(
    conn: &wxlike_sqlstore::Connection,
    idem: &str,
) -> Result<Option<Refund>> {
    match conn.query_row(
        "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by, \
         second_approver, created_at, updated_at FROM g14_refund WHERE idem = ?1",
        [idem],
        row_to_refund,
    ) {
        Ok(refund) => Ok(Some(refund)),
        Err(wxlike_sqlstore::Error::QueryReturnedNoRows) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// H-11：同一订单的未结/已结退款总额不能超过订单金额。
/// 查询与插入在同一把 SQLite 锁里，避免两个不同 idem 的申请并发穿透单笔校验。
pub(super) fn ensure_refund_capacity(
    conn: &wxlike_sqlstore::Connection,
    order: &Order,
    amount_cents: i64,
) -> Result<()> {
    let already_refunded: i64 = conn.query_row(
        "SELECT COALESCE(SUM(amount_cents), 0) FROM g14_refund \
         WHERE order_id = ?1 AND state IN ('pending','partially_approved','processing','approved')",
        [order.id.as_str()],
        |row| row.get(0),
    )?;
    if already_refunded.saturating_add(amount_cents) > order.amount_cents {
        return Err(AdminError::bad_input(format!(
            "累计退款 {} + 本笔 {} 超过订单金额 {} 分",
            already_refunded, amount_cents, order.amount_cents
        )));
    }
    Ok(())
}

pub(super) fn validate_refund_request(
    order_amount: i64,
    amount_cents: i64,
    reason: &str,
    idem: &str,
) -> Result<()> {
    if amount_cents <= 0 || amount_cents > order_amount {
        return Err(AdminError::bad_input(format!(
            "退款金额必须在 1..={} 分之间",
            order_amount
        )));
    }
    if reason.trim().is_empty() {
        return Err(AdminError::bad_input("退款申请必须写理由"));
    }
    if idem.trim().is_empty() {
        return Err(AdminError::bad_input("退款申请必须有幂等键 idem"));
    }
    Ok(())
}

pub(super) fn insert_refund(
    conn: &wxlike_sqlstore::Connection,
    refund: &Refund,
    idem: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO g14_refund (id, order_id, amount_cents, state, reason, requested_by, \
             approved_by, second_approver, idem, created_at, updated_at) \
             VALUES (?1,?2,?3,?4,?5,?6,NULL,NULL,?7,?8,?8)",
        params![
            refund.id,
            refund.order_id,
            refund.amount_cents,
            refund.state,
            refund.reason,
            refund.requested_by,
            idem,
            now
        ],
    )?;
    Ok(())
}

pub(super) fn refund_approvers(
    refund: &Refund,
    actor: &str,
) -> Result<(Option<String>, Option<String>)> {
    if refund.state != "pending" && refund.state != "partially_approved" {
        return Err(AdminError::bad_input(format!(
            "退款状态是 {}，不能再审批",
            refund.state
        )));
    }
    let mut first = refund.approved_by.clone();
    let mut second = refund.second_approver.clone();
    if first.as_deref() == Some(actor) || second.as_deref() == Some(actor) {
        return Err(AdminError::bad_input(
            "同一审批人不能重复计数：超过阈值的退款需要两个不同的人批准",
        ));
    }
    if first.is_none() {
        first = Some(actor.to_string());
    } else {
        second = Some(actor.to_string());
    }
    Ok((first, second))
}

/// CSV 单元格转义。`= + - @` 开头会被 Excel 当公式执行（CSV 注入），
/// 统一加 `'` 前缀；引号/逗号/换行按 RFC4180 包引号。
pub(super) fn csv_cell(raw: &str) -> String {
    let mut value = raw.to_string();
    if value.starts_with(['=', '+', '-', '@']) {
        value.insert(0, '\'');
    }
    if value.contains(['"', ',', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

pub(super) fn row_to_order(row: &Row) -> std::result::Result<Order, wxlike_sqlstore::Error> {
    Ok(Order {
        id: row.get(0)?,
        merchant_id: row.get(1)?,
        internal_no: row.get(2)?,
        external_no: row.get(3)?,
        amount_cents: row.get(4)?,
        currency: row.get(5)?,
        state: row.get(6)?,
        created_at: row.get(7)?,
    })
}

pub(super) fn row_to_refund(row: &Row) -> std::result::Result<Refund, wxlike_sqlstore::Error> {
    Ok(Refund {
        id: row.get(0)?,
        order_id: row.get(1)?,
        amount_cents: row.get(2)?,
        state: row.get(3)?,
        reason: row.get(4)?,
        requested_by: row.get(5)?,
        approved_by: row.get(6)?,
        second_approver: row.get(7)?,
        idem: String::new(),
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

pub(super) fn map_recon(
    r: &wxlike_sqlstore::Row,
) -> std::result::Result<ReconDiff, wxlike_sqlstore::Error> {
    Ok(ReconDiff {
        id: r.get(0)?,
        batch: r.get(1)?,
        external_no: r.get(2)?,
        internal_no: r.get(3)?,
        kind: r.get(4)?,
        amount_delta_cents: r.get(5)?,
        state: r.get(6)?,
        note: r.get(7)?,
        resolved_by: r.get(8)?,
        resolved_at: r.get(9)?,
    })
}
