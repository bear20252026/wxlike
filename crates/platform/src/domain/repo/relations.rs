//! **仓储层**（`relations`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::domain::relations::StrangerRequest;
use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

pub(in crate::domain) fn row_request(r: &crate::storage::StorageRow<'_>) -> Result<StrangerRequest> {
    Ok(StrangerRequest {
        id: r.get(0)?,
        from_uid: r.get(1)?,
        to_uid: r.get(2)?,
        text: r.get(3)?,
        status: r.get(4)?,
        created_at: r.get(5)?,
    })
}

pub(in crate::domain) use crate::domain::repo::users::user_exists;

pub(in crate::domain) fn insert_block(
    c: &StorageConnection<'_>,
    user: &str,
    target: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT OR IGNORE INTO blocks(user_id, blocked_id, created_at) VALUES(?1, ?2, ?3)",
        params![user, target, now],
    )?;
    Ok(())
}

pub(in crate::domain) fn delete_block(
    c: &StorageConnection<'_>,
    user: &str,
    target: &str,
) -> Result<usize> {
    c.execute(
        "DELETE FROM blocks WHERE user_id = ?1 AND blocked_id = ?2",
        params![user, target],
    )
}

pub(in crate::domain) fn blocked_ids(c: &StorageConnection<'_>, user: &str) -> Result<Vec<String>> {
    let stmt =
        c.prepare("SELECT blocked_id FROM blocks WHERE user_id = ?1 ORDER BY created_at")?;
    let rows = stmt.query_map(params![user], |r| r.get::<_, String>(0))?;
    rows.collect::<std::result::Result<_, _>>()
}

pub(in crate::domain) fn blocked(c: &StorageConnection<'_>, user: &str, by: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM blocks WHERE user_id = ?1 AND blocked_id = ?2",
        params![by, user],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

/// 同 from→to 已有 pending 则更新文本与时间；其余请求行不动。
pub(in crate::domain) fn upsert_request(
    c: &StorageConnection<'_>,
    id: &str,
    from: &str,
    to: &str,
    text: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO message_requests(id, from_uid, to_uid, text, status, created_at)
         VALUES(?1, ?2, ?3, ?4, 'pending', ?5)
         ON CONFLICT(from_uid, to_uid, status) DO UPDATE SET
           text = excluded.text, created_at = excluded.created_at
         WHERE status = 'pending'",
        params![id, from, to, text, now],
    )?;
    Ok(())
}

pub(in crate::domain) fn requests_in(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Vec<StrangerRequest>> {
    let stmt = c.prepare(
        "SELECT id, from_uid, to_uid, text, status, created_at FROM message_requests
         WHERE to_uid = ?1 AND status = 'pending' ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map(params![user], row_request)?;
    rows.collect::<std::result::Result<_, _>>()
}

pub(in crate::domain) fn requests_out(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Vec<StrangerRequest>> {
    let stmt = c.prepare(
        "SELECT id, from_uid, to_uid, text, status, created_at FROM message_requests
         WHERE from_uid = ?1 ORDER BY created_at DESC LIMIT 50",
    )?;
    let rows = stmt.query_map(params![user], row_request)?;
    rows.collect::<std::result::Result<_, _>>()
}

pub(in crate::domain) fn decide_request(
    c: &StorageConnection<'_>,
    user: &str,
    id: &str,
    status: &str,
) -> Result<usize> {
    c.execute(
        "UPDATE message_requests SET status = ?1
         WHERE id = ?2 AND to_uid = ?3 AND status = 'pending'",
        params![status, id, user],
    )
}

pub(in crate::domain) fn accepted_request(
    c: &StorageConnection<'_>,
    from: &str,
    to: &str,
) -> Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM message_requests
         WHERE from_uid = ?1 AND to_uid = ?2 AND status = 'accepted'",
        params![from, to],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

pub(in crate::domain) fn allow_strangers(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Option<i64>> {
    c.query_row(
        "SELECT allow_strangers FROM user_settings WHERE user_id = ?1",
        params![user],
        |r| r.get(0),
    )
    .optional()
}

pub(in crate::domain) fn set_allow_strangers(
    c: &StorageConnection<'_>,
    user: &str,
    allow: bool,
) -> Result<()> {
    c.execute(
        "INSERT INTO user_settings(user_id, allow_strangers) VALUES(?1, ?2)
         ON CONFLICT(user_id) DO UPDATE SET allow_strangers = excluded.allow_strangers",
        params![user, allow as i64],
    )?;
    Ok(())
}

pub(in crate::domain) fn patch_friend_meta(
    c: &StorageConnection<'_>,
    user: &str,
    friend: &str,
    starred: Option<i64>,
    tags_json: Option<String>,
    group: Option<String>,
) -> Result<usize> {
    c.execute(
        "UPDATE friends SET
           starred = COALESCE(?3, starred),
           tags = COALESCE(?4, tags),
           friend_group = COALESCE(?5, friend_group)
         WHERE user_id = ?1 AND friend_id = ?2",
        params![user, friend, starred, tags_json, group],
    )
}

// ---------------------------------------------------------------------------
// 跨域只读闸门（G02-02）：聊天/搜索读 friends / blocks / group_members 的唯一入口。
// 规则与 `wxlike_relations` 的同名判定逐条一致；放在端口上是为了 PG 也能用。
// ---------------------------------------------------------------------------

/// 任一侧拉黑了吗（不告诉调用方是哪一侧）。
///
/// 规则与 SQL 收敛到 [`wxlike_relations::friend::blocked_either_via`]（经
/// `RelExec` 端口，SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成
/// `StorageSqlExec`，并把关系域错误映射到平台错误，返回值语义不变。
pub(in crate::domain) fn blocked_either(
    c: &StorageConnection<'_>,
    a: &str,
    b: &str,
) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::blocked_either_via(&exec, a, b).map_err(Into::into)
}

/// 是否互为好友：两个方向的行都在才算。
///
/// SQL 与 `COUNT == 2` 谓词收敛到
/// [`wxlike_relations::friend::mutual_friends_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成 `StorageSqlExec`，
/// 并把关系域错误映射到平台错误，SQL 语义与返回值不变。
pub(in crate::domain) fn are_friends(
    c: &StorageConnection<'_>,
    a: &str,
    b: &str,
) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::mutual_friends_via(&exec, a, b).map_err(Into::into)
}

/// 两人共同的、未解散的群 id（按建群时间升序，非成员拿不到任何行）。
pub(in crate::domain) fn shared_group_ids(
    c: &StorageConnection<'_>,
    a: &str,
    b: &str,
) -> Result<Vec<String>> {
    let stmt = c.prepare(
        "SELECT g.id FROM groups g \
         JOIN group_members ma ON ma.group_id = g.id AND ma.user_id = ?1 \
         JOIN group_members mb ON mb.group_id = g.id AND mb.user_id = ?2 \
         LEFT JOIN group_meta m ON m.group_id = g.id \
         WHERE m.dissolved_at IS NULL ORDER BY g.created_at ASC",
    )?;
    let rows = stmt.query_map(params![a, b], |r| r.get::<_, String>(0))?;
    rows.collect::<std::result::Result<_, _>>()
}
