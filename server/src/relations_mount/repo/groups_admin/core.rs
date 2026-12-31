//! **仓储层**（`groups_admin`）：只干 SQL 适配。可见性 `pub(crate)`——
//! handler 层在编译期看不到这里，绕不过去。
//!
//! 方向 3（#571）：群公告 / 禁言 / 审批 / 邀请 / 申请 / @提及的手写 SQL 已下沉到
//! `wxlike_relations::group::*_via`（经 [`RelExecAdapter`] 走 `RelExec` 端口）。
//! 本文件只保留：
//! * 平台领域记录结构（`AnnouncementRecord` 等）与 relations 行类型的映射；
//! * `RelError → PlatformError` 错误映射；
//! * 历史非 optional 读取（`all_muted` / `join_approval` 群不存在 → `NotFound`）
//!   的错误语义补回；
//! * 管理侧编排、权限校验与事务边界仍在 `domain::groups_admin`。

use wxlike_platform::error::{PlatformError, Result};
use wxlike_platform::storage::{params, OptionalExt as _, StorageConnection, StorageDialect};

/// 群公告行；业务上限与管理员断言留在 domain。
pub(crate) struct AnnouncementRecord {
    pub text: String,
    pub media_id: String,
    pub pinned_by: String,
    pub updated_at: i64,
}

/// 邀请 token 的入群所需字段。
pub(crate) struct InviteRecord {
    pub group_id: String,
    pub expires_at: i64,
}

/// 待审入群请求。
pub(crate) struct JoinRequestRecord {
    pub user_id: String,
    pub requested_at: i64,
}

pub(crate) async fn upsert_announcement(
    c: &StorageConnection,
    group: &str,
    text: &str,
    media_id: &str,
    pinned_by: &str,
    now: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::upsert_group_announcement_via(
        &exec, group, text, media_id, pinned_by, now,
    )
    .await
    .map_err(PlatformError::from)
    .map(|_| ())
}

pub(crate) async fn announcement(
    c: &StorageConnection,
    group: &str,
) -> Result<Option<AnnouncementRecord>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let row = wxlike_relations::group::group_announcement_via(&exec, group)
        .await
        .map_err(PlatformError::from)?;
    Ok(row.map(|r| AnnouncementRecord {
        text: r.text,
        media_id: r.media_id,
        pinned_by: r.pinned_by,
        updated_at: r.updated_at,
    }))
}

pub(crate) async fn upsert_member_mute(
    c: &StorageConnection,
    group: &str,
    target: &str,
    until_ms: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::upsert_group_member_mute_via(&exec, group, target, until_ms)
        .await
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(crate) async fn delete_member_mute(
    c: &StorageConnection,
    group: &str,
    target: &str,
) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let changed = wxlike_relations::group::delete_group_member_mute_via(&exec, group, target)
        .await
        .map_err(PlatformError::from)?;
    Ok(changed == 1)
}

pub(crate) async fn set_all_muted(c: &StorageConnection, group: &str, on: bool) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::set_group_all_muted_via(&exec, group, on)
        .await
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(crate) async fn all_muted(c: &StorageConnection, group: &str) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    // 历史口径：群不存在时 query_row 直接 NotFound（未用 .optional()）；
    // via 对无行返回 None，这里补回同样的错误映射。
    let all = wxlike_relations::group::group_all_muted_via(&exec, group)
        .await
        .map_err(PlatformError::from)?
        .ok_or(PlatformError::NotFound)?;
    Ok(all != 0)
}

pub(crate) async fn mute_until(
    c: &StorageConnection,
    group: &str,
    user: &str,
) -> Result<Option<i64>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::group_member_mute_until_via(&exec, group, user)
        .await
        .map_err(PlatformError::from)
}

pub(crate) async fn member_count(c: &StorageConnection, group: &str) -> Result<i64> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::group_member_count_via(&exec, group)
        .await
        .map_err(PlatformError::from)
}

pub(crate) use wxlike_platform::domain::repo::users::user_exists;

/// 直接写入群成员（管理侧）。SQL 与 2b-7 落地的
/// [`wxlike_relations::group::insert_group_member_via`] 逐字同形（`my_remark=''`、
/// `ON CONFLICT(group_id, user_id) DO NOTHING`），这里直接复用该端口变体，
/// 消除重复手写 SQL；管理侧编排与事务仍在平台域层。
pub(crate) async fn insert_member_direct(
    c: &StorageConnection,
    group: &str,
    user: &str,
    role: &str,
    now: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::insert_group_member_via(&exec, group, user, role, now)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

pub(crate) async fn set_join_approval(c: &StorageConnection, group: &str, on: bool) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::set_group_join_approval_via(&exec, group, on)
        .await
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(crate) async fn insert_invite(
    c: &StorageConnection,
    token: &str,
    group: &str,
    created_by: &str,
    expires_at: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::insert_group_invite_via(&exec, token, group, created_by, expires_at)
        .await
        .map_err(PlatformError::from)
        .map(|_| ())
}

pub(crate) async fn invite(c: &StorageConnection, token: &str) -> Result<Option<InviteRecord>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let row = wxlike_relations::group::group_invite_via(&exec, token)
        .await
        .map_err(PlatformError::from)?;
    Ok(row.map(|r| InviteRecord {
        group_id: r.group_id,
        expires_at: r.expires_at,
    }))
}

pub(crate) async fn join_approval(c: &StorageConnection, group: &str) -> Result<i64> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    // 同 `all_muted`：历史非 optional 读取，群不存在补 NotFound。
    wxlike_relations::group::group_join_approval_via(&exec, group)
        .await
        .map_err(PlatformError::from)?
        .ok_or(PlatformError::NotFound)
}

pub(crate) async fn join_requests(
    c: &StorageConnection,
    group: &str,
) -> Result<Vec<JoinRequestRecord>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let rows = wxlike_relations::group::group_join_requests_via(&exec, group)
        .await
        .map_err(PlatformError::from)?;
    Ok(rows
        .into_iter()
        .map(|r| JoinRequestRecord {
            user_id: r.user_id,
            requested_at: r.requested_at,
        })
        .collect())
}

/// 事务内锁定某用户在某群的申请行并返回当前状态（#652 HIGH 6）。
///
/// PG 用 `SELECT ... FOR UPDATE` 锁住 `group_join_requests` 行，使并发的
/// approve/reject/token 入群在同一申请行上串行；SQLite 写事务由进程内
/// Mutex 串行，且不支持 `FOR UPDATE`，退化为普通读取。无申请行返回 `None`。
pub(crate) async fn lock_join_request_status(
    c: &StorageConnection,
    group: &str,
    user: &str,
) -> Result<Option<String>> {
    let sql = match c.dialect() {
        StorageDialect::Postgres => {
            "SELECT status FROM group_join_requests WHERE group_id = ?1 AND user_id = ?2 FOR UPDATE"
        }
        StorageDialect::Sqlite => {
            "SELECT status FROM group_join_requests WHERE group_id = ?1 AND user_id = ?2"
        }
    };
    c.query_row(sql, params![group, user], |r| r.get::<_, String>(0))
        .await
        .optional()
}

/// 条件更新申请状态（CAS）：仅当当前状态等于 `expected` 时翻转为 `next`，
/// 返回受影响行数。调用方在事务内已持申请行锁，正常应为 1；0 表示状态被
/// 并发改动（锁外读/异常路径），调用方必须按错误处理，不得静默当成功。
pub(crate) async fn cas_join_request_status(
    c: &StorageConnection,
    group: &str,
    user: &str,
    expected: &str,
    next: &str,
) -> Result<usize> {
    c.execute(
        "UPDATE group_join_requests SET status = ?1 \
         WHERE group_id = ?2 AND user_id = ?3 AND status = ?4",
        params![next, group, user, expected],
    )
    .await
}

/// 仅在申请行不存在时插入 `pending`（`ON CONFLICT DO NOTHING`），返回受影响
/// 行数。并发 token 入群同时插入时，败者影响 0 行，由调用方回读当前状态分支，
/// 绝不能把已决的 `rejected`/`approved` 覆回 `pending`（#652 HIGH 6）。
pub(crate) async fn insert_join_request_pending_if_absent(
    c: &StorageConnection,
    group: &str,
    user: &str,
    now: i64,
) -> Result<usize> {
    c.execute(
        "INSERT INTO group_join_requests(group_id, user_id, status, requested_at) \
         VALUES(?1, ?2, 'pending', ?3) \
         ON CONFLICT(group_id, user_id) DO NOTHING",
        params![group, user, now],
    )
    .await
}

/// 落一条 @提及（同一消息对同一被提及者幂等，靠主键 ON CONFLICT DO NOTHING）。
pub(crate) async fn insert_group_mention(
    c: &StorageConnection,
    group_id: &str,
    message_id: &str,
    sender_id: &str,
    mentioned_user_id: &str,
    created_at: i64,
) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::insert_group_mention_via(
        &exec,
        group_id,
        message_id,
        sender_id,
        mentioned_user_id,
        created_at,
    )
    .await
    .map_err(PlatformError::from)
}

/// 增量拉取"发给我的 @提及"：`created_at > since_ms`，按时间升序，limit 夹紧。
pub(crate) async fn group_mentions_for_user(
    c: &StorageConnection,
    group_id: &str,
    user_id: &str,
    since_ms: i64,
    limit: i64,
) -> Result<Vec<crate::relations_mount::domain::groups_admin::GroupMention>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let rows = wxlike_relations::group::group_mentions_for_user_via(
        &exec, group_id, user_id, since_ms, limit,
    )
    .await
    .map_err(PlatformError::from)?;
    Ok(rows
        .into_iter()
        .map(
            |r| crate::relations_mount::domain::groups_admin::GroupMention {
                message_id: r.message_id,
                group_id: r.group_id,
                sender_id: r.sender_id,
                created_at: r.created_at,
            },
        )
        .collect())
}

#[cfg(test)]
mod pg_tests {
    use super::{
        all_muted, announcement, cas_join_request_status, delete_member_mute,
        group_mentions_for_user, insert_group_mention, insert_invite,
        insert_join_request_pending_if_absent, invite, join_approval, join_requests,
        lock_join_request_status, mute_until, set_all_muted, set_join_approval,
        upsert_announcement, upsert_member_mute,
    };
    use wxlike_platform::storage::{params, StorageConnection, StorageProfile};
    use wxlike_platform::Db;

    const PREFIX: &str = "pgtest-adm-";

    fn pg_db() -> Option<Db> {
        let url = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db"))
    }

    async fn cleanup(conn: &StorageConnection) {
        for sql in [
            "DELETE FROM group_mentions WHERE group_id LIKE ?1",
            "DELETE FROM group_invites WHERE group_id LIKE ?1",
            "DELETE FROM group_mutes WHERE group_id LIKE ?1",
            "DELETE FROM group_announcement WHERE group_id LIKE ?1",
            "DELETE FROM group_join_requests WHERE group_id LIKE ?1",
            "DELETE FROM group_members WHERE group_id LIKE ?1",
            "DELETE FROM group_meta WHERE group_id LIKE ?1",
            "DELETE FROM groups WHERE id LIKE ?1",
        ] {
            conn.execute(sql, params![format!("{PREFIX}%")])
                .await
                .expect("cleanup groups_admin");
        }
    }

    /// 原生 PG 读写：公告 UPSERT、单人禁言/全员禁言、入群审批开关、
    /// 申请幂等插入 + 事务内 FOR UPDATE 锁与 CAS 状态翻转、邀请 token、@提及幂等。
    #[tokio::test]
    async fn postgres_groups_admin_announcement_mute_approval_invite_requests_mentions() {
        let Some(db) = pg_db() else { return };
        let conn = db.acquire();
        cleanup(&conn).await;

        let g = format!("{PREFIX}g1");
        let u = format!("{PREFIX}u1");
        let u2 = format!("{PREFIX}u2");
        conn.execute(
            "INSERT INTO groups(id, name, owner_uid, created_at) VALUES(?1, ?2, ?3, ?4)",
            params![g, "PG 管理群", &u, 1_i64],
        )
        .await
        .expect("seed group");

        // 公告：首次写入与重复 UPSERT 覆盖。
        upsert_announcement(&conn, &g, "公告", "media-1", "admin", 100)
            .await
            .expect("announce");
        let a = announcement(&conn, &g)
            .await
            .expect("announcement")
            .expect("some");
        assert_eq!(a.text, "公告");
        assert_eq!(a.media_id, "media-1");
        assert_eq!(a.pinned_by, "admin");
        upsert_announcement(&conn, &g, "公告2", "media-2", "admin", 200)
            .await
            .expect("announce2");
        let a2 = announcement(&conn, &g)
            .await
            .expect("announcement2")
            .expect("some");
        assert_eq!(a2.text, "公告2");
        assert_eq!(a2.media_id, "media-2");

        // 单人禁言：UPSERT 写入、读取、删除幂等。
        upsert_member_mute(&conn, &g, &u, 500).await.expect("mute");
        assert_eq!(mute_until(&conn, &g, &u).await.expect("until"), Some(500));
        assert!(delete_member_mute(&conn, &g, &u)
            .await
            .expect("delete mute"));
        assert!(!delete_member_mute(&conn, &g, &u)
            .await
            .expect("delete mute again"));

        // 全员禁言开关落 groups.all_muted。
        assert!(!all_muted(&conn, &g).await.expect("all muted initial"));
        set_all_muted(&conn, &g, true).await.expect("all mute on");
        assert!(all_muted(&conn, &g).await.expect("all muted on"));
        set_all_muted(&conn, &g, false).await.expect("all mute off");
        assert!(!all_muted(&conn, &g).await.expect("all muted off"));

        // 入群审批开关落 groups.approval。
        assert_eq!(join_approval(&conn, &g).await.expect("approval initial"), 0);
        set_join_approval(&conn, &g, true)
            .await
            .expect("approval on");
        assert_eq!(join_approval(&conn, &g).await.expect("approval on"), 1);

        // 申请：幂等插入、pending 列表、事务内锁行 + CAS 翻 approved。
        assert_eq!(
            insert_join_request_pending_if_absent(&conn, &g, &u, 100)
                .await
                .expect("insert req"),
            1
        );
        assert_eq!(
            insert_join_request_pending_if_absent(&conn, &g, &u, 100)
                .await
                .expect("dup req"),
            0
        );
        let reqs = join_requests(&conn, &g).await.expect("requests");
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].user_id, u);
        let g_tx = g.clone();
        let u_tx = u.clone();
        db.with_tx(move |c| async move {
            let status = lock_join_request_status(&c, &g_tx, &u_tx)
                .await?
                .expect("pending row");
            assert_eq!(status, "pending");
            let changed = cas_join_request_status(&c, &g_tx, &u_tx, "pending", "approved").await?;
            assert_eq!(changed, 1);
            Ok(())
        })
        .await
        .expect("tx cas");
        assert!(join_requests(&conn, &g)
            .await
            .expect("requests after approve")
            .is_empty());

        // 邀请 token。
        insert_invite(&conn, "pgtest-adm-tok-1", &g, "admin", 999)
            .await
            .expect("invite");
        let inv = invite(&conn, "pgtest-adm-tok-1")
            .await
            .expect("invite read")
            .expect("some");
        assert_eq!(inv.group_id, g);
        assert_eq!(inv.expires_at, 999);

        // @提及：同消息同被提及者幂等，增量读取。
        assert_eq!(
            insert_group_mention(&conn, &g, "msg-1", "sender", &u2, 100)
                .await
                .expect("mention"),
            1
        );
        assert_eq!(
            insert_group_mention(&conn, &g, "msg-1", "sender", &u2, 100)
                .await
                .expect("dup mention"),
            0
        );
        let mentions = group_mentions_for_user(&conn, &g, &u2, 0, 10)
            .await
            .expect("mentions");
        assert_eq!(mentions.len(), 1);
        assert_eq!(mentions[0].message_id, "msg-1");
        assert_eq!(mentions[0].sender_id, "sender");

        cleanup(&conn).await;
    }
}
