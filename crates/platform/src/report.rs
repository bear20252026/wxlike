//! **handler 层**（`report`）：用户举报路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。
//!
//! 管理端举报处置已收口到嵌入式 admin 直调面（`ReportDesk`）；公网只保留
//! 用户提交/自查举报的 `/api/reports`，不再挂载 `/api/admin/reports*`。

use crate::auth::Authed;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::validate;
use crate::PlatformState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use wxlike_report::Reason;

pub fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/reports", post(create))
        .route("/api/reports", get(mine))
}

#[derive(serde::Deserialize)]
pub struct ReportBody {
    pub target_kind: String,
    pub target_id: String,
    pub reason: String,
    #[serde(default)]
    pub detail: String,
}

async fn create(
    State(platform): State<PlatformState>,
    authed: Authed,
    ApiJson(body): ApiJson<ReportBody>,
) -> std::result::Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    // 举报轰炸过风控闸（Throttle/Deny 都落到 429）
    let actor = authed.user_id.clone();
    let reason = Reason::parse(&body.reason)
        .ok_or_else(|| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "unknown reason"))?;
    let target_kind = body.target_kind;
    let target_id = validate::id(&body.target_id)?.to_string();
    let detail = body.detail;
    let ticket = async {
        let p = &platform;
        p.risk_gate(wxlike_risk::Action::Report, &actor, None)
            .await?;
        let ticket = p
            .create_report(&actor, &target_kind, &target_id, reason, &detail)
            .await?;
        p.risk_record(wxlike_risk::Action::Report, &actor)?;
        Ok::<_, crate::PlatformError>(ticket)
    }
    .await?;
    Ok((
        StatusCode::OK,
        Json(serde_json::json!({ "ticket_id": ticket.id, "state": ticket.state })),
    ))
}

async fn mine(
    State(platform): State<PlatformState>,
    authed: Authed,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let rows = async {
        let p = &platform;
        p.reports_by(&actor, 50).await
    }
    .await?;
    Ok(Json(serde_json::json!({ "tickets": rows })))
}
