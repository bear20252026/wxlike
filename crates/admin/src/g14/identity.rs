//! G14-02 身份治理面 handler：案件工单、用户封禁 / 解封、设备撤销、群治理、
//! 批量封禁（预览 + 执行，执行复用 jobs 域批量作业）。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::Json;

use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::identity::{CaseFilter, CaseState, DangerRequest, NewCase};
use crate::offload::offload;
use crate::rbac::Role;
use wxlike_platform::extract::ApiJson;

use super::helpers::{new_trace, qint, qstr, qusize, read_role, record_denial, write_caller};
use super::model::{BatchBody, DangerBody, NewCaseBody, TransitionBody};
use super::Shared;

// ---------------------------------------------------------------------------
// 身份
// ---------------------------------------------------------------------------

pub(super) async fn list_cases(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        read_role(&app, &incoming, Resource::Case, &t)?;
        let filter = CaseFilter {
            state: qstr(&q, "state").and_then(|v| CaseState::parse(&v)),
            kind: qstr(&q, "kind"),
            subject_id: qstr(&q, "subject_id"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().identity.cases(&filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}
pub(super) async fn create_case(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<NewCaseBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let case = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Case, Action::Write, &t)?;
        app.g14().identity.create_case(
            &caller.session.actor,
            caller.session.role,
            &t,
            NewCase {
                kind: body.kind,
                subject_kind: body.subject_kind,
                subject_id: body.subject_id,
                reporter: body.reporter,
                reason: body.reason,
                appeal_of: body.appeal_of,
            },
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "case": case}),
    ))
}

pub(super) async fn get_case(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let case = offload(move || {
        read_role(&app, &incoming, Resource::Case, &t)?;
        app.g14().identity.case(&id)?.ok_or(AdminError::NotFound)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "case": case}),
    ))
}
pub(super) async fn transition_case(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<TransitionBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let case = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Case, Action::Write, &t)?;
        let next = CaseState::parse(&body.state).ok_or_else(|| {
            AdminError::bad_input("state 只能是 open/triaged/actioned/rejected/closed")
        })?;
        app.g14().identity.transition(
            &caller.session.actor,
            caller.session.role,
            &t,
            &id,
            next,
            &body.reason,
            body.assignee.as_deref(),
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "case": case}),
    ))
}
fn danger_request(
    app: &Shared,
    incoming: &auth::AdminAuth,
    id: &str,
    body: DangerBody,
    trace: &str,
) -> Result<DangerRequest> {
    let caller = write_caller(
        app,
        incoming,
        Resource::Identity,
        Action::Destructive,
        trace,
    )?;
    Ok(DangerRequest {
        actor: caller.session.actor,
        role: caller.session.role,
        trace: trace.to_string(),
        target: id.to_string(),
        reason: body.reason,
        until_ms: body.until_ms,
        confirm: body.confirm,
    })
}

pub(super) async fn suspend_user(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DangerBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let svc = app.g14().identity.clone();
    let t = trace.clone();
    let req = offload(move || danger_request(&app, &incoming, &id, body, &t)).await?;
    let out = svc.suspend(req).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "result": out}),
    ))
}

pub(super) async fn unsuspend_user(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DangerBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let svc = app.g14().identity.clone();
    let t = trace.clone();
    let req = offload(move || danger_request(&app, &incoming, &id, body, &t)).await?;
    let out = svc.unsuspend(req).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "result": out}),
    ))
}

pub(super) async fn revoke_device(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DangerBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let svc = app.g14().identity.clone();
    let t = trace.clone();
    let req = offload(move || danger_request(&app, &incoming, &id, body, &t)).await?;
    let out = svc.revoke_device(req).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "result": out}),
    ))
}

pub(super) async fn govern_group(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DangerBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let verb = body.action.clone().unwrap_or_default();
    if !["freeze", "unfreeze", "transfer", "dissolve"].contains(&verb.as_str()) {
        return Err(AdminError::bad_input(
            "action 只能是 freeze/unfreeze/transfer/dissolve",
        ));
    }
    let svc = app.g14().identity.clone();
    let t = trace.clone();
    let req = offload(move || danger_request(&app, &incoming, &id, body, &t)).await?;
    let out = svc.govern_group(req, &verb).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "result": out}),
    ))
}
pub(super) async fn batch_suspend(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<BatchBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let (actor, role, prep) = prepare_batch(
        app.clone(),
        incoming,
        body.reason.clone(),
        body.targets,
        body.confirm,
        trace.clone(),
    )
    .await?;
    let (targets, _target_hash) = match prep {
        crate::identity::BatchPrep::Preview(preview) => {
            return Ok(Json(
                serde_json::json!({"trace": trace.as_ref(), "result": preview}),
            ));
        }
        crate::identity::BatchPrep::Execute {
            targets,
            target_hash,
        } => (targets, target_hash),
    };
    let job = app
        .g14()
        .jobs
        .run_batch(&actor, role, &trace, &body.reason, &targets)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "job": job}),
    ))
}

pub(super) async fn prepare_batch(
    app: Shared,
    incoming: auth::AdminAuth,
    reason: String,
    targets: Vec<String>,
    confirm: Option<String>,
    trace: Arc<str>,
) -> Result<(String, Role, crate::identity::BatchPrep)> {
    let gate_app = app.clone();
    let gate_trace = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(
            &gate_app,
            &incoming,
            Resource::Identity,
            Action::Destructive,
            &gate_trace,
        )?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;

    let svc = app.g14().identity.clone();
    let actor_for_prep = actor.clone();
    match offload(move || {
        svc.batch_prepare(&actor_for_prep, role, &reason, &targets, confirm.as_deref())
    })
    .await
    {
        Ok(prep) => Ok((actor, role, prep)),
        Err(err) => {
            record_denial(
                &app,
                &actor,
                role.as_str(),
                Resource::Identity,
                Action::Destructive,
                &trace,
                &err,
            );
            Err(err)
        }
    }
}
