//! **仓储层**（`groups_admin`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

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
    c.execute(
        "INSERT INTO group_announcement(group_id, text, media_id, pinned_by, updated_at) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(group_id) DO UPDATE SET text = excluded.text, media_id = excluded.media_id, pinned_by = excluded.pinned_by, updated_at = excluded.updated_at",
        params![group, text, media_id, pinned_by, now],
    )?;
    Ok(())
}

pub(in crate::domain) fn announcement(
    c: &StorageConnection<'_>,
    group: &str,
) -> Result<Option<AnnouncementRecord>> {
    let row = c
        .query_row(
            "SELECT text, media_id, pinned_by, updated_at FROM group_announcement WHERE group_id = ?1",
            params![group],
            |r| {
                Ok(AnnouncementRecord {
                    text: r.get(0)?,
                    media_id: r.get(1)?,
                    pinned_by: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

pub(in crate::domain) fn upsert_member_mute(
    c: &StorageConnection<'_>,
    group: &str,
    target: &str,
    until_ms: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO group_mutes(group_id, user_id, until_ms) VALUES(?1, ?2, ?3) ON CONFLICT(group_id, user_id) DO UPDATE SET until_ms = excluded.until_ms",
        params![group, target, until_ms],
    )?;
    Ok(())
}

pub(in crate::domain) fn delete_member_mute(
    c: &StorageConnection<'_>,
    group: &str,
    target: &str,
) -> Result<bool> {
    let changed = c.execute(
        "DELETE FROM group_mutes WHERE group_id = ?1 AND user_id = ?2",
        params![group, target],
    )?;
    Ok(changed == 1)
}

pub(in crate::domain) fn set_all_muted(
    c: &StorageConnection<'_>,
    group: &str,
    on: bool,
) -> Result<()> {
    c.execute(
        "UPDATE groups SET all_muted = ?1 WHERE id = ?2",
        params![on as i64, group],
    )?;
    Ok(())
}

pub(in crate::domain) fn all_muted(c: &StorageConnection<'_>, group: &str) -> Result<bool> {
    let all: i64 = c.query_row(
        "SELECT all_muted FROM groups WHERE id = ?1",
        params![group],
        |r| r.get(0),
    )?;
    Ok(all != 0)
}

pub(in crate::domain) fn mute_until(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
) -> Result<Option<i64>> {
    let until = c
        .query_row(
            "SELECT until_ms FROM group_mutes WHERE group_id = ?1 AND user_id = ?2",
            params![group, user],
            |r| r.get(0),
        )
        .optional()?;
    Ok(until)
}

pub(in crate::domain) fn member_count(c: &StorageConnection<'_>, group: &str) -> Result<i64> {
    let count = c.query_row(
        "SELECT COUNT(*) FROM group_members WHERE group_id = ?1",
        params![group],
        |r| r.get(0),
    )?;
    Ok(count)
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
    c.execute(
        "UPDATE groups SET approval = ?1 WHERE id = ?2",
        params![on as i64, group],
    )?;
    Ok(())
}

pub(in crate::domain) fn insert_invite(
    c: &StorageConnection<'_>,
    token: &str,
    group: &str,
    created_by: &str,
    expires_at: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO group_invites(token, group_id, created_by, expires_at) VALUES(?1, ?2, ?3, ?4)",
        params![token, group, created_by, expires_at],
    )?;
    Ok(())
}

pub(in crate::domain) fn invite(
    c: &StorageConnection<'_>,
    token: &str,
) -> Result<Option<InviteRecord>> {
    let row = c
        .query_row(
            "SELECT group_id, expires_at FROM group_invites WHERE token = ?1",
            params![token],
            |r| {
                Ok(InviteRecord {
                    group_id: r.get(0)?,
                    expires_at: r.get(1)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

pub(in crate::domain) fn join_approval(c: &StorageConnection<'_>, group: &str) -> Result<i64> {
    let approval = c.query_row(
        "SELECT approval FROM groups WHERE id = ?1",
        params![group],
        |r| r.get(0),
    )?;
    Ok(approval)
}

pub(in crate::domain) fn upsert_join_request(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO group_join_requests(group_id, user_id, status, requested_at) VALUES(?1, ?2, 'pending', ?3) ON CONFLICT(group_id, user_id) DO UPDATE SET status = 'pending', requested_at = excluded.requested_at",
        params![group, user, now],
    )?;
    Ok(())
}

pub(in crate::domain) fn join_requests(
    c: &StorageConnection<'_>,
    group: &str,
) -> Result<Vec<JoinRequestRecord>> {
    let stmt = c.prepare(
        "SELECT user_id, requested_at FROM group_join_requests WHERE group_id = ?1 AND status = 'pending' ORDER BY requested_at",
    )?;
    let rows = stmt.query_map(params![group], |r| {
        Ok(JoinRequestRecord {
            user_id: r.get(0)?,
            requested_at: r.get(1)?,
        })
    })?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

/// 读某用户在某群的入群申请状态（`pending`/`approved`/`rejected`）；无行 = None。
pub(in crate::domain) fn join_request_status(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
) -> Result<Option<String>> {
    let status = c
        .query_row(
            "SELECT status FROM group_join_requests WHERE group_id = ?1 AND user_id = ?2",
            params![group, user],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(status)
}

/// 无条件更新申请状态（管理员显式批准/驳回，允许从 rejected 重新批准）。
pub(in crate::domain) fn update_join_request_status(
    c: &StorageConnection<'_>,
    group: &str,
    user: &str,
    status: &str,
) -> Result<()> {
    c.execute(
        "UPDATE group_join_requests SET status = ?1 WHERE group_id = ?2 AND user_id = ?3",
        params![status, group, user],
    )?;
    Ok(())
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
    c.execute(
        "INSERT INTO group_mentions(group_id, message_id, sender_id, mentioned_user_id, created_at) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(group_id, message_id, mentioned_user_id) DO NOTHING",
        params![
            group_id,
            message_id,
            sender_id,
            mentioned_user_id,
            created_at
        ],
    )
}

/// 增量拉取"发给我的 @提及"：`created_at > since_ms`，按时间升序，limit 夹紧。
pub(in crate::domain) fn group_mentions_for_user(
    c: &StorageConnection<'_>,
    group_id: &str,
    user_id: &str,
    since_ms: i64,
    limit: i64,
) -> Result<Vec<crate::domain::groups_admin::GroupMention>> {
    let stmt = c.prepare(
        "SELECT message_id, group_id, sender_id, created_at FROM group_mentions WHERE group_id = ?1 AND mentioned_user_id = ?2 AND created_at > ?3 ORDER BY created_at ASC, message_id ASC LIMIT ?4",
    )?;
    let rows = stmt.query_map(params![group_id, user_id, since_ms, limit], |r| {
        Ok(crate::domain::groups_admin::GroupMention {
            message_id: r.get::<_, String>(0)?,
            group_id: r.get::<_, String>(1)?,
            sender_id: r.get::<_, String>(2)?,
            created_at: r.get::<_, i64>(3)?,
        })
    })?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}
