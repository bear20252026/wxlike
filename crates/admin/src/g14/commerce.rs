//! G14-04 商务面 handler：商户 / 订单 / CSV 导出、退款申请与双人审批、
//! 对账差异处置、日记账录入。商户视野 scope 由 [`super::helpers::scope_of`] 解析。

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::auth::{self, Action, Resource};
use crate::commerce::{MerchantScope, OrderFilter};
use crate::error::Result;
use crate::offload::offload;
use wxlike_platform::extract::ApiJson;

use super::helpers::{actor_of, new_trace, qint, qstr, qusize, read_role, scope_of, write_caller};
use super::model::{ApproveBody, JournalBody, RefundBody, ResolveBody};
use super::Shared;

// ---------------------------------------------------------------------------
// 商务
// ---------------------------------------------------------------------------
pub(super) async fn list_merchants(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let merchants = offload(move || {
        read_role(&app, &incoming, Resource::Merchant, &t)?;
        app.g14().commerce.merchants()
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "merchants": merchants,
    })))
}

pub(super) async fn list_orders(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        let role = read_role(&app, &incoming, Resource::Order, &t)?;
        let scope = scope_of(&q, role)?;
        let filter = OrderFilter {
            merchant_id: qstr(&q, "merchant_id"),
            state: qstr(&q, "state"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().commerce.orders(&scope, &filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}

pub(super) async fn export_orders(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Response> {
    let trace = new_trace();
    let t = trace.clone();
    let csv = offload(move || {
        let (actor, role) = actor_of(&incoming);
        let scope = scope_of(&q, role)?;
        let filter = OrderFilter {
            merchant_id: qstr(&q, "merchant_id"),
            state: qstr(&q, "state"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14()
            .commerce
            .export_orders(&actor, role, &t, &scope, &filter)
    })
    .await?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8")],
        csv,
    )
        .into_response())
}
pub(super) async fn request_refund(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<RefundBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let refund = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Order, Action::Write, &t)?;
        app.g14().commerce.request_refund(
            &caller.session.actor,
            caller.session.role,
            &t,
            &MerchantScope::All,
            &id,
            body.amount_cents,
            &body.reason,
            &body.idem,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "refund": refund}),
    ))
}

pub(super) async fn list_refunds(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let refunds = offload(move || {
        read_role(&app, &incoming, Resource::Order, &t)?;
        app.g14().commerce.refunds()
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "refunds": refunds,
    })))
}
pub(super) async fn approve_refund(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ApproveBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let commerce = app.g14().commerce.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Order, Action::ApproveMoney, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let refund = commerce
        .approve_refund(&actor, role, &trace, &id, &body.note)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "refund": refund}),
    ))
}

pub(super) async fn list_recon(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let diffs = offload(move || {
        read_role(&app, &incoming, Resource::Recon, &t)?;
        let batch = qstr(&q, "batch");
        app.g14().commerce.diffs(batch.as_deref())
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "diffs": diffs,
    })))
}
pub(super) async fn resolve_recon(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ResolveBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let diff = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Recon, Action::ApproveMoney, &t)?;
        app.g14().commerce.resolve_diff(
            &caller.session.actor,
            caller.session.role,
            &t,
            &id,
            &body.decision,
            &body.note,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "diff": diff}),
    ))
}

pub(super) async fn list_journal(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let entries = offload(move || {
        read_role(&app, &incoming, Resource::Journal, &t)?;
        app.g14().commerce.journal()
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "entries": entries,
    })))
}
pub(super) async fn post_journal(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<JournalBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let entries = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Journal, Action::ApproveMoney, &t)?;
        app.g14().commerce.post_journal(
            &caller.session.actor,
            caller.session.role,
            &t,
            &body.entry_no,
            &body.memo,
            &body.source,
            &body.lines,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "entries": entries}),
    ))
}
