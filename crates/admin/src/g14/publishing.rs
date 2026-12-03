//! G14-03 内容、小程序与服务发布审核 handler：规则 / 队列 / 提交 / 审核决定、
//! 小程序版本发布与签名 / 下架 / 对账、服务配置 upsert。

use axum::extract::{Path, Query, State};
use axum::Json;

use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::publishing::{Decision, ItemState, QueueFilter};
use wxlike_platform::extract::ApiJson;

use super::helpers::{new_trace, qint, qstr, qusize, read_role, write_caller};
use super::model::{DecideBody, ReasonBody, ReleaseBody, SubmissionBody};
use super::Shared;

// ---------------------------------------------------------------------------
// 发布
// ---------------------------------------------------------------------------

pub(super) async fn publish_rules(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    offload(move || read_role(&app, &incoming, Resource::Content, &t).map(|_| ())).await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "rules": crate::publishing::rules(),
    })))
}

pub(super) async fn publish_queue(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        read_role(&app, &incoming, Resource::Content, &t)?;
        let filter = QueueFilter {
            kind: qstr(&q, "kind"),
            state: qstr(&q, "state").and_then(|v| ItemState::parse(&v)),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().publishing.queue(&filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}
pub(super) async fn submit_review(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<SubmissionBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let item = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Content, Action::Write, &t)?;
        app.g14().publishing.submit(
            &caller.session.actor,
            caller.session.role,
            &t,
            crate::publishing::Submission {
                kind: body.kind,
                subject_id: body.subject_id,
                version: body.version,
                idem: body.idem,
            },
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "item": item}),
    ))
}
pub(super) async fn decide_item(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DecideBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let publishing = app.g14().publishing.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Content, Action::Write, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let decision = Decision::parse(&body.decision)
        .ok_or_else(|| AdminError::bad_input("decision 只能是 approve/reject/take_down/restore"))?;
    let item = publishing
        .decide(&actor, role, &trace, &id, decision, &body.reason)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "item": item}),
    ))
}

pub(super) async fn list_releases(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(app_id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let releases = offload(move || {
        read_role(&app, &incoming, Resource::MiniApp, &t)?;
        app.g14().publishing.releases(Some(&app_id))
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "releases": releases}),
    ))
}
pub(super) async fn create_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(app_id): Path<String>,
    ApiJson(body): ApiJson<ReleaseBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let release = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t)?;
        app.g14().publishing.create_release(
            &caller.session.actor,
            caller.session.role,
            &t,
            &app_id,
            &body.version,
            &body.idem,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

pub(super) async fn sign_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let publishing = app.g14().publishing.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::SignPackage, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let release = publishing.sign(&actor, role, &trace, &id).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

pub(super) async fn publish_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let publishing = app.g14().publishing.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let release = publishing.publish(&actor, role, &trace, &id).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}
pub(super) async fn revoke_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ReasonBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let publishing = app.g14().publishing.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Destructive, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let release = publishing
        .revoke(&actor, role, &trace, &id, &body.reason)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

pub(super) async fn reconcile_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let release = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t)?;
        app.g14()
            .publishing
            .reconcile_release(&caller.session.actor, caller.session.role, &t, &id)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

pub(super) async fn list_services(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let services = offload(move || {
        read_role(&app, &incoming, Resource::Service, &t)?;
        app.g14().publishing.services()
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "services": services,
    })))
}

pub(super) async fn upsert_service(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<crate::publishing::ServicePatch>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let cfg = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Service, Action::Write, &t)?;
        app.g14().publishing.upsert_service(
            &caller.session.actor,
            caller.session.role,
            &t,
            &id,
            body,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "service": cfg}),
    ))
}
