//! **handler 层**（`groups`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use wxlike_platform::auth::Authed;
use wxlike_platform::error::{ApiError, PlatformError};
use wxlike_platform::extract::ApiJson;
use wxlike_platform::validate;
use wxlike_platform::AuditTrail;

use crate::relations_mount::domain::groups::{
    group_notice, idempotency_key, GroupCreateOutcome, GroupInfo, GroupSummary, MemberRow,
};

pub fn routes() -> Router<crate::relations_mount::RelationsState> {
    Router::new()
        .route("/api/groups", post(create_group))
        .route("/api/groups/mine", get(my_groups))
        .route("/api/groups/{group_id}", get(group_info))
        // 群改名：仅 owner/admin（域层强校验）；同名幂等。
        .route("/api/groups/{group_id}", put(rename_group))
        .route("/api/groups/{group_id}/members", post(add_members))
        // 读成员列表：P3 命令面（`group.members`）与客户端成员页都要它
        .route("/api/groups/{group_id}/members", get(list_members))
        .route("/api/groups/{group_id}/leave", post(leave))
        .route(
            "/api/groups/{group_id}/members/{user_id}",
            delete(remove_member),
        )
        .route("/api/groups/{group_id}/remark-mine", put(remark_mine))
        .route("/api/groups/{group_id}/visibility", put(set_visibility))
        .route("/api/groups/{group_id}/dissolve", post(dissolve))
}

#[derive(serde::Deserialize)]
pub struct CreateGroup {
    pub name: String,
    #[serde(default)]
    pub member_ids: Vec<String>,
}

#[derive(serde::Deserialize)]
pub struct MemberIds {
    pub user_ids: Vec<String>,
}

/// `GET /api/groups/{id}/members` 的翻页参数（#331 第 3 条，游标下推）。
/// 两个都不给 = 老行为：整份名单。
#[derive(serde::Deserialize)]
pub struct ListMembersQuery {
    pub after_user: Option<String>,
    pub limit: Option<i64>,
}

#[derive(serde::Deserialize)]
pub struct RemarkMine {
    pub remark: String,
}

/// 群成员快照写入是 best-effort（失败不阻断建群/拉人/退群，下次成员变更再全量重置）；
/// 这里直接 await 信箱端口，不在阻塞池里走 `block_on_message_port` 同步桥。
pub(crate) async fn apply_mailbox_snapshot(job: Option<wxlike_platform::PendingMemberSnapshot>) {
    if let Some(job) = job {
        if let Err(err) = job.apply().await {
            eprintln!("[platform] 信箱成员快照同步失败: {err}");
        }
    }
}

async fn create_group(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    headers: axum::http::HeaderMap,
    ApiJson(body): ApiJson<CreateGroup>,
) -> std::result::Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let actor = authed.user_id.clone();
    // agent 会重试：带同一个 Idempotency-Key 时返回第一次的结果，不新建群。
    // S-04：存储键加 actor 前缀，裸键不再跨用户/跨操作碰撞；user_id 另存列。
    let raw_key = idempotency_key(&headers);
    let idem_key = raw_key.map(|k| format!("group.create:{actor}:{k}"));
    // 参数指纹：群名 + 排序后的成员集合（成员顺序不影响建群结果）。
    let mut members_for_hash = body.member_ids.clone();
    members_for_hash.sort();
    let hash = wxlike_platform::domain::idem::request_hash(&[
        &actor,
        &body.name,
        &members_for_hash.join(","),
    ]);
    let name = body.name.clone();
    let member_ids = body.member_ids.clone();
    // 幂等占位 → 建群+成员 → 回执在域层同一事务内完成（S-04）；
    // handler 只负责把同步调用扇出到阻塞池，以及提交后的系统通知。
    let idem_owned = idem_key.zip(Some(hash));
    let name_for_task = name.clone();
    let members_for_task = member_ids.clone();
    let (outcome, snapshot) = {
        let p = &state.service;
        let ctx =
            idem_owned.as_ref().map(
                |(key, request_hash)| wxlike_platform::domain::idem::IdemCtx { key, request_hash },
            );
        p.create_group_with_idem_without_snapshot(&actor, &name_for_task, &members_for_task, ctx)
    }
    .await?;
    apply_mailbox_snapshot(snapshot).await;
    let (id, creator_name, reply) = match outcome {
        GroupCreateOutcome::Replay(value) => return Ok((StatusCode::OK, Json(value))),
        GroupCreateOutcome::Done {
            group_id,
            creator_name,
            reply,
        } => (group_id, creator_name, reply),
    };
    if !member_ids.is_empty() {
        let env = group_notice(
            &id,
            &authed.user_id,
            &member_ids,
            &format!("{creator_name} 创建了群聊「{}」", name),
        );
        state.platform.emit(env).await;
    }
    Ok((StatusCode::OK, Json(reply)))
}

async fn add_members(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    headers: axum::http::HeaderMap,
    Path(group_id): Path<String>,
    ApiJson(body): ApiJson<MemberIds>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    // #331 第 2 条：读 `Idempotency-Key` 做重放。加人本身靠主键 +
    // ON CONFLICT 天然幂等，但裸重试第二次拿到的是 `added=0`，调用方
    // 分不清「我上次加过了」和「这人本来就在」——同键重试返回**第一次**
    // 的结果。存储键带操作/群/操作者前缀：`idempotency` 是全域一张表，
    // 裸键会和建群、转账的键撞车。重放在权限校验之前（与建群同形状），
    // 只是把当时的回执再给一遍，不再发通知。
    let actor = authed.user_id.clone();
    // 存储键带操作/群/操作者前缀（S-04/S-17）：`idempotency` 是 (user_id,key)
    // 复合主键，前缀继续保证跨群/跨操作不串话；user_id 列另存鉴权身份。
    let idem =
        idempotency_key(&headers).map(|k| format!("group.add_members:{group_id}:{actor}:{k}"));
    // 参数指纹：群 id + 排序后的被加成员集合。
    let mut users_for_hash = body.user_ids.clone();
    users_for_hash.sort();
    let hash = wxlike_platform::domain::idem::request_hash(&[
        &actor,
        &group_id,
        &users_for_hash.join(","),
    ]);
    let replay_key = idem.clone();
    let replay_actor = actor.clone();
    let replay_hash = hash.clone();
    if let Some(prev) = {
        let p = &state.service;
        match &replay_key {
            Some(key) => p.replay_idempotent(&replay_actor, key, &replay_hash).await,
            None => Ok(None),
        }
    }? {
        return Ok(Json(prev));
    }

    // ADR-28 样板 ③「群管理写」：权限 → 人数上限 → 逐行 INSERT → 缓存失效 +
    // 信箱成员快照，全链在一个阻塞任务里跑完（顺序与改前一致）。
    let user_ids = body.user_ids.clone();
    let conv = group_id.clone();
    let (added, members, name, snapshot) = {
        let p = &state.service;
        let (added, validated_group) = p
            .add_members_without_snapshot(&conv, &actor, &user_ids)
            .await?;
        let members = p.group_members(&conv).await?;
        let name = p
            .profile_of(&actor)
            .await
            .map(|m| m.name)
            .unwrap_or_default();
        let snapshot = if added > 0 {
            p.mailbox_snapshot_job(&validated_group).await
        } else {
            None
        };
        Ok::<_, PlatformError>((added, members, name, snapshot))
    }?;
    apply_mailbox_snapshot(snapshot).await;
    if added > 0 {
        let recipients: Vec<String> = members
            .iter()
            .map(|m| m.user_id.clone())
            .filter(|u| *u != authed.user_id)
            .collect();
        if !recipients.is_empty() {
            let env = group_notice(
                &group_id,
                &authed.user_id,
                &recipients,
                &format!("{name} 加入了群聊"),
            );
            state.platform.emit(env).await;
        }
    }
    let reply = serde_json::json!({ "added": added });
    if let Some(key) = idem {
        let stored = reply.clone();
        let remember_actor = authed.user_id.clone();
        let remember_hash = hash.clone();
        {
            let p = &state.service;
            p.remember_idempotent(&remember_actor, &key, &remember_hash, &stored)
        }
        .await?;
    }
    Ok(Json(reply))
}

async fn remove_member(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path((group_id, user_id)): Path<(String, String)>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：删成员行 + 名单读取 + 显示名一次阻塞完成。
    let actor = authed.user_id.clone();
    let conv = group_id.clone();
    let target = user_id.clone();
    // 移除自己在域层复用退群语义；通知文案也按退群发，避免"把自己移出群聊"。
    let self_leave = target == actor;
    let (members, name, snapshot) = {
        let p = &state.service;
        let validated_group = p
            .remove_member_without_snapshot(&conv, &actor, &target)
            .await?;
        let members = p.group_members(&conv).await?;
        Ok::<_, PlatformError>((
            members,
            p.profile_of(&actor)
                .await
                .map(|x| x.name)
                .unwrap_or_default(),
            p.mailbox_snapshot_job(&validated_group).await,
        ))
    }?;
    apply_mailbox_snapshot(snapshot).await;
    let recipients: Vec<String> = members.iter().map(|m| m.user_id.clone()).collect();
    if !recipients.is_empty() {
        let text = if self_leave {
            format!("{name} 退出了群聊")
        } else {
            format!("{name} 将用户移出群聊")
        };
        let env = group_notice(&group_id, &authed.user_id, &recipients, &text);
        state.platform.emit(env).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn leave(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group_id): Path<String>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：退群 = 校验角色 + 删行 + 缓存失效 + 快照同步。
    let actor = authed.user_id.clone();
    let conv = group_id.clone();
    let (members, name, snapshot) = {
        let p = &state.service;
        let validated_group = p.leave_group_without_snapshot(&conv, &actor).await?;
        let members = p.group_members(&conv).await?;
        Ok::<_, PlatformError>((
            members,
            p.profile_of(&actor)
                .await
                .map(|x| x.name)
                .unwrap_or_default(),
            p.mailbox_snapshot_job(&validated_group).await,
        ))
    }?;
    apply_mailbox_snapshot(snapshot).await;
    let recipients: Vec<String> = members.iter().map(|m| m.user_id.clone()).collect();
    if !recipients.is_empty() {
        let env = group_notice(
            &group_id,
            &authed.user_id,
            &recipients,
            &format!("{name} 退出了群聊"),
        );
        state.platform.emit(env).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn remark_mine(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group_id): Path<String>,
    ApiJson(body): ApiJson<RemarkMine>,
) -> std::result::Result<StatusCode, ApiError> {
    // ADR-28 样板 ③「群管理写」：改自己在那一行的备注（单条 UPDATE）。
    let actor = authed.user_id.clone();
    let remark = body.remark.clone();
    {
        let p = &state.service;
        p.set_my_remark(&group_id, &actor, &remark)
    }
    .await?;
    Ok(StatusCode::OK)
}

#[derive(serde::Deserialize)]
pub struct VisibilityBody {
    pub visibility: String,
}

async fn set_visibility(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group_id): Path<String>,
    ApiJson(body): ApiJson<VisibilityBody>,
) -> std::result::Result<StatusCode, ApiError> {
    let group_id = validate::id(&group_id).map_err(ApiError::from)?.to_string();
    // ADR-28 样板 ③「群管理写」：归属校验 + 元数据 upsert + 审计写，一次阻塞。
    let actor = authed.user_id.clone();
    let visibility = body.visibility.clone();
    let target = group_id.clone();
    {
        let p = &state.service;
        p.set_group_visibility(&actor, &target, &visibility).await?;
        p.audit(&actor, "group.visibility", &target, &visibility)
            .await;
        Ok::<_, PlatformError>(())
    }?;
    Ok(StatusCode::NO_CONTENT)
}

/// 解散群：群主专属。给每个成员发一条 `group.dissolved` 通知帧。
async fn dissolve(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group_id): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let group_id = validate::id(&group_id).map_err(ApiError::from)?.to_string();
    // ADR-28 样板 ③「群管理写」：解散写 + 审计写在同一段阻塞里；逐成员扇出仍
    // 留在 await 侧（那是网络投递，不是 SQL）。
    let actor = authed.user_id.clone();
    let target = group_id.clone();
    let members = {
        let p = &state.service;
        let members = p.dissolve_group(&actor, &target).await?;
        p.audit(&actor, "group.dissolve", &target, "").await;
        Ok::<_, PlatformError>(members)
    }?;
    for member in &members {
        let mut env = wxlike_platform::system_envelope(
            &format!("sys-{member}"),
            "system",
            vec![member.clone()],
            "",
        );
        env.body = wxlike_core::MsgBody::Custom {
            kind: "group.dissolved".into(),
            payload: serde_json::json!({
                "group_id": group_id,
                "by": authed.user_id,
                "at_ms": wxlike_core::types::now_ms(),
            }),
        };
        state.platform.emit(env).await;
    }
    Ok(Json(
        serde_json::json!({ "dissolved": true, "notified": members.len() }),
    ))
}

#[derive(serde::Deserialize)]
pub struct RenameGroup {
    pub name: String,
}

/// `PUT /api/groups/{id}`：群改名。仅 owner/admin（域层强校验）。
///
/// 非成员与群不存在统一 404（不向陌生人确认群存在）；普通成员 403。
/// 空/纯空白名是请求体级错误 → 400；超长/非法字符由 `validate::name` 按
/// 全局约定回 422。与现名相同幂等成功，不写库。
async fn rename_group(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group_id): Path<String>,
    ApiJson(body): ApiJson<RenameGroup>,
) -> std::result::Result<Json<GroupInfo>, ApiError> {
    let group_id = validate::id(&group_id).map_err(ApiError::from)?.to_string();
    if body.name.trim().is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "name must not be empty",
        ));
    }
    let actor = authed.user_id.clone();
    let info = {
        let p = &state.service;
        p.rename_group(&actor, &group_id, &body.name)
            .await
            .map_err(ApiError::from)
    }?;
    Ok(Json(info))
}

// 群管理的三个读接口（group_info / list_members / my_groups）统一走
// `offload` / `offload_api`：同步查库不再落在 await 上下文里。
async fn group_info(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group_id): Path<String>,
) -> std::result::Result<Json<GroupInfo>, ApiError> {
    let group_id = validate::id(&group_id).map_err(ApiError::from)?.to_string();
    let actor = authed.user_id.clone();
    let info = {
        let p = &state.service;
        // existence first: "no such group" is a 404, "not yours to read" is a 403
        let (id, name, owner_uid, created_at) = p
            .group_header(&group_id)
            .await?
            .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such group"))?;
        let my_role = p
            .role_of(&group_id, &actor)
            .await
            .map_err(|_| ApiError::new(StatusCode::FORBIDDEN, "not a member of this group"))?;
        let (visibility, dissolved) = p.group_meta_of(&group_id).await?;
        Ok::<_, PlatformError>(GroupInfo {
            id,
            name,
            owner_uid,
            created_at,
            my_role,
            visibility,
            dissolved,
            members: p.group_members(&group_id).await?,
        })
    }?;
    Ok(Json(info))
}

/// 群成员列表。只对群成员开放——非成员拿到 403 而不是空列表，
/// 否则"这个群有多少人"就成了公开信息。
///
/// 带 `after_user` / `limit` 时走 `group_members_page` 的 SQL 下推
/// （#331 第 3 条）；两个参数都不给时与旧行为逐字一致：整份名单。
async fn list_members(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
    Path(group_id): Path<String>,
    Query(q): Query<ListMembersQuery>,
) -> std::result::Result<Json<Vec<MemberRow>>, ApiError> {
    let actor = authed.user_id.clone();
    let after_user = q.after_user;
    let limit = q.limit;
    let rows = {
        let p = &state.service;
        if !p.is_member(&group_id, &actor).await? {
            return Err(PlatformError::Forbidden.into());
        }
        if after_user.is_none() && limit.is_none() {
            p.group_members(&group_id).await?
        } else {
            p.group_members_page(&group_id, after_user.as_deref(), limit)
                .await?
        }
    };
    Ok(Json(rows))
}

async fn my_groups(
    State(state): State<crate::relations_mount::RelationsState>,
    authed: Authed,
) -> std::result::Result<Json<Vec<GroupSummary>>, ApiError> {
    let me = authed.user_id.clone();
    let rows = {
        let p = &state.service;
        p.group_summary(&me)
    }
    .await?;
    Ok(Json(rows))
}
