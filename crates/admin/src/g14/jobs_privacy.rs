//! G14-05 作业与隐私请求 handler：作业列表 / 重试 / 取消，隐私导出删除申请、
//! 终态复读、履约与一次性令牌取件。

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::jobs::{JobFilter, JobState, PrivacyKind};
use crate::offload::offload;
use wxlike_platform::extract::ApiJson;

use super::helpers::{new_trace, qint, qstr, qusize, read_role, write_caller};
use super::model::{PrivacyBody, ReasonBody};
use super::Shared;

// ---------------------------------------------------------------------------
// 作业与隐私
// ---------------------------------------------------------------------------

pub(super) async fn list_jobs(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        read_role(&app, &incoming, Resource::Job, &t)?;
        let filter = JobFilter {
            kind: qstr(&q, "kind"),
            state: qstr(&q, "state").and_then(|v| JobState::parse(&v)),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().jobs.list(&filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}

pub(super) async fn retry_job(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let job = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Job, Action::Write, &t)?;
        app.g14()
            .jobs
            .retry(&caller.session.actor, caller.session.role, &t, &id)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "job": job}),
    ))
}

pub(super) async fn cancel_job(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let job = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Job, Action::Write, &t)?;
        app.g14()
            .jobs
            .cancel(&caller.session.actor, caller.session.role, &t, &id)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "job": job}),
    ))
}

/// 隐私列表默认每页 20 条；硬上限 100，防止一次拉全量。
const PRIVACY_DEFAULT_LIMIT: i64 = 20;
const PRIVACY_MAX_LIMIT: i64 = 100;

/// 隐私列表的严格分页参数。缺省 limit=20；不可解析、为负、为 0 或超过 100 一律
/// 400 `PAGINATION_INVALID`（不静默夹紧——前端不该以为拿到了被截断的全量）。
fn privacy_page_params(
    q: &std::collections::HashMap<String, String>,
) -> Result<(i64, i64)> {
    let limit = match qstr(q, "limit") {
        None => PRIVACY_DEFAULT_LIMIT,
        Some(raw) => {
            let n: i64 = raw.parse().map_err(|_| {
                AdminError::PaginationInvalid(format!("limit 必须是整数，收到 {raw:?}"))
            })?;
            if !(1..=PRIVACY_MAX_LIMIT).contains(&n) {
                return Err(AdminError::PaginationInvalid(format!(
                    "limit 必须在 1..={PRIVACY_MAX_LIMIT} 之间，收到 {n}"
                )));
            }
            n
        }
    };
    let offset = match qstr(q, "offset") {
        None => 0,
        Some(raw) => {
            let n: i64 = raw.parse().map_err(|_| {
                AdminError::PaginationInvalid(format!("offset 必须是非负整数，收到 {raw:?}"))
            })?;
            if n < 0 {
                return Err(AdminError::PaginationInvalid(format!(
                    "offset 不能为负，收到 {n}"
                )));
            }
            n
        }
    };
    Ok((limit, offset))
}

pub(super) async fn list_privacy(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    // 分页参数在进 blocking 池前先校验：非法参数直接 400，不碰库、不写审计。
    let (limit, offset) = privacy_page_params(&q)?;
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        read_role(&app, &incoming, Resource::Privacy, &t)?;
        let user = qstr(&q, "user_id");
        app.g14()
            .privacy
            .list_page(user.as_deref(), limit, offset)
    })
    .await?;
    // 兼容旧前端：旧版只认顶层 `requests`（当前页行）。新前端读 `page.rows/total`。
    // 两个字段同时返回，老调用方不破坏；`requests` 不是全量，只是本页 rows。
    let requests = page.rows.clone();
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "page": page,
        "requests": requests,
    })))
}
pub(super) async fn request_privacy(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<PrivacyBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let caller = write_caller(&app, &incoming, Resource::Privacy, Action::Write, &t)?;
    let kind = PrivacyKind::parse(&body.kind)
        .ok_or_else(|| AdminError::bad_input("kind 只能是 export 或 delete"))?;
    let action = match kind {
        PrivacyKind::Export => Action::ExportPii,
        PrivacyKind::Delete => Action::Destructive,
    };
    auth::require(caller.session.role, Resource::Privacy, action)?;
    let actor = caller.session.actor.clone();
    let role = caller.session.role;
    // M-07：这一步会把作业真发起给域侧；域侧不可达时票据会被回滚，绝不留下
    // "排队中"却永远不动的请求。
    let (request, token) = app
        .g14()
        .privacy
        .request(&actor, role, &t, &body.user_id, kind, &body.reason)
        .await?;
    // 令牌只在这一条响应里出现一次
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "request": request,
        "download_token": token,
        "next": "域侧作业 done 且 fulfill 之后，用 download_token 取件；GET /api/g14/privacy/requests/{id}/download?token=…",
    })))
}

/// 复读域侧终态（作业 `done` 时顺手取回产物并落证据）。
pub(super) async fn refresh_privacy(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    read_role(&app, &incoming, Resource::Privacy, &t)?;
    let request = app.g14().privacy.refresh(&id).await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "request": request,
    })))
}

pub(super) async fn fulfill_privacy(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ReasonBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let caller = write_caller(&app, &incoming, Resource::Privacy, Action::Write, &t)?;
    let actor = caller.session.actor.clone();
    let role = caller.session.role;
    let request = app
        .g14()
        .privacy
        .fulfill(&actor, role, &t, &id, &body.reason)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "request": request}),
    ))
}

/// 取件：**响应体就是产物原文**，不再是"请求元数据 + 一句 note"。
///
/// 令牌单次：第二次来这里会拿到 403（见 `PrivacyService::claim`）；未交付时
/// 是 422，不会有人先把空壳当导出交出去。
pub(super) async fn download_privacy(
    State(app): State<Shared>,
    Path(id): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Response> {
    // 这条路由**不要**会话令牌：申请者手里只有 download_token。
    let token = qstr(&q, "token")
        .ok_or_else(|| AdminError::bad_input("缺少 token：用申请时返回的 download_token"))?;
    let id_for_name = id.clone();
    let (request, bytes) = offload(move || app.g14().privacy.claim(&id, &token)).await?;
    let filename = format!("wxlike-privacy-{}-{id_for_name}.json", request.kind);
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        bytes,
    )
        .into_response())
}
