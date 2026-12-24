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
    let svc = app.g14().publishing.clone();
    let auth_app = app.clone();
    let filter = QueueFilter {
        kind: qstr(&q, "kind"),
        state: qstr(&q, "state").and_then(|v| ItemState::parse(&v)),
        limit: qusize(&q, "limit"),
        offset: qint(&q, "offset"),
    };
    offload(move || read_role(&auth_app, &incoming, Resource::Content, &t).map(|_| ())).await?;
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
    let auth_app = app.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&auth_app, &incoming, Resource::Content, Action::Write, &t)?;
        Ok::<_, AdminError>((caller.session.actor, caller.session.role))
    })
    .await?;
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
    let svc = app.g14().publishing.clone();
    let auth_app = app.clone();
    offload(move || read_role(&auth_app, &incoming, Resource::MiniApp, &t).map(|_| ())).await?;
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
    let auth_app = app.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&auth_app, &incoming, Resource::MiniApp, Action::Write, &t)?;
        Ok::<_, AdminError>((caller.session.actor, caller.session.role))
    })
    .await?;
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
    let svc = app.g14().publishing.clone();
    let auth_app = app.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&auth_app, &incoming, Resource::MiniApp, Action::Write, &t)?;
        Ok::<_, AdminError>((caller.session.actor, caller.session.role))
    })
    .await?;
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
    let auth_app = app.clone();
    offload(move || read_role(&auth_app, &incoming, Resource::Service, &t).map(|_| ())).await?;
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
    let auth_app = app.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&auth_app, &incoming, Resource::Service, Action::Write, &t)?;
        Ok::<_, AdminError>((caller.session.actor, caller.session.role))
    })
    .await?;
    let cfg = svc.upsert_service(&actor, role, &trace, &id, body).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "service": cfg}),
    ))
}
