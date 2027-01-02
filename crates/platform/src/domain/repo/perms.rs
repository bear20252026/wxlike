//! **仓储层**（`perms`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, StorageConnection};

pub(in crate::domain) async fn rename_channel(
    c: &StorageConnection,
    channel: &str,
    name: &str,
) -> Result<()> {
    c.execute(
        "UPDATE channels SET name = ?1 WHERE id = ?2",
        params![name, channel],
    ).await?;
    Ok(())
}

pub(in crate::domain) async fn set_channel_kind(
    c: &StorageConnection,
    channel: &str,
    kind: &str,
) -> Result<()> {
    c.execute(
        "UPDATE channels SET kind = ?1 WHERE id = ?2",
        params![kind, channel],
    ).await?;
    Ok(())
}

pub(in crate::domain) async fn delete_channel_row(
    c: &StorageConnection,
    channel: &str,
) -> Result<()> {
    c.execute("DELETE FROM channels WHERE id = ?1", params![channel]).await?;
    Ok(())
}

pub(in crate::domain) async fn set_member_role_row(
    c: &StorageConnection,
    community: &str,
    target: &str,
    role: i64,
) -> Result<()> {
    c.execute(
        "UPDATE community_members SET role = ?1 WHERE community_id = ?2 AND user_id = ?3",
        params![role, community, target],
    ).await?;
    Ok(())
}

pub(in crate::domain) async fn remove_member(
    c: &StorageConnection,
    community: &str,
    target: &str,
) -> Result<()> {
    c.execute(
        "DELETE FROM community_members WHERE community_id = ?1 AND user_id = ?2",
        params![community, target],
    ).await?;
    Ok(())
}

/// 踢人时清理该用户在本社区**所有频道**的频道角色覆盖行。
///
/// `channel_role` 只外键到 `channels`/`users`，不随 `community_members`
/// 删除级联；不显式清掉，被踢者残留的覆盖行就会在 `effective_channel_role`
/// 里继续授权（#654 CRITICAL 1）。子查询限定本社区，避免误删其它社区的同名覆盖。
pub(in crate::domain) async fn delete_channel_roles_for_member(
    c: &StorageConnection,
    community: &str,
    user: &str,
) -> Result<usize> {
    c.execute(
        "DELETE FROM channel_role
          WHERE user_id = ?1
            AND channel_id IN (SELECT id FROM channels WHERE community_id = ?2)",
        params![user, community],
    ).await
}

/// 踢人时清理该用户在本社区**所有话题**的订阅行。
/// `thread_subs` 只外键到 `threads`，不随 `community_members` 删除级联。
pub(in crate::domain) async fn delete_thread_subs_for_member(
    c: &StorageConnection,
    community: &str,
    user: &str,
) -> Result<usize> {
    c.execute(
        "DELETE FROM thread_subs
          WHERE user_id = ?1
            AND thread_id IN (
                SELECT t.id FROM threads t
                JOIN channels ch ON ch.id = t.channel_id
                WHERE ch.community_id = ?2
            )",
        params![user, community],
    ).await
}
