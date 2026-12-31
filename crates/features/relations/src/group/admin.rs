//! 群管理面薄端口（方向 3 · #571）：把平台 `repo::groups_admin` 里的群公告、
//! 全员 / 单人禁言、入群审批开关、邀请 token、入群申请与 @提及台账等手写 SQL
//! 收敛到 `RelExec` 端口。
//!
//! 与 `super::read` 一样，这里的 `*_via` 只逐字执行平台既有单条 SQL
//! （`ON CONFLICT` UPSERT、`ORDER BY`、`LIMIT`、显式布尔 → 0/1 绑定），
//! 不做管理员断言、不做长度 / 数量校验、不做事务边界与 HTTP 错误映射；
//! 这些编排仍留在平台 `domain::groups_admin`。
//!
//! 平台专属列 / 表的规范建模决策（详见最终报告）：
//! * `groups.all_muted` / `groups.approval`：平台迁移以 `INTEGER NOT NULL DEFAULT 0`
//!   补列；relations 规范 schema 用幂等 `ensure_column` 补同型列，供本 crate 内存
//!   SQLite 单测与新库使用；平台库列由既有迁移维护，`ensure_column` 在平台库上是
//!   幂等 no-op。
//! * `group_announcement` / `group_mutes` / `group_invites` / `group_join_requests` /
//!   `group_mentions`：平台已有同名表（含外键与索引）；规范 schema 以
//!   `CREATE TABLE IF NOT EXISTS` 建**同列同类型同主键**的无外键版本（relations
//!   规范 schema 不持有 `users` 表，与既有 `groups`/`group_members` 一致省略 FK），
//!   平台库上 `IF NOT EXISTS` 不重建、不漂移 `schema_snapshot.txt`。
//! * `groups.announcement`（平台迁移补的遗留 TEXT 列）：当前无任何 repo SQL 读写
//!   （公告功能实际落在 `group_announcement` 表），不纳入规范 schema，避免携带死列。

use crate::exec::{RelExec, RelKind, RelParam, RelValue};
use crate::{RelError, Result};

// ───────────────────────────────────────────────────────────────────────────
// 行类型
// ───────────────────────────────────────────────────────────────────────────

/// 群公告行（`text, media_id, pinned_by, updated_at`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupAnnouncementRow {
    pub text: String,
    pub media_id: String,
    pub pinned_by: String,
    pub updated_at: i64,
}

/// 邀请 token 行（`group_id, expires_at`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupInviteRow {
    pub group_id: String,
    pub expires_at: i64,
}

/// 待审入群申请行（`user_id, requested_at`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupJoinRequestRow {
    pub user_id: String,
    pub requested_at: i64,
}

/// @提及行（`message_id, group_id, sender_id, created_at`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMentionRow {
    pub message_id: String,
    pub group_id: String,
    pub sender_id: String,
    pub created_at: i64,
}

fn pop_text(row: &mut Vec<RelValue>, what: &'static str) -> Result<String> {
    row.pop()
        .ok_or_else(|| RelError::Corrupt(what))?
        .into_text()
}

fn pop_int(row: &mut Vec<RelValue>, what: &'static str) -> Result<i64> {
    row.pop().ok_or_else(|| RelError::Corrupt(what))?.into_int()
}

// ───────────────────────────────────────────────────────────────────────────
// 群公告（单条置顶，UPSERT）
// ───────────────────────────────────────────────────────────────────────────

const UPSERT_ANNOUNCEMENT_SQL: &str = "INSERT INTO group_announcement(group_id, text, media_id, pinned_by, updated_at) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(group_id) DO UPDATE SET text = excluded.text, media_id = excluded.media_id, pinned_by = excluded.pinned_by, updated_at = excluded.updated_at";

pub async fn upsert_group_announcement_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    text: &str,
    media_id: &str,
    pinned_by: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        UPSERT_ANNOUNCEMENT_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Text(text.to_string()),
            RelParam::Text(media_id.to_string()),
            RelParam::Text(pinned_by.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

const GROUP_ANNOUNCEMENT_SQL: &str =
    "SELECT text, media_id, pinned_by, updated_at FROM group_announcement WHERE group_id = ?1";

pub async fn group_announcement_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Option<GroupAnnouncementRow>> {
    let Some(mut row) = exec
        .query(
            GROUP_ANNOUNCEMENT_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Text, RelKind::Text, RelKind::Text, RelKind::Int],
        )
        .await?
    else {
        return Ok(None);
    };
    let updated_at = pop_int(&mut row, "announcement updated_at")?;
    let pinned_by = pop_text(&mut row, "announcement pinned_by")?;
    let media_id = pop_text(&mut row, "announcement media_id")?;
    let text = pop_text(&mut row, "announcement text")?;
    Ok(Some(GroupAnnouncementRow {
        text,
        media_id,
        pinned_by,
        updated_at,
    }))
}

// ───────────────────────────────────────────────────────────────────────────
// 单人禁言（until_ms 定时自然解除）
// ───────────────────────────────────────────────────────────────────────────

const UPSERT_MEMBER_MUTE_SQL: &str = "INSERT INTO group_mutes(group_id, user_id, until_ms) VALUES(?1, ?2, ?3) ON CONFLICT(group_id, user_id) DO UPDATE SET until_ms = excluded.until_ms";

pub async fn upsert_group_member_mute_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
    until_ms: i64,
) -> Result<usize> {
    exec.exec(
        UPSERT_MEMBER_MUTE_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Text(user_id.to_string()),
            RelParam::Int(until_ms),
        ],
    )
    .await
}

const DELETE_MEMBER_MUTE_SQL: &str = "DELETE FROM group_mutes WHERE group_id = ?1 AND user_id = ?2";

/// 删除单人禁言，返回受影响行数（平台据此 `changed == 1` 转 NotFound）。
pub async fn delete_group_member_mute_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
) -> Result<usize> {
    exec.exec(
        DELETE_MEMBER_MUTE_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Text(user_id.to_string()),
        ],
    )
    .await
}

const MUTE_UNTIL_SQL: &str =
    "SELECT until_ms FROM group_mutes WHERE group_id = ?1 AND user_id = ?2";

pub async fn group_member_mute_until_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
) -> Result<Option<i64>> {
    let Some(row) = exec
        .query(
            MUTE_UNTIL_SQL,
            &[
                RelParam::Text(group_id.to_string()),
                RelParam::Text(user_id.to_string()),
            ],
            &[RelKind::Int],
        )
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(
        row.into_iter()
            .next()
            .ok_or_else(|| RelError::Corrupt("mute until missing"))?
            .into_int()?,
    ))
}

// ───────────────────────────────────────────────────────────────────────────
// 全员禁言开关（groups.all_muted，平台专属列）
// ───────────────────────────────────────────────────────────────────────────

const SET_ALL_MUTED_SQL: &str = "UPDATE groups SET all_muted = ?1 WHERE id = ?2";

pub async fn set_group_all_muted_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    on: bool,
) -> Result<usize> {
    exec.exec(
        SET_ALL_MUTED_SQL,
        &[
            RelParam::Int(on as i64),
            RelParam::Text(group_id.to_string()),
        ],
    )
    .await
}

const ALL_MUTED_SQL: &str = "SELECT all_muted FROM groups WHERE id = ?1";

/// 读全员禁言原始 0/1；群不存在返回 `None`（平台 repo 据此补 NotFound，
/// 保持历史非 optional `query_row` 的错误映射）。
pub async fn group_all_muted_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Option<i64>> {
    let Some(row) = exec
        .query(
            ALL_MUTED_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Int],
        )
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(
        row.into_iter()
            .next()
            .ok_or_else(|| RelError::Corrupt("all_muted missing"))?
            .into_int()?,
    ))
}

// ───────────────────────────────────────────────────────────────────────────
// 入群审批开关（groups.approval，平台专属列）
// ───────────────────────────────────────────────────────────────────────────

const SET_JOIN_APPROVAL_SQL: &str = "UPDATE groups SET approval = ?1 WHERE id = ?2";

pub async fn set_group_join_approval_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    on: bool,
) -> Result<usize> {
    exec.exec(
        SET_JOIN_APPROVAL_SQL,
        &[
            RelParam::Int(on as i64),
            RelParam::Text(group_id.to_string()),
        ],
    )
    .await
}

const JOIN_APPROVAL_SQL: &str = "SELECT approval FROM groups WHERE id = ?1";

/// 读审批开关原始 0/1；群不存在返回 `None`（平台 repo 据此补 NotFound）。
pub async fn group_join_approval_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Option<i64>> {
    let Some(row) = exec
        .query(
            JOIN_APPROVAL_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Int],
        )
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(
        row.into_iter()
            .next()
            .ok_or_else(|| RelError::Corrupt("approval missing"))?
            .into_int()?,
    ))
}

// ───────────────────────────────────────────────────────────────────────────
// 邀请 token（带过期）
// ───────────────────────────────────────────────────────────────────────────

const INSERT_INVITE_SQL: &str =
    "INSERT INTO group_invites(token, group_id, created_by, expires_at) VALUES(?1, ?2, ?3, ?4)";

pub async fn insert_group_invite_via<E: RelExec + ?Sized>(
    exec: &E,
    token: &str,
    group_id: &str,
    created_by: &str,
    expires_at: i64,
) -> Result<usize> {
    exec.exec(
        INSERT_INVITE_SQL,
        &[
            RelParam::Text(token.to_string()),
            RelParam::Text(group_id.to_string()),
            RelParam::Text(created_by.to_string()),
            RelParam::Int(expires_at),
        ],
    )
    .await
}

const INVITE_SQL: &str = "SELECT group_id, expires_at FROM group_invites WHERE token = ?1";

pub async fn group_invite_via<E: RelExec + ?Sized>(
    exec: &E,
    token: &str,
) -> Result<Option<GroupInviteRow>> {
    let Some(mut row) = exec
        .query(
            INVITE_SQL,
            &[RelParam::Text(token.to_string())],
            &[RelKind::Text, RelKind::Int],
        )
        .await?
    else {
        return Ok(None);
    };
    let expires_at = pop_int(&mut row, "invite expires_at")?;
    let group_id = pop_text(&mut row, "invite group_id")?;
    Ok(Some(GroupInviteRow {
        group_id,
        expires_at,
    }))
}

// ───────────────────────────────────────────────────────────────────────────
// 入群申请（pending / approved / rejected 状态机）
// ───────────────────────────────────────────────────────────────────────────

const UPSERT_JOIN_REQUEST_SQL: &str = "INSERT INTO group_join_requests(group_id, user_id, status, requested_at) VALUES(?1, ?2, 'pending', ?3) ON CONFLICT(group_id, user_id) DO UPDATE SET status = 'pending', requested_at = excluded.requested_at";

pub async fn upsert_group_join_request_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        UPSERT_JOIN_REQUEST_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Text(user_id.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

const JOIN_REQUESTS_SQL: &str = "SELECT user_id, requested_at FROM group_join_requests WHERE group_id = ?1 AND status = 'pending' ORDER BY requested_at";

pub async fn group_join_requests_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Vec<GroupJoinRequestRow>> {
    let rows = exec
        .query_many(
            JOIN_REQUESTS_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Text, RelKind::Int],
        )
        .await?;
    rows.into_iter()
        .map(|mut row| {
            let requested_at = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("join request requested_at missing"))?
                .into_int()?;
            let user_id = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("join request user_id missing"))?
                .into_text()?;
            Ok(GroupJoinRequestRow {
                user_id,
                requested_at,
            })
        })
        .collect()
}

const JOIN_REQUEST_STATUS_SQL: &str =
    "SELECT status FROM group_join_requests WHERE group_id = ?1 AND user_id = ?2";

pub async fn group_join_request_status_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
) -> Result<Option<String>> {
    let Some(row) = exec
        .query(
            JOIN_REQUEST_STATUS_SQL,
            &[
                RelParam::Text(group_id.to_string()),
                RelParam::Text(user_id.to_string()),
            ],
            &[RelKind::Text],
        )
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(
        row.into_iter()
            .next()
            .ok_or_else(|| RelError::Corrupt("join request status missing"))?
            .into_text()?,
    ))
}

const UPDATE_JOIN_REQUEST_STATUS_SQL: &str =
    "UPDATE group_join_requests SET status = ?1 WHERE group_id = ?2 AND user_id = ?3";

/// 无条件更新申请状态（管理员显式批准 / 驳回，允许从 rejected 重新批准）。
pub async fn update_group_join_request_status_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
    status: &str,
) -> Result<usize> {
    exec.exec(
        UPDATE_JOIN_REQUEST_STATUS_SQL,
        &[
            RelParam::Text(status.to_string()),
            RelParam::Text(group_id.to_string()),
            RelParam::Text(user_id.to_string()),
        ],
    )
    .await
}

// ───────────────────────────────────────────────────────────────────────────
// @提及台账（同一消息对同一被提及者幂等）
// ───────────────────────────────────────────────────────────────────────────

const INSERT_GROUP_MENTION_SQL: &str = "INSERT INTO group_mentions(group_id, message_id, sender_id, mentioned_user_id, created_at) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(group_id, message_id, mentioned_user_id) DO NOTHING";

/// 落一条 @提及，返回实际新增行数（重复主键为 0）。
pub async fn insert_group_mention_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    message_id: &str,
    sender_id: &str,
    mentioned_user_id: &str,
    created_at: i64,
) -> Result<usize> {
    exec.exec(
        INSERT_GROUP_MENTION_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Text(message_id.to_string()),
            RelParam::Text(sender_id.to_string()),
            RelParam::Text(mentioned_user_id.to_string()),
            RelParam::Int(created_at),
        ],
    )
    .await
}

const GROUP_MENTIONS_FOR_USER_SQL: &str = "SELECT message_id, group_id, sender_id, created_at FROM group_mentions WHERE group_id = ?1 AND mentioned_user_id = ?2 AND created_at > ?3 ORDER BY created_at ASC, message_id ASC LIMIT ?4";

/// 增量拉取"发给我的 @提及"：`created_at > since_ms`，按时间升序，limit 夹紧由调用方负责。
pub async fn group_mentions_for_user_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
    since_ms: i64,
    limit: i64,
) -> Result<Vec<GroupMentionRow>> {
    let rows = exec
        .query_many(
            GROUP_MENTIONS_FOR_USER_SQL,
            &[
                RelParam::Text(group_id.to_string()),
                RelParam::Text(user_id.to_string()),
                RelParam::Int(since_ms),
                RelParam::Int(limit),
            ],
            &[RelKind::Text, RelKind::Text, RelKind::Text, RelKind::Int],
        )
        .await?;
    rows.into_iter()
        .map(|mut row| {
            let created_at = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("mention created_at missing"))?
                .into_int()?;
            let sender_id = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("mention sender_id missing"))?
                .into_text()?;
            let group_id = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("mention group_id missing"))?
                .into_text()?;
            let message_id = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("mention message_id missing"))?
                .into_text()?;
            Ok(GroupMentionRow {
                message_id,
                group_id,
                sender_id,
                created_at,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::insert_group_row_via;
    use crate::testing::db;
    use rusqlite::Connection;

    async fn seed_group(conn: &Connection, id: &str) {
        insert_group_row_via(conn, id, "管理群", "u1", 1_000)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn announcement_upsert_and_read_roundtrip() {
        let conn = db();
        seed_group(&conn, "g1").await;
        assert_eq!(group_announcement_via(&conn, "g1").await.unwrap(), None);

        assert_eq!(
            upsert_group_announcement_via(&conn, "g1", "第一版", "m1", "u1", 1_000)
                .await
                .unwrap(),
            1
        );
        let a = group_announcement_via(&conn, "g1")
            .await
            .unwrap()
            .expect("announcement");
        assert_eq!(a.text, "第一版");
        assert_eq!(a.media_id, "m1");
        assert_eq!(a.pinned_by, "u1");
        assert_eq!(a.updated_at, 1_000);

        // 同主键 UPSERT：更新而非新增。
        upsert_group_announcement_via(&conn, "g1", "第二版", "", "u2", 2_000)
            .await
            .unwrap();
        let a = group_announcement_via(&conn, "g1")
            .await
            .unwrap()
            .expect("announcement");
        assert_eq!(a.text, "第二版");
        assert_eq!(a.media_id, "");
        assert_eq!(a.pinned_by, "u2");
        assert_eq!(a.updated_at, 2_000);
    }

    #[tokio::test]
    async fn member_mute_upsert_delete_and_expiry_read() {
        let conn = db();
        seed_group(&conn, "g1").await;
        assert_eq!(
            group_member_mute_until_via(&conn, "g1", "u2")
                .await
                .unwrap(),
            None
        );

        upsert_group_member_mute_via(&conn, "g1", "u2", 5_000)
            .await
            .unwrap();
        assert_eq!(
            group_member_mute_until_via(&conn, "g1", "u2")
                .await
                .unwrap(),
            Some(5_000)
        );

        // 重复 UPSERT 覆盖截止时间。
        upsert_group_member_mute_via(&conn, "g1", "u2", 9_000)
            .await
            .unwrap();
        assert_eq!(
            group_member_mute_until_via(&conn, "g1", "u2")
                .await
                .unwrap(),
            Some(9_000)
        );

        // 删除命中 1 行；重复删除 0 行。
        assert_eq!(
            delete_group_member_mute_via(&conn, "g1", "u2")
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            delete_group_member_mute_via(&conn, "g1", "u2")
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            group_member_mute_until_via(&conn, "g1", "u2")
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn all_muted_and_approval_switches_persist_0_1() {
        let conn = db();
        seed_group(&conn, "g1").await;

        // 规范 schema 补列默认 0；群不存在返回 None（平台补 NotFound）。
        assert_eq!(group_all_muted_via(&conn, "g1").await.unwrap(), Some(0));
        assert_eq!(group_join_approval_via(&conn, "g1").await.unwrap(), Some(0));
        assert_eq!(group_all_muted_via(&conn, "missing").await.unwrap(), None);
        assert_eq!(
            group_join_approval_via(&conn, "missing").await.unwrap(),
            None
        );

        set_group_all_muted_via(&conn, "g1", true).await.unwrap();
        assert_eq!(group_all_muted_via(&conn, "g1").await.unwrap(), Some(1));
        set_group_all_muted_via(&conn, "g1", false).await.unwrap();
        assert_eq!(group_all_muted_via(&conn, "g1").await.unwrap(), Some(0));

        set_group_join_approval_via(&conn, "g1", true)
            .await
            .unwrap();
        assert_eq!(group_join_approval_via(&conn, "g1").await.unwrap(), Some(1));
        set_group_join_approval_via(&conn, "g1", false)
            .await
            .unwrap();
        assert_eq!(group_join_approval_via(&conn, "g1").await.unwrap(), Some(0));
    }

    #[tokio::test]
    async fn invite_token_insert_and_lookup() {
        let conn = db();
        seed_group(&conn, "g1").await;
        assert_eq!(group_invite_via(&conn, "nope").await.unwrap(), None);

        insert_group_invite_via(&conn, "tok1", "g1", "u1", 9_999)
            .await
            .unwrap();
        let inv = group_invite_via(&conn, "tok1")
            .await
            .unwrap()
            .expect("invite");
        assert_eq!(inv.group_id, "g1");
        assert_eq!(inv.expires_at, 9_999);
    }

    #[tokio::test]
    async fn join_request_state_machine_and_pending_list_order() {
        let conn = db();
        seed_group(&conn, "g1").await;

        // 初始无申请。
        assert_eq!(
            group_join_request_status_via(&conn, "g1", "u2")
                .await
                .unwrap(),
            None
        );
        assert!(group_join_requests_via(&conn, "g1")
            .await
            .unwrap()
            .is_empty());

        upsert_group_join_request_via(&conn, "g1", "u2", 1_000)
            .await
            .unwrap();
        upsert_group_join_request_via(&conn, "g1", "u3", 1_200)
            .await
            .unwrap();
        // 重复提交重置为 pending 并刷新时间。
        upsert_group_join_request_via(&conn, "g1", "u2", 1_500)
            .await
            .unwrap();

        assert_eq!(
            group_join_request_status_via(&conn, "g1", "u2")
                .await
                .unwrap()
                .as_deref(),
            Some("pending")
        );
        let pending = group_join_requests_via(&conn, "g1").await.unwrap();
        // SQL 口径 `ORDER BY requested_at`（ASC）：u3=1200 在前，u2 刷新到 1500 在后。
        assert_eq!(
            pending
                .iter()
                .map(|r| r.user_id.as_str())
                .collect::<Vec<_>>(),
            vec!["u3", "u2"],
            "ORDER BY requested_at ASC"
        );
        assert_eq!(pending[0].requested_at, 1_200);
        assert_eq!(pending[1].requested_at, 1_500);

        // 批准后不再出现在 pending 列表；状态可读。
        update_group_join_request_status_via(&conn, "g1", "u2", "approved")
            .await
            .unwrap();
        assert_eq!(
            group_join_request_status_via(&conn, "g1", "u2")
                .await
                .unwrap()
                .as_deref(),
            Some("approved")
        );
        let pending = group_join_requests_via(&conn, "g1").await.unwrap();
        assert_eq!(
            pending
                .iter()
                .map(|r| r.user_id.as_str())
                .collect::<Vec<_>>(),
            vec!["u3"]
        );

        // 管理员可从 rejected 重新批准（无条件 UPDATE）。
        update_group_join_request_status_via(&conn, "g1", "u3", "rejected")
            .await
            .unwrap();
        assert_eq!(
            group_join_request_status_via(&conn, "g1", "u3")
                .await
                .unwrap()
                .as_deref(),
            Some("rejected")
        );
        update_group_join_request_status_via(&conn, "g1", "u3", "approved")
            .await
            .unwrap();
        assert_eq!(
            group_join_request_status_via(&conn, "g1", "u3")
                .await
                .unwrap()
                .as_deref(),
            Some("approved")
        );
    }

    #[tokio::test]
    async fn mentions_are_idempotent_and_incremental_ordered() {
        let conn = db();
        seed_group(&conn, "g1").await;

        // 同一 (message, mentioned) 重复落库：第二次 0 行（主键 DO NOTHING）。
        assert_eq!(
            insert_group_mention_via(&conn, "g1", "m1", "u1", "u2", 1_000)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            insert_group_mention_via(&conn, "g1", "m1", "u1", "u2", 1_000)
                .await
                .unwrap(),
            0
        );
        insert_group_mention_via(&conn, "g1", "m2", "u1", "u2", 1_100)
            .await
            .unwrap();
        insert_group_mention_via(&conn, "g1", "m3", "u1", "u3", 1_200)
            .await
            .unwrap();

        // 只拉发给 u2 的、since 严格大于 0，按 created_at ASC, message_id ASC。
        let got = group_mentions_for_user_via(&conn, "g1", "u2", 0, 100)
            .await
            .unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].message_id, "m1");
        assert_eq!(got[1].message_id, "m2");
        assert_eq!(got[0].group_id, "g1");
        assert_eq!(got[0].sender_id, "u1");

        // 游标严格大于：since=1_000 只留 m2。
        let got = group_mentions_for_user_via(&conn, "g1", "u2", 1_000, 100)
            .await
            .unwrap();
        assert_eq!(
            got.iter()
                .map(|m| m.message_id.as_str())
                .collect::<Vec<_>>(),
            vec!["m2"]
        );

        // limit 夹紧由调用方负责；这里验证 LIMIT 生效。
        let got = group_mentions_for_user_via(&conn, "g1", "u2", 0, 1)
            .await
            .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].message_id, "m1");

        // u3 只收到 m3（按 mentioned_user_id 隔离）。
        let u3 = group_mentions_for_user_via(&conn, "g1", "u3", 0, 100)
            .await
            .unwrap();
        assert_eq!(u3.len(), 1);
        assert_eq!(u3[0].message_id, "m3");
    }
}
