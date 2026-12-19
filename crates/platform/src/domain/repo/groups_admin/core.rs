//! **仓储层**（`groups_admin`）：只干 SQL 适配。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。
//!
//! 方向 3（#571）：群公告 / 禁言 / 审批 / 邀请 / 申请 / @提及的手写 SQL 已下沉到
//! `wxlike_relations::group::*_via`（经 [`StorageSqlExec`] 走 `RelExec` 端口）。
//! 本文件只保留：
//! * 平台领域记录结构（`AnnouncementRecord` 等）与 relations 行类型的映射；
//! * `RelError → PlatformError` 错误映射；
//! * 历史非 optional 读取（`all_muted` / `join_approval` 群不存在 → `NotFound`）
//!   的错误语义补回；
//! * 管理侧编排、权限校验与事务边界仍在 `domain::groups_admin`。

use crate::error::{PlatformError, Result};
use crate::storage::StorageConnection;

/// 群公告行；业务上限与管理员断言留在 domain。
pub(in crate::domain) struct AnnouncementRecord {
    pub text: String,
    pub media_id: String,
    pub pinned_by: String,
    pub updated_at: i64,
}

/// 邀请 token 的入群所需字段。
pub(in crate::domain) struct InviteRecord {
    pub group_id: String,
    pub expires_at: i64,
}

/// 待审入群请求。
pub(in crate::domain) struct JoinRequestRecord {
    pub user_id: String,
    pub requested_at: i64,
}

pub(in crate::domain) fn upsert_announcement(
    c: &StorageConnection<'_>,
    group: &str,
    text: &str,
    media_id: &str,
    pinned_by: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::upsert_group_announcement_via(
        &exec, group, text, media_id, pinned_by, now,
    )
    .map_err(PlatformError::from)
    .map(|_| ())
}

pub(in crate::domain) fn announcement(
    c: &StorageConnection<'_>,
    group: &str,
) -> Result<Option<AnnouncementRecord>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let row = wxlike_relations::group::group_announcement_via(&exec, group)
        .map_err(PlatformError::from)?;
    Ok(row.map(|r| AnnouncementRecord {
        text: r.text,
        media_id: r.media_id,
        pinned_by: r.pinned_by,
        updated_at: r.updated_at,
    }))
}

pub(in crate::domain) fn upsert_member_mute(
    c: &StorageConnection<'_>,
    group: &str,
    target: &str,
    until_ms: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::upsert_group_member_mute_via(&exec, group, target, until_ms)
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn delete_member_mute(
    c: &StorageConnection<'_>,
    group: &str,
    target: &str,
) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let changed = wxlike_relations::group::delete_group_member_mute_via(&exec, group, target)
        .map_err(PlatformError::from)?;
    Ok(changed == 1)
}

pub(in crate::domain) fn set_all_muted(
    c: &StorageConnection<'_>,
    group: &str,
    on: bool,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::set_group_all_muted_via(&exec, group, on)
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn all_muted(c: &StorageConnection<'_>, group: &str) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    // 历史口径：群不存在时 query_row 直接 NotFound（未用 .optional()）；
    // via 对无行返回 None，这里补回同样的错误映射。
    let all = wxlike_relations::group::group_all_muted_via(&exec, group)
        .map_err(PlatformError::from)?
        .ok_or(PlatformError::NotFound)?;
    Ok(all != 0)
}

pub(in crate::domain) fn mute_until(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
) -> Result<Option<i64>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::group_member_mute_until_via(&exec, group, user)
        .map_err(PlatformError::from)
}

pub(in crate::domain) fn member_count(c: &StorageConnection<'_>, group: &str) -> Result<i64> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::group_member_count_via(&exec, group).map_err(PlatformError::from)
}

pub(in crate::domain) use crate::domain::repo::users::user_exists;

/// 直接写入群成员（管理侧）。SQL 与 2b-7 落地的
/// [`wxlike_relations::group::insert_group_member_via`] 逐字同形（`my_remark=''`、
/// `ON CONFLICT(group_id, user_id) DO NOTHING`），这里直接复用该端口变体，
/// 消除重复手写 SQL；管理侧编排与事务仍在平台域层。
pub(in crate::domain) fn insert_member_direct(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
    role: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::insert_group_member_via(&exec, group, user, role, now)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn set_join_approval(
    c: &StorageConnection<'_>,
    group: &str,
    on: bool,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::set_group_join_approval_via(&exec, group, on)
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn insert_invite(
    c: &StorageConnection<'_>,
    token: &str,
    group: &str,
    created_by: &str,
    expires_at: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::insert_group_invite_via(&exec, token, group, created_by, expires_at)
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn invite(
    c: &StorageConnection<'_>,
    token: &str,
) -> Result<Option<InviteRecord>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let row =
        wxlike_relations::group::group_invite_via(&exec, token).map_err(PlatformError::from)?;
    Ok(row.map(|r| InviteRecord {
        group_id: r.group_id,
        expires_at: r.expires_at,
    }))
}

pub(in crate::domain) fn join_approval(c: &StorageConnection<'_>, group: &str) -> Result<i64> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    // 同 `all_muted`：历史非 optional 读取，群不存在补 NotFound。
    wxlike_relations::group::group_join_approval_via(&exec, group)
        .map_err(PlatformError::from)?
        .ok_or(PlatformError::NotFound)
}

pub(in crate::domain) fn upsert_join_request(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::upsert_group_join_request_via(&exec, group, user, now)
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn join_requests(
    c: &StorageConnection<'_>,
    group: &str,
) -> Result<Vec<JoinRequestRecord>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let rows = wxlike_relations::group::group_join_requests_via(&exec, group)
        .map_err(PlatformError::from)?;
    Ok(rows
        .into_iter()
        .map(|r| JoinRequestRecord {
            user_id: r.user_id,
            requested_at: r.requested_at,
        })
        .collect())
}

/// 读某用户在某群的入群申请状态（`pending`/`approved`/`rejected`）；无行 = None。
pub(in crate::domain) fn join_request_status(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
) -> Result<Option<String>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::group_join_request_status_via(&exec, group, user)
        .map_err(PlatformError::from)
}

/// 无条件更新申请状态（管理员显式批准/驳回，允许从 rejected 重新批准）。
pub(in crate::domain) fn update_join_request_status(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
    status: &str,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::update_group_join_request_status_via(&exec, group, user, status)
        .map_err(PlatformError::from)
        .map(|_| ())
}

/// 落一条 @提及（同一消息对同一被提及者幂等，靠主键 ON CONFLICT DO NOTHING）。
pub(in crate::domain) fn insert_group_mention(
    c: &StorageConnection<'_>,
    group_id: &str,
    message_id: &str,
    sender_id: &str,
    mentioned_user_id: &str,
    created_at: i64,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::insert_group_mention_via(
        &exec,
        group_id,
        message_id,
        sender_id,
        mentioned_user_id,
        created_at,
    )
    .map_err(PlatformError::from)
}

/// 增量拉取"发给我的 @提及"：`created_at > since_ms`，按时间升序，limit 夹紧。
pub(in crate::domain) fn group_mentions_for_user(
    c: &StorageConnection<'_>,
    group_id: &str,
    user_id: &str,
    since_ms: i64,
    limit: i64,
) -> Result<Vec<crate::domain::groups_admin::GroupMention>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let rows = wxlike_relations::group::group_mentions_for_user_via(
        &exec, group_id, user_id, since_ms, limit,
    )
    .map_err(PlatformError::from)?;
    Ok(rows
        .into_iter()
        .map(|r| crate::domain::groups_admin::GroupMention {
            message_id: r.message_id,
            group_id: r.group_id,
            sender_id: r.sender_id,
            created_at: r.created_at,
        })
        .collect())
}
