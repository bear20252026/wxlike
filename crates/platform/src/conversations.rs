//! **handler 层**（`conversations`）：会话个人偏好路由（P0 会话归档）。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见，业务规则走 `Platform` 方法。

use axum::extract::{Path, State};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;

use crate::auth::Authed;
use crate::db::offload;
use crate::domain::conversations::ArchiveReply;
use crate::error::ApiError;
use crate::PlatformState;

pub fn routes() -> Router<PlatformState> {
    Router::new().route("/api/conv/{conv}/archive", post(set_archive))
}

#[derive(Debug, Deserialize)]
pub struct ArchiveBody {
    /// `true`=归档；`false`=取消归档。必填：空 body 不应被静默解释成取消。
    pub archived: bool,
}

async fn set_archive(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(conv): Path<String>,
    Json(body): Json<ArchiveBody>,
) -> std::result::Result<Json<ArchiveReply>, ApiError> {
    let actor = authed.user_id.clone();
    let archived = body.archived;
    let reply = offload(&platform, move |p| {
        p.set_conv_archived(&actor, &conv, archived)
    })
    .await?;
    Ok(Json(reply))
}
