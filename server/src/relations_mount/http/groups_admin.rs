//! **handler 层**（`groups_admin`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use crate::relations_mount::offload;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use wxlike_platform::auth::Authed;
use wxlike_platform::error::ApiError;
use wxlike_platform::extract::ApiJson;

use crate::relations_mount::domain::groups_admin::{GroupAnnouncement, GroupInvite};

pub fn routes() -> Router<crate::relations_mount::RelationsState> {
    Router::new()
        .route("/api/groups/{group_id}/announcement", put(set_announcement))
        .route("/api/groups/{group_id}/announcement", get(get_announcement))
        .route("/api/groups/{group_id}/mute/{uid}", put(set_mute))
        .route("/api/groups/{group_id}/mute/{uid}", delete(clear_mute))
        .route("/api/groups/{group_id}/mute-all", put(set_all_mute))
        .route("/api/groups/{group_id}/mute-all", get(get_all_mute))
        .route("/api/groups/{group_id}/approval", put(set_approval))
        // 入群审批开关读接口：此前只有 PUT，桌面设置页无法回显当前状态。
        .route(
            "/api/groups/{group_id}/join-approval",
            get(get_join_approval),
        )
        .route("/api/groups/{group_id}/invites", post(create_invite))
        .route("/api/groups/join/{token}", post(join_by_token))
        .route(
            "/api/groups/{group_id}/join-requests",
            get(list_join_requests),
        )
        .route(
            "/api/groups/{group_id}/join-requests/{uid}/approve",
            post(approve_join),
        )
        .route(
            "/api/groups/{group_id}/join-requests/{uid}/reject",
            post(reject_join),
        )
        // 管理员任免：仅 owner（域层强校验）。
        .route("/api/groups/{group_id}/admins/{uid}", put(set_admin))
        // @提及落库与增量拉取（服务端台账，非前端本地高亮）。
        .route("/api/groups/{group_id}/mentions", post(record_mentions))
        .route("/api/groups/{group_id}/mentions", get(list_mentions))
        .route("/api/groups/{group_id}/mention-all", post(mention_all))
}

#[derive(Deserialize)]
struct AnnouncementBody {
    text: String,
    #[serde(default)]
    media_id: String,
}

async fn set_announcement(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
    ApiJson(body): ApiJson<AnnouncementBody>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」（groups_admin）：鉴权读 + 公告 upsert。
    let actor = authed.user_id.clone();
    let (text, media_id) = (body.text.clone(), body.media_id.clone());
    offload(&state, move |p| {
        p.set_announcement(&group, &actor, &text, &media_id)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_announcement(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
) -> std::result::Result<Json<GroupAnnouncement>, ApiError> {
    // ADR-28「群管理读」：成员校验 + 公告读取同一次阻塞执行，不在 await
    // 上下文里直接调同步查库函数。
    let actor = authed.user_id.clone();
    let (is_member, announcement) = offload(&state, move |p| {
        if !p.is_member(&group, &actor)? {
            return Ok((false, None));
        }
        Ok((true, p.announcement(&group)?))
    })
    .await?;
    if !is_member {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "members only"));
    }
    announcement
        .map(Json)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no announcement"))
}

#[derive(Deserialize)]
struct MuteBody {
    /// 绝对时间戳（ms）；已过期即视为未禁言（定时解除免 sweeper）。
    until_ms: u64,
}

async fn set_mute(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path((group, uid)): Path<(String, String)>,
    ApiJson(body): ApiJson<MuteBody>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：单人禁言写（鉴权读 + UPDATE 同一次阻塞）。
    let actor = authed.user_id.clone();
    let until_ms = body.until_ms;
    offload(&state, move |p| {
        p.set_member_mute(&group, &actor, &uid, until_ms)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn clear_mute(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path((group, uid)): Path<(String, String)>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：解除禁言写。
    let actor = authed.user_id.clone();
    offload(&state, move |p| p.clear_member_mute(&group, &actor, &uid)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct AllMuteBody {
    on: bool,
}

async fn set_all_mute(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
    ApiJson(body): ApiJson<AllMuteBody>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：全员禁言开关写。
    let actor = authed.user_id.clone();
    let on = body.on;
    offload(&state, move |p| p.set_all_mute(&group, &actor, on)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_all_mute(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    // 与公告读取同一道门：只给成员（非成员 403），不给"群不存在"
    // 与"不是成员"留可区分的信号差异之外的信息。
    // ADR-28 样板「群管理读」：成员校验 + 状态读取同一次阻塞执行，
    // 不在 await 上下文里直接调同步查库函数（区别于公告读取的历史
    // TODO 豁免点位，新点位直接 offload）。非成员以 None 带出，仍由
    // handler 回原来的 403 文案，响应与豁免写法逐字一致。
    let actor = authed.user_id.clone();
    let muted = offload(&state, move |p| {
        if !p.is_member(&group, &actor)? {
            return Ok(None);
        }
        p.all_muted(&group).map(Some)
    })
    .await?;
    match muted {
        Some(all_muted) => Ok(Json(serde_json::json!({ "all_muted": all_muted }))),
        None => Err(ApiError::new(StatusCode::FORBIDDEN, "members only")),
    }
}

#[derive(Deserialize)]
struct InviteBody {
    ttl_ms: u64,
}

#[derive(Deserialize)]
struct ApprovalBody {
    on: bool,
}

async fn set_approval(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
    ApiJson(body): ApiJson<ApprovalBody>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：入群审批开关写。
    let actor = authed.user_id.clone();
    let on = body.on;
    offload(&state, move |p| p.set_join_approval(&group, &actor, on)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn create_invite(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
    ApiJson(body): ApiJson<InviteBody>,
) -> std::result::Result<Json<GroupInvite>, ApiError> {
    // ADR-28 样板 ③「群管理写」：邀请 token 写（先鉴权读，再插带过期的行）。
    let actor = authed.user_id.clone();
    let ttl_ms = body.ttl_ms;
    let invite = offload(&state, move |p| p.create_invite(&group, &actor, ttl_ms)).await?;
    Ok(Json(invite))
}

async fn join_by_token(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(token): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    // ADR-28 样板 ③「群管理写」：token 查群 → 免审批直接入群 / 否则排申请，
    // 两条分支的读写都收进同一次阻塞（原来的两次上锁顺序不变）。
    let actor = authed.user_id.clone();
    let (state, snapshot) = offload(&state, move |p| {
        p.join_by_token_without_snapshot(&token, &actor)
    })
    .await?;
    super::groups::apply_mailbox_snapshot(snapshot).await;
    Ok(Json(serde_json::json!({ "state": state })))
}

async fn list_join_requests(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    // ADR-28「群管理读」：鉴权 + 查行同一次阻塞执行。
    let actor = authed.user_id.clone();
    let rows = offload(&state, move |p| p.join_requests(&group, &actor)).await?;
    Ok(Json(serde_json::json!({
        "requests": rows.into_iter().map(|(user, at)| serde_json::json!({
            "user_id": user, "requested_at": at
        })).collect::<Vec<_>>()
    })))
}

async fn approve_join(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path((group, uid)): Path<(String, String)>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：审批通过 = 更新申请行 + 插入成员行 + 缓存失效。
    let actor = authed.user_id.clone();
    let snapshot = offload(&state, move |p| {
        p.decide_join_request_without_snapshot(&group, &actor, &uid, true)
    })
    .await?;
    super::groups::apply_mailbox_snapshot(snapshot).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn reject_join(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path((group, uid)): Path<(String, String)>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：驳回只动申请行，同样是整段阻塞执行。
    let actor = authed.user_id.clone();
    let snapshot = offload(&state, move |p| {
        p.decide_join_request_without_snapshot(&group, &actor, &uid, false)
    })
    .await?;
    super::groups::apply_mailbox_snapshot(snapshot).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MentionAllBody {
    text: String,
}

async fn mention_all(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
    ApiJson(body): ApiJson<MentionAllBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let text = state
        .service
        .mention_all(&group, &authed.user_id, &body.text)
        .await?;
    Ok(Json(serde_json::json!({ "text": text, "all": true })))
}

/// `GET /api/groups/{group_id}/join-approval`：审批开关当前状态（成员可读）。
async fn get_join_approval(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let approval = offload(&state, move |p| {
        if !p.is_member(&group, &actor)? {
            return Ok(None);
        }
        Ok(Some(p.join_approval_enabled(&group)?))
    })
    .await?;
    match approval {
        Some(on) => Ok(Json(serde_json::json!({ "approval": on, "required": on }))),
        None => Err(ApiError::new(StatusCode::FORBIDDEN, "members only")),
    }
}

#[derive(Deserialize)]
struct AdminRoleBody {
    /// `admin` 设为管理员；`member` 撤销管理员。
    role: String,
}

/// `PUT /api/groups/{group_id}/admins/{uid}`：仅 owner 可设/撤管理员。
async fn set_admin(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path((group, uid)): Path<(String, String)>,
    ApiJson(body): ApiJson<AdminRoleBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let grant = match body.role.as_str() {
        "admin" => true,
        "member" => false,
        _ => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "role must be admin or member",
            ))
        }
    };
    let actor = authed.user_id.clone();
    let uid_for_task = uid.clone();
    let role = offload(&state, move |p| {
        p.set_group_admin(&actor, &group, &uid_for_task, grant)
    })
    .await?;
    Ok(Json(serde_json::json!({ "user_id": uid, "role": role })))
}

#[derive(Deserialize)]
struct MentionRecordBody {
    /// 被提及消息的 id（发送成功后由发送侧回填）。
    message_id: String,
    #[serde(default)]
    user_ids: Vec<String>,
}

/// `POST /api/groups/{group_id}/mentions`：@提及落库（发送侧在消息提交成功后调用）。
async fn record_mentions(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
    ApiJson(body): ApiJson<MentionRecordBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let message_id = body.message_id.clone();
    let user_ids = body.user_ids.clone();
    let inserted = offload(&state, move |p| {
        p.record_group_mentions(&group, &actor, &message_id, &user_ids)
    })
    .await?;
    Ok(Json(serde_json::json!({ "inserted": inserted })))
}

#[derive(Deserialize)]
struct MentionQuery {
    /// 增量游标：只返回 created_at > since_ms 的记录；缺省 0 = 全量。
    #[serde(default)]
    since_ms: Option<i64>,
    #[serde(default)]
    limit: Option<i64>,
}

/// `GET /api/groups/{group_id}/mentions`：拉取发给当前调用者的 @提及（增量）。
async fn list_mentions(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group): Path<String>,
    Query(q): Query<MentionQuery>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let since_ms = q.since_ms.unwrap_or(0);
    let limit = q.limit.unwrap_or(50);
    let items = offload(&state, move |p| {
        p.group_mentions_pull(&group, &actor, since_ms, limit)
    })
    .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}
