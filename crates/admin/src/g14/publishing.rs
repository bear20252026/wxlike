//! G14-03 内容、小程序与服务发布审核 handler：规则 / 队列 / 提交 / 审核决定、
//! 小程序版本发布与签名 / 下架 / 对账、服务配置 upsert。

use axum::extract::{Path, Query, State};
use axum::Json;

use crate::auth::{self, Action, Resource};
use crate::error::Result;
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
    read_role(&app, &incoming, Resource::Content, &t).await?;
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
    let svc = app.g14().publishing.clone();
    let filter = QueueFilter {
        kind: qstr(&q, "kind"),
        state: qstr(&q, "state").and_then(|v| ItemState::parse(&v)),
        limit: qusize(&q, "limit"),
        offset: qint(&q, "offset"),
    };
    read_role(&app, &incoming, Resource::Content, &t).await?;
    let page = svc.queue(&filter).await?;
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
    let svc = app.g14().publishing.clone();
    let caller = write_caller(&app, &incoming, Resource::Content, Action::Write, &t).await?;
    let actor = caller.session.actor;
    let role = caller.session.role;
    let item = svc
        .submit(
            &actor,
            role,
            &trace,
            crate::publishing::Submission {
                kind: body.kind,
                subject_id: body.subject_id,
                version: body.version,
                idem: body.idem,
            },
        )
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
    let caller = write_caller(&app, &incoming, Resource::Content, Action::Write, &t).await?;
    let actor = caller.session.actor;
    let role = caller.session.role;
    let decision = Decision::parse(&body.decision).ok_or_else(|| {
        crate::error::AdminError::bad_input("decision 只能是 approve/reject/take_down/restore")
    })?;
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
    let svc = app.g14().publishing.clone();
    read_role(&app, &incoming, Resource::MiniApp, &t).await?;
    let releases = svc.releases(Some(&app_id)).await?;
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
    let svc = app.g14().publishing.clone();
    let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t).await?;
    let actor = caller.session.actor;
    let role = caller.session.role;
    let manifest = crate::publishing::ReleaseManifest {
        name: body.name,
        icon: body.icon,
        description: body.description,
        origins: body.origins,
        manifest_digest: body.manifest_digest,
        package_url: body.package_url,
    };
    let release = svc
        .create_release_with_manifest(
            &actor,
            role,
            &trace,
            &app_id,
            &body.version,
            &body.idem,
            manifest,
        )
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
    let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::SignPackage, &t).await?;
    let actor = caller.session.actor;
    let role = caller.session.role;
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
    let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t).await?;
    let actor = caller.session.actor;
    let role = caller.session.role;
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
    let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Destructive, &t).await?;
    let actor = caller.session.actor;
    let role = caller.session.role;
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
    let svc = app.g14().publishing.clone();
    let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t).await?;
    let actor = caller.session.actor;
    let role = caller.session.role;
    let release = svc.reconcile_release(&actor, role, &trace, &id).await?;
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
    let svc = app.g14().publishing.clone();
    read_role(&app, &incoming, Resource::Service, &t).await?;
    let services = svc.services().await?;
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
    let svc = app.g14().publishing.clone();
    let caller = write_caller(&app, &incoming, Resource::Service, Action::Write, &t).await?;
    let actor = caller.session.actor;
    let role = caller.session.role;
    let cfg = svc.upsert_service(&actor, role, &trace, &id, body).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "service": cfg}),
    ))
}
