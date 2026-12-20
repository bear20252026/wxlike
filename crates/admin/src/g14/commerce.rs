//! G14-04 商务面 handler：商户 / 订单 / CSV 导出、退款申请与双人审批、
//! 对账差异处置、日记账录入。商户视野 scope 由 [`super::helpers::scope_of`] 解析。

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::auth::{self, Action, Resource};
use crate::commerce::{MerchantScope, OrderFilter, RequestRefundInput};
use crate::error::Result;
use crate::offload::offload;
use wxlike_platform::extract::ApiJson;

use super::helpers::{new_trace, qint, qstr, qusize, read_role, scope_of, write_caller};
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

/// 卡券只读列表（G14-04「商户卡券资金对账台」）。
///
/// 卡券发行/核销写路径在 `CommerceService::issue_card/redeem_card`（商户运营动作，
/// 归 G06/商户自助域）；管理台对账面只做**只读查询**，不在这里开放发行/核销写口，
/// 避免后台绕过账本与商户归属直接改卡状态。`?merchant_id=` 仅做过滤，
/// 商户级 scope 绑定（REQ-G0X-merchant-account-scope）落地后再收紧。
pub(super) async fn list_cards(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let cards = offload(move || {
        read_role(&app, &incoming, Resource::Merchant, &t)?;
        let merchant_id = qstr(&q, "merchant_id");
        app.g14().commerce.cards(merchant_id.as_deref())
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "cards": cards,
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
        // #669 HIGH #2：导出含个人信息（ExportPii），必须与其他 g14 写入口走同一
        // 鉴权守卫：静态令牌拒绝、限流、session.mfa、RBAC、以及绑定当前会话的
        // step-up（require_session）。旧实现只用 actor_of 取身份，跳过了这整道闸。
        let caller = write_caller(&app, &incoming, Resource::Order, Action::ExportPii, &t)?;
        let scope = scope_of(&q, caller.session.role)?;
        let filter = OrderFilter {
            merchant_id: qstr(&q, "merchant_id"),
            state: qstr(&q, "state"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().commerce.export_orders(
            &caller.session.actor,
            caller.session.role,
            &t,
            &scope,
            &filter,
        )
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
        app.g14().commerce.request_refund(&RequestRefundInput {
            actor: &caller.session.actor,
            role: caller.session.role,
            trace: &t,
            scope: &MerchantScope::All,
            order_id: &id,
            amount_cents: body.amount_cents,
            reason: &body.reason,
            idem: &body.idem,
        })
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
