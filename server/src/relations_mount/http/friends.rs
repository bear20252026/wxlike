//! **handler 层**（`friends`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use wxlike_platform::auth::Authed;
use wxlike_platform::error::{ApiError, PlatformError};
use wxlike_platform::extract::ApiJson;
use wxlike_platform::validate;
use wxlike_platform::{direct_conv_id, system_envelope};

use crate::relations_mount::domain::friends::{
    display_name, FriendRow, FriendTargetError, RequestRow,
};

pub fn routes() -> Router<crate::relations_mount::RelationsState> {
    Router::new()
        .route("/api/friends/requests", post(create_request))
        .route("/api/friends/requests/{req_id}/accept", post(accept))
        .route("/api/friends/requests/{req_id}/decline", post(decline))
        .route("/api/friends/requests/incoming", get(incoming))
        .route("/api/friends/requests/outgoing", get(outgoing))
        .route("/api/friends", get(list_friends))
        .route("/api/friends/changes", get(changes))
        .route("/api/friends/{user_id}/remark", put(set_remark))
        .route("/api/friends/{user_id}", delete(remove_friend))
}

/// 加好友请求体。三种目标互斥（服务端在领域层校验恰好一个）：
/// * `to_user_id`：旧客户端字段，16 位十六进制 user_id；
/// * `to_handle`：WxLike 号（登录名），服务端解析为 user_id；
/// * `to_phone`：手机号（归一化后查找），鉴权 + per-user 限流防枚举。
///
/// 向后兼容：旧客户端只发 `to_user_id`，三个字段全部 `Option` + `#[serde(default)]`，
/// 缺省不报错；新客户端可发 handle/phone。
#[derive(serde::Deserialize)]
pub struct RequestBody {
    #[serde(default)]
    pub to_user_id: Option<String>,
    #[serde(default)]
    pub to_handle: Option<String>,
    #[serde(default)]
    pub to_phone: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

/// 把目标解析失败映射成稳定的 HTTP 状态码 + 机器可读 `code`。
/// 失败路径必须是明确错误码，而不是 200 空对象。
fn map_target_error(err: FriendTargetError) -> ApiError {
    match err {
        FriendTargetError::Required => ApiError::with_code(
            StatusCode::BAD_REQUEST,
            "必须提供 to_user_id / to_handle / to_phone 之一",
            "FRIEND_TARGET_REQUIRED",
        ),
        FriendTargetError::BadFormat(field) => ApiError::with_code(
            StatusCode::BAD_REQUEST,
            format!("{field} 格式不合法"),
            "FRIEND_TARGET_INVALID",
        ),
        // handle 与 phone 的未命中统一码，不区分"号不存在/未注册"，防枚举。
        FriendTargetError::NotFound => ApiError::with_code(
            StatusCode::NOT_FOUND,
            "目标用户不存在",
            "FRIEND_TARGET_NOT_FOUND",
        ),
        FriendTargetError::RateLimited { retry_after_ms } => ApiError::with_code(
            StatusCode::TOO_MANY_REQUESTS,
            format!("手机号查找过于频繁，请 {retry_after_ms}ms 后再试"),
            "FRIEND_LOOKUP_RATE_LIMITED",
        ),
        FriendTargetError::Internal => {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "好友目标解析失败")
        }
    }
}

#[derive(serde::Deserialize)]
pub struct RemarkBody {
    pub remark: String,
}

#[derive(serde::Deserialize)]
pub struct ChangesQuery {
    #[serde(default)]
    since: Option<i64>,
}

async fn create_request(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    ApiJson(body): ApiJson<RequestBody>,
) -> std::result::Result<(StatusCode, Json<RequestRow>), ApiError> {
    // ADR-28 样板 ②「关系写」：已改造。
    //
    // 改之前：`platform.send_friend_request(..)?` 直接在 handler 的 await 上下文里
    // 拿 `db().lock()` 跑完整事务，占住一个 tokio worker 直到 SQL 结束。
    // 现在：整段（拉黑闸门 → 目标存在 → 复用/插入 → 双向 contact_log）作为一个
    // 整体进 `spawn_blocking`——事务边界一点没动，动的只是它跑在哪根线程上。
    let message = body.message.clone().unwrap_or_default();
    let me = authed.user_id.clone();
    let note_text = message.clone();
    let to_user_id = body.to_user_id.clone();
    let to_handle = body.to_handle.clone();
    let to_phone = body.to_phone.clone();
    // 目标解析（user_id/handle/phone → user_id）与申请落库在同一个阻塞闭包里，
    // 解析失败经 map_target_error 变成带稳定 code 的 ApiError（400/404/429）。
    let (req_id, to_uid, from_name) = {
        let p = &state.service;
        let target = p
            .resolve_friend_target(
                &me,
                to_user_id.as_deref(),
                to_handle.as_deref(),
                to_phone.as_deref(),
            )
            .await
            .map_err(map_target_error)?;
        let (req_id, to_uid) = p.send_friend_request(&me, &target, &note_text).await?;
        Ok::<_, PlatformError>((req_id, to_uid, display_name(p, &me).await))
    }?;
    let note = if message.is_empty() {
        format!("{from_name} 请求添加你为好友")
    } else {
        format!("{from_name} 请求添加你为好友：{message}")
    };
    let env = system_envelope(
        &direct_conv_id(&authed.user_id, &to_uid),
        &authed.user_id,
        vec![to_uid.clone()],
        &note,
    );
    state.platform.emit(env).await;
    let row = {
        let p = &state.service;
        p.load_request(&req_id)
    }
    .await?;
    Ok((StatusCode::CREATED, Json(row)))
}

async fn accept(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(req_id): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    // ADR-28 样板 ②「关系写」：读请求 → 鉴权 → 好友双向行 + 两条 contact_log
    // 在同一个事务里提交，整段搬到阻塞线程池；handler 只 `await`。
    let me = authed.user_id.clone();
    let (req, my_name) = {
        let p = &state.service;
        let req = p.accept_request(&me, &req_id).await?;
        Ok::<_, PlatformError>((req, display_name(p, &me).await))
    }?;
    let env = system_envelope(
        &direct_conv_id(&req.from_uid, &req.to_uid),
        &authed.user_id,
        vec![req.from_uid.clone()],
        &format!("{my_name} 已同意你的好友请求"),
    );
    state.platform.emit(env).await;
    Ok(Json(serde_json::json!({
        "friend_id": req.from_uid,
        "status": "accepted",
    })))
}

async fn decline(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(req_id): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    // ADR-28 样板 ②「关系写」：同 `accept`，decline 也是双向日志 + 状态位一个事务。
    let me = authed.user_id.clone();
    let (req, my_name) = {
        let p = &state.service;
        let req = p.decline_request(&me, &req_id).await?;
        Ok::<_, PlatformError>((req, display_name(p, &me).await))
    }?;
    let env = system_envelope(
        &direct_conv_id(&req.from_uid, &req.to_uid),
        &authed.user_id,
        vec![req.from_uid.clone()],
        &format!("{my_name} 拒绝了你的好友请求"),
    );
    state.platform.emit(env).await;
    Ok(Json(serde_json::json!({ "status": "declined" })))
}

async fn incoming(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
) -> std::result::Result<Json<Vec<RequestRow>>, ApiError> {
    let me = authed.user_id.clone();
    let rows = {
        let p = &state.service;
        p.incoming_requests(&me)
    }
    .await?;
    Ok(Json(rows))
}

async fn outgoing(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
) -> std::result::Result<Json<Vec<RequestRow>>, ApiError> {
    let me = authed.user_id.clone();
    let rows = {
        let p = &state.service;
        p.outgoing_requests(&me)
    }
    .await?;
    Ok(Json(rows))
}

async fn list_friends(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
) -> std::result::Result<Json<Vec<FriendRow>>, ApiError> {
    let me = authed.user_id.clone();
    let rows = {
        let p = &state.service;
        p.friends(&me)
    }
    .await?;
    Ok(Json(rows))
}

async fn set_remark(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(user_id): Path<String>,
    ApiJson(body): ApiJson<RemarkBody>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ②「关系写」：单条 UPDATE 也照样走阻塞池——热点判断不看语句多少，
    // 看它是不是在 await 上下文里占线程。
    let me = authed.user_id.clone();
    let remark = body.remark.clone();
    {
        let p = &state.service;
        p.set_remark(&me, &user_id, &remark)
    }
    .await?;
    Ok(StatusCode::OK)
}

async fn remove_friend(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(user_id): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ②「关系写」：`are_friends` → 双行删除 + 两条日志（一个事务）→
    // 取显示名，三段同步 SQL 合成一次阻塞执行，中间不插 `await`。
    let other = validate::id(&user_id).map_err(ApiError::from)?.to_string();
    let me = authed.user_id.clone();
    let target = other.clone();
    let (was_friend, my_name) = {
        let p = &state.service;
        let was_friend = p.are_friends(&me, &target).await?;
        p.remove_friend(&me, &target).await?;
        Ok::<_, PlatformError>((was_friend, display_name(p, &me).await))
    }?;
    if was_friend {
        let env = system_envelope(
            &direct_conv_id(&authed.user_id, &other),
            &authed.user_id,
            vec![other.clone()],
            &format!("{my_name} 已将你从通讯录移除"),
        );
        state.platform.emit(env).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn changes(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Query(q): Query<ChangesQuery>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let since = q.since.unwrap_or(0).max(0);
    let me = authed.user_id.clone();
    let (rows, head) = {
        let p = &state.service;
        Ok::<_, PlatformError>((
            p.changes(&me, since, 200).await?,
            p.changes_head(&me).await?,
        ))
    }?;
    Ok(Json(serde_json::json!({
        "changes": rows,
        "cursor": head,
        "has_more": head > rows.last().map(|r| r.seq).unwrap_or(since),
    })))
}
