//! **handler 层**（`relations`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use wxlike_platform::auth::Authed;
use wxlike_platform::error::ApiError;
use wxlike_platform::extract::ApiJson;

use crate::relations_mount::domain::relations::StrangerState;

pub fn routes() -> Router<crate::relations_mount::RelationsState> {
    Router::new()
        .route("/api/blocks", get(list_blocks))
        .route("/api/blocks/{uid}", put(block))
        .route("/api/blocks/{uid}", delete(unblock))
        .route("/api/stranger/messages", post(send_stranger_message))
        .route("/api/stranger/requests", get(list_stranger_requests))
        .route(
            "/api/stranger/requests/{id}/accept",
            post(accept_stranger_request),
        )
        .route(
            "/api/stranger/requests/{id}/decline",
            post(decline_stranger_request),
        )
        .route(
            "/api/friends/{user_id}",
            axum::routing::patch(patch_friend_meta),
        )
        .route("/api/settings/strangers", get(get_stranger_setting))
        .route("/api/settings/strangers", put(set_stranger_setting))
}

async fn list_blocks(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let blocked = {
        let p = &state.service;
        p.blocked_list(&actor)
    }
    .await?;
    Ok(Json(serde_json::json!({ "blocked": blocked })))
}

async fn block(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(uid): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    {
        let p = &state.service;
        p.block_user(&actor, &uid)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unblock(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(uid): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    {
        let p = &state.service;
        p.unblock_user(&actor, &uid)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct StrangerBody {
    to_uid: String,
    text: String,
}

async fn send_stranger_message(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    ApiJson(body): ApiJson<StrangerBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let to_uid = body.to_uid;
    let text = body.text;
    let state = {
        let p = &state.service;
        p.send_stranger_message(&actor, &to_uid, &text)
    }
    .await?;
    match state {
        StrangerState::Queued => Ok(Json(
            serde_json::json!({"state": "queued", "detail": "delivered to the request inbox"}),
        )),
        StrangerState::AlreadyFriends => Ok(Json(
            serde_json::json!({"state": "already_friends", "detail": "send via the conversation"}),
        )),
    }
}

async fn list_stranger_requests(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Query(dir): Query<std::collections::HashMap<String, String>>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let out = dir.get("dir").map(|d| d == "out").unwrap_or(false);
    let rows = {
        let p = &state.service;
        if out {
            p.stranger_requests_out(&actor).await
        } else {
            p.stranger_requests_in(&actor).await
        }
    }?;
    Ok(Json(serde_json::json!({ "requests": rows })))
}

async fn accept_stranger_request(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    {
        let p = &state.service;
        p.accept_stranger_request(&actor, &id)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn decline_stranger_request(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    {
        let p = &state.service;
        p.decline_stranger_request(&actor, &id)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct FriendPatch {
    starred: Option<bool>,
    tags: Option<Vec<String>>,
    #[serde(rename = "group")]
    group: Option<String>,
}

async fn patch_friend_meta(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(uid): Path<String>,
    ApiJson(body): ApiJson<FriendPatch>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    let starred = body.starred;
    let tags = body.tags;
    let group = body.group;
    {
        let p = &state.service;
        p.patch_friend_meta(&actor, &uid, starred, tags, group)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_stranger_setting(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let allow = {
        let p = &state.service;
        p.allow_strangers(&actor)
    }
    .await?;
    Ok(Json(serde_json::json!({
        "allow_strangers": allow
    })))
}

#[derive(Deserialize)]
struct StrangerSetting {
    allow: bool,
}

async fn set_stranger_setting(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    ApiJson(body): ApiJson<StrangerSetting>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    let allow = body.allow;
    {
        let p = &state.service;
        p.set_allow_strangers(&actor, allow)
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
