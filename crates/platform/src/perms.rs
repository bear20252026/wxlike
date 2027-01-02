//! **handler 层**（`perms`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use crate::auth::Authed;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::PlatformState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};

use crate::domain::perms::PermsReply;

pub use crate::domain::perms::{parse_perm, Perm};

pub fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/communities/{id}/permissions", get(my_perms))
        .route("/api/communities/{id}/members/{user}/role", post(set_role))
        .route("/api/communities/{id}/members/{user}", delete(kick))
        .route("/api/channels/{id}", patch(update_channel))
        .route("/api/channels/{id}", delete(delete_channel))
}

async fn my_perms(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> std::result::Result<Json<PermsReply>, ApiError> {
    let actor = authed.user_id.clone();
    let id_for_task = id.clone();
    let perms = async {
        let p = &platform;
        p.effective_perms(&id_for_task, &actor).await
    }
    .await?;
    Ok(Json(PermsReply {
        community_id: id,
        perms,
    }))
}

#[derive(serde::Deserialize)]
struct RoleBody {
    role: String,
}

async fn set_role(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path((id, user)): Path<(String, String)>,
    ApiJson(body): ApiJson<RoleBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    let role = body.role;
    async {
        let p = &platform;
        p.set_member_role(&id, &actor, &user, &role).await
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn kick(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path((id, user)): Path<(String, String)>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    // 写事务在阻塞池完成；频道成员快照回到 async 上下文直接 await 信箱端口，
    // 随后再写审计（保持原顺序：快照失败时请求失败且不落审计）。
    let (target, snapshots) = async {
        let p = &platform;
        let (community, target) = p.kick_member_without_snapshot(&id, &actor, &user).await?;
        let snapshots = p.community_snapshot_jobs(&community).await?;
        Ok::<_, crate::PlatformError>((target, snapshots))
    }
    .await?;
    for snapshot in snapshots {
        snapshot.apply().await?;
    }
    let audit_actor = authed.user_id.clone();
    async {
        let p = &platform;
        p.audit(&audit_actor, "community.kick", &target, "").await;
        Ok::<(), crate::PlatformError>(())
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize, Default)]
struct ChannelPatch {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

async fn update_channel(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ChannelPatch>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    let name = body.name;
    let kind = body.kind;
    async {
        let p = &platform;
        p.update_channel(&id, &actor, name.as_deref(), kind.as_deref())
            .await
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_channel(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    let snapshot = async {
        let p = &platform;
        p.delete_channel_without_snapshot(&id, &actor).await
    }
    .await?;
    if let Some(snapshot) = snapshot {
        if let Err(err) = snapshot.apply().await {
            tracing::error!(error = %err, "channel deletion: mailbox snapshot refresh failed");
        }
    }
    Ok(StatusCode::NO_CONTENT)
}
