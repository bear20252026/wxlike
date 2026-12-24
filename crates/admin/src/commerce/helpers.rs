use crate::error::{AdminError, Result};
use wxlike_commerce::{backoffice as bo, CommerceError};

use super::*;

fn map_err(err: CommerceError) -> AdminError {
    match err {
        CommerceError::NotFound => AdminError::NotFound,
        CommerceError::Forbidden => AdminError::Forbidden("commerce domain denied".into()),
        CommerceError::BadInput(msg) | CommerceError::Conflict(msg) => AdminError::bad_input(msg),
        other => AdminError::upstream(422, other.to_string()),
    }
}

pub(super) fn domain<T>(res: wxlike_commerce::Result<T>) -> Result<T> {
    res.map_err(map_err)
}

pub(super) fn to_order(o: bo::MerchantOrder) -> Order {
    Order {
        id: o.id,
        merchant_id: o.merchant_id,
        internal_no: o.internal_no,
        external_no: o.external_no,
        amount_cents: o.amount_cents,
        currency: o.currency,
        state: o.state,
        created_at: o.created_at,
    }
}
pub(super) fn to_refund(r: bo::RefundRequest) -> Refund {
    Refund {
        id: r.id,
        order_id: r.order_id,
        amount_cents: r.amount_cents,
        state: r.state,
        reason: r.reason,
        requested_by: r.requested_by,
        approved_by: r.approved_by,
        second_approver: r.second_approver,
        idem: r.idem,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}
pub(super) fn to_card(c: bo::MerchantCard) -> Card {
    Card {
        id: c.id,
        merchant_id: c.merchant_id,
        title: c.title,
        face_value_cents: c.face_value_cents,
        state: c.state,
        issued_at: c.issued_at,
    }
}
pub(super) fn to_diff(e: wxlike_commerce::settlement::ReconciliationException) -> ReconDiff {
    // domain 的 approval_ref 记录 admin 决策（admin:<decision>:...），把决策还原给旧 DTO。
    let decision = e
        .approval_ref
        .as_deref()
        .and_then(|raw| raw.strip_prefix("admin:"))
        .and_then(|raw| raw.split(':').next())
        .unwrap_or("adjusted");
    let state = if e.status == "open" {
        "open".to_string()
    } else {
        decision.to_string()
    };
    ReconDiff {
        id: e.id,
        batch: e.run_id,
        external_no: e.provider_ref,
        internal_no: e.local_id,
        kind: e.local_kind,
        amount_delta_cents: e.amount.minor(),
        state,
        note: e.reason,
        resolved_by: e.resolved_by,
        resolved_at: None,
    }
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
