//! **handler 层**（`trust`）：用户内容检查路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。
//!
//! 管理端审核队列/放行/拒绝/模式已收口到嵌入式 admin 直调面（`ModerationDesk`
//! / `AdminOpsDesk`）；公网只保留 `/api/moderation/check`，不再挂载
//! `/api/admin/moderation*`。

use crate::auth::Authed;
use crate::db::offload;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::PlatformState;
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use wxlike_moderation::Decision;

pub fn routes() -> Router<PlatformState> {
    Router::new().route("/api/moderation/check", post(check))
}

#[derive(serde::Deserialize)]
struct CheckBody {
    text: String,
}

async fn check(
    State(platform): State<PlatformState>,
    _authed: Authed,
    ApiJson(body): ApiJson<CheckBody>,
) -> std::result::Result<Json<Decision>, ApiError> {
    let text = body.text;
    let decision = offload(&platform, move |p| Ok(p.moderate(&text))).await?;
    Ok(Json(decision))
}
