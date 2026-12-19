//! **仓储层**（`status`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::{PlatformError, Result};
use crate::storage::{params, OptionalExt as _, StorageConnection, StorageRow};

use crate::domain::status::{
    BackgroundDraft, StatusInsert, StatusRow, StatusView, COL_STATUS_EXPIRES_AT,
    COL_STATUS_REACTIONS,
};

/// 好友 id 集合（状态变更事件的收件人）。
pub(in crate::domain) fn friend_ids_for(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Vec<String>> {
    let stmt = c.prepare("SELECT friend_id FROM friends WHERE user_id = ?1")?;
    let it = stmt.query_map(params![user], |r| r.get::<_, String>(0))?;
    it.collect::<std::result::Result<Vec<_>, _>>()
}

/// 背景草稿被消费后清行，避免留下“未使用”的引用。
pub(in crate::domain) fn delete_background_draft(
    c: &StorageConnection<'_>,
    owner: &str,
    media_id: &str,
) -> Result<usize> {
    c.execute(
        "DELETE FROM status_background_drafts WHERE owner = ?1 AND media_id = ?2",
        params![owner, media_id],
    )
}

/// 单条状态软清除；影响行数由 domain 判断是否 NotFound。
pub(in crate::domain) fn mark_cleared(
    c: &StorageConnection<'_>,
    id: &str,
    owner: &str,
    now: i64,
) -> Result<usize> {
    c.execute(
        "UPDATE statuses SET cleared_at = ?1, updated_at = ?1
         WHERE id = ?2 AND owner = ?3 AND cleared_at IS NULL",
        params![now, id, owner],
    )
}

/// 好友 + 自己的可见状态聚合 feed；每人只留最新一条活跃状态，排序在 SQL 侧。
///
/// 一次查询完成旧实现的全部往返：候选筛选（未清除/未过期、本人或好友且
/// 非 private、双向未拉黑、每人最新一条）+ 行投影（作者名、点赞总数、当前
/// 查看者是否已赞）。筛选谓词与旧 `visible_status_ids` 逐字一致，避免先查 id
/// 再逐条 `status_visible`/`status_row` 的 2N+1 次库访问。单条详情/点赞等
/// 端点仍走 domain 的 `status_visible`，两条路径的可见性规则同源，由
/// `tests/g05_content/status_scopes.rs` 的批量/单条对照测试锁定。
pub(in crate::domain) fn feed_status_views(
    c: &StorageConnection<'_>,
    viewer: &str,
    now: i64,
) -> Result<Vec<StatusView>> {
    // 好友集合与双向拉黑谓词复用 relations 规范片段；audience<>'private'、过期/清除、
    // 每人最新一条（MAX(rowid)）与反应数/my_reaction 投影是状态域专属规则，保留在本查询。
    // 占位符编号与参数顺序（?1=viewer、?2=now）不变。
    let sql = format!(
        "SELECT s.id, s.owner, u.name, s.kind, s.text, s.media_id, s.background_media_id,
                s.audience, s.version, s.created_at, s.updated_at, s.expires_at,
                (SELECT COUNT(*) FROM status_reactions r WHERE r.status_id = s.id),
                (SELECT COUNT(*) FROM status_reactions r
                 WHERE r.status_id = s.id AND r.user_id = ?1)
         FROM statuses s
         JOIN users u ON u.id = s.owner
         WHERE s.cleared_at IS NULL AND s.expires_at > ?2
           AND (s.owner = ?1
                OR (s.owner IN {friends_subquery}
                    AND s.audience <> 'private'
                    AND {blocked}))
           AND s.rowid = (SELECT MAX(s2.rowid) FROM statuses s2
                          WHERE s2.owner = s.owner AND s2.cleared_at IS NULL
                            AND s2.expires_at > ?2)
         ORDER BY s.updated_at DESC",
        friends_subquery = wxlike_relations::visibility::friends_of_subquery("?1"),
        blocked = wxlike_relations::visibility::blocked_either_not_exists("?1", "s.owner"),
    );
    let stmt = c.prepare(&sql)?;
    let it = stmt.query_map(params![viewer, now], |r: &StorageRow<'_>| {
        feed_status_view_from_row(r, now)
    })?;
    it.collect::<std::result::Result<Vec<_>, _>>()
}

/// 把 [`feed_status_views`] 的一行（列序与 SELECT 一致）投影成 [`StatusView`]。
///
/// 单独拆出，避免单函数的 `?` 决策点堆积到认知热点阈值以上。
fn feed_status_view_from_row(r: &StorageRow<'_>, now: i64) -> Result<StatusView> {
    let expires_at: i64 = r.get(11)?;
    let reactions: i64 = r.get(12)?;
    let my_reaction: i64 = r.get(13)?;
    Ok(StatusView {
        id: r.get(0)?,
        owner: r.get(1)?,
        owner_name: r.get(2)?,
        kind: r.get(3)?,
        text: r.get(4)?,
        media_id: r.get(5)?,
        background_media_id: r.get(6)?,
        audience: r.get(7)?,
        version: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
        expires_at,
        seconds_left: ((expires_at - now).max(0)) / 1000,
        reactions,
        my_reaction: my_reaction > 0,
    })
}

/// `status_visible` 的判定原料；可见性规则本身留在 domain。
pub(in crate::domain) struct StatusMetaRow {
    pub(crate) owner: String,
    pub(crate) audience: String,
    pub(crate) expires_at: i64,
    pub(crate) cleared_at: Option<i64>,
}

pub(in crate::domain) fn status_meta(
    c: &StorageConnection<'_>,
    id: &str,
) -> Result<Option<StatusMetaRow>> {
    c.query_row(
        "SELECT owner, audience, expires_at, cleared_at FROM statuses WHERE id = ?1",
        params![id],
        |r| {
            Ok(StatusMetaRow {
                owner: r.get(0)?,
                audience: r.get(1)?,
                expires_at: r.get(2)?,
                cleared_at: r.get(3)?,
            })
        },
    )
    .optional()
}

/// 点赞/取消赞：先删后插，返回当前是否已点。
pub(in crate::domain) fn toggle_reaction(
    c: &StorageConnection<'_>,
    id: &str,
    user: &str,
    now: i64,
) -> Result<bool> {
    let removed = c.execute(
        "DELETE FROM status_reactions WHERE status_id = ?1 AND user_id = ?2",
        params![id, user],
    )?;
    if removed > 0 {
        return Ok(false);
    }
    c.execute(
        "INSERT INTO status_reactions(status_id, user_id, created_at) VALUES(?1, ?2, ?3)",
        params![id, user, now],
    )?;
    Ok(true)
}

pub(in crate::domain) fn status_owner(
    c: &StorageConnection<'_>,
    id: &str,
) -> Result<Option<String>> {
    c.query_row(
        "SELECT owner FROM statuses WHERE id = ?1",
        params![id],
        |r| r.get(0),
    )
    .optional()
}

pub(in crate::domain) fn reaction_count(c: &StorageConnection<'_>, id: &str) -> Result<i64> {
    c.query_row(
        "SELECT COUNT(*) FROM status_reactions WHERE status_id = ?1",
        params![id],
        |r| r.get(0),
    )
}

pub(in crate::domain) fn upsert_background_draft(
    c: &StorageConnection<'_>,
    owner: &str,
    media_id: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO status_background_drafts(owner, media_id, updated_at)
         VALUES(?1, ?2, ?3)
         ON CONFLICT(owner) DO UPDATE SET media_id = excluded.media_id,
                                          updated_at = excluded.updated_at",
        params![owner, media_id, now],
    )?;
    Ok(())
}

pub(in crate::domain) fn background_draft(
    c: &StorageConnection<'_>,
    owner: &str,
) -> Result<Option<BackgroundDraft>> {
    c.query_row(
        "SELECT owner, media_id, updated_at FROM status_background_drafts WHERE owner = ?1",
        params![owner],
        |r| {
            Ok(BackgroundDraft {
                owner: r.get(0)?,
                media_id: r.get(1)?,
                updated_at: r.get(2)?,
            })
        },
    )
    .optional()
}

pub(in crate::domain) fn delete_background(c: &StorageConnection<'_>, owner: &str) -> Result<()> {
    c.execute(
        "DELETE FROM status_background_drafts WHERE owner = ?1",
        params![owner],
    )?;
    Ok(())
}

/// 到期候选（id, owner）；清除与审计由 domain 在同一事务里推进。
pub(in crate::domain) fn expired_statuses(
    c: &StorageConnection<'_>,
    now: i64,
) -> Result<Vec<(String, String)>> {
    let stmt = c.prepare(
        "SELECT id, owner FROM statuses
         WHERE cleared_at IS NULL AND expires_at <= ?1",
    )?;
    let rows = stmt
        .query_map(params![now], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(in crate::domain) fn mark_expired(c: &StorageConnection<'_>, id: &str, now: i64) -> Result<()> {
    c.execute(
        "UPDATE statuses SET cleared_at = ?1 WHERE id = ?2 AND cleared_at IS NULL",
        params![now, id],
    )?;
    Ok(())
}

/// 事务内写状态行 + 内容索引 + 媒体引用（删状态/到期清扫用同一索引约定）。
pub(in crate::domain) fn insert_status_indexed(
    tx: &StorageConnection<'_>,
    s: StatusInsert<'_>,
) -> Result<()> {
    tx.execute(
        "INSERT INTO statuses(id, owner, kind, text, media_id, background_media_id, audience,
                              version, created_at, updated_at, expires_at, cleared_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?8, ?9, NULL)",
        params![
            s.id,
            s.owner,
            s.kind,
            s.text,
            s.media_id,
            s.background,
            s.audience,
            s.now,
            s.expires_at
        ],
    )?;
    crate::domain::repo::content_index::upsert(
        tx,
        &crate::domain::content_index::IndexDoc {
            doc_id: s.id,
            kind: "status",
            owner: s.owner,
            audience: s.audience,
            group_name: "",
            title: "",
            body: s.text,
        },
        s.now,
    )?;
    let mut refs = Vec::new();
    if !s.media_id.is_empty() {
        refs.push(s.media_id.to_string());
    }
    if !s.background.is_empty() {
        refs.push(s.background.to_string());
    }
    crate::domain::repo::content_index::add_media_refs(tx, &refs, "status", s.id, s.owner, s.now)?;
    Ok(())
}

pub(in crate::domain) fn clear_owner(
    conn: &StorageConnection<'_>,
    owner: &str,
    now: i64,
) -> Result<usize> {
    let ids: Vec<String> = {
        let stmt =
            conn.prepare("SELECT id FROM statuses WHERE owner = ?1 AND cleared_at IS NULL")?;
        let it = stmt.query_map(params![owner], |r| r.get::<_, String>(0))?;
        it.collect::<std::result::Result<Vec<_>, _>>()?
    };
    for id in &ids {
        conn.execute(
            "UPDATE statuses SET cleared_at = ?1, updated_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        crate::domain::repo::content_index::remove(conn, id)?;
        crate::domain::repo::content_index::remove_media_refs(conn, "status", id)?;
        crate::domain::repo::favorites::revoke_source(conn, "status", id)?;
    }
    Ok(ids.len())
}

pub(in crate::domain) fn check_media(
    c: &StorageConnection<'_>,
    owner: &str,
    media_id: &str,
    kind: &str,
) -> Result<()> {
    let row: Option<(String, String)> = c
        .query_row(
            "SELECT uploader, content_type FROM media WHERE id = ?1",
            params![media_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((uploader, content_type)) = row else {
        return Err(PlatformError::BadInput("unknown media id"));
    };
    if uploader != owner {
        return Err(PlatformError::Forbidden);
    }
    match kind {
        "image" => {
            if !content_type.starts_with("image/") {
                return Err(PlatformError::BadInput("background must be an image"));
            }
        }
        "video" => {
            let state: Option<String> = c
                .query_row(
                    "SELECT state FROM video_refs WHERE video_id = ?1",
                    params![media_id],
                    |r| r.get(0),
                )
                .optional()?;
            if state.as_deref() != Some("succeeded") {
                return Err(PlatformError::BadInput("status video is not playable"));
            }
        }
        _ => return Err(PlatformError::BadInput("unknown status kind")),
    }
    Ok(())
}

pub(in crate::domain) fn status_row(
    c: &StorageConnection<'_>,
    viewer: &str,
    id: &str,
) -> Result<Option<StatusView>> {
    let now = wxlike_core::types::now_ms() as i64;
    let row: Option<StatusRow> = c
        .query_row(
            "SELECT s.id, s.owner, u.name, s.kind, s.text, s.media_id, s.background_media_id,
                    s.audience, s.version, s.created_at, s.updated_at, s.expires_at,
                    (SELECT COUNT(*) FROM status_reactions r WHERE r.status_id = s.id)
             FROM statuses s JOIN users u ON u.id = s.owner
             WHERE s.id = ?1",
            params![id],
            |r| {
                Ok(StatusRow {
                    id: r.get(0)?,
                    owner: r.get(1)?,
                    owner_name: r.get(2)?,
                    kind: r.get(3)?,
                    text: r.get(4)?,
                    media_id: r.get(5)?,
                    background_media_id: r.get(6)?,
                    audience: r.get(7)?,
                    version: r.get(8)?,
                    created_at: r.get(9)?,
                    updated_at: r.get(10)?,
                    expires_at: r.get(COL_STATUS_EXPIRES_AT)?,
                    reactions: r.get(COL_STATUS_REACTIONS)?,
                })
            },
        )
        .optional()?;
    let Some(row) = row else {
        return Ok(None);
    };
    let my_reaction: i64 = c.query_row(
        "SELECT COUNT(*) FROM status_reactions WHERE status_id = ?1 AND user_id = ?2",
        params![row.id, viewer],
        |r| r.get(0),
    )?;
    Ok(Some(StatusView {
        id: row.id,
        owner: row.owner,
        owner_name: row.owner_name,
        kind: row.kind,
        text: row.text,
        media_id: row.media_id,
        background_media_id: row.background_media_id,
        audience: row.audience,
        version: row.version,
        created_at: row.created_at,
        updated_at: row.updated_at,
        expires_at: row.expires_at,
        seconds_left: ((row.expires_at - now).max(0)) / 1000,
        reactions: row.reactions,
        my_reaction: my_reaction > 0,
    }))
}
