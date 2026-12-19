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
    // 双向拉黑谓词复用 relations 规范片段；audience 白名单、过期/清除、每人最新一条
    // （跨后端 NOT EXISTS 平局打破，不依赖 SQLite 专属 rowid）与反应数/my_reaction 投影
    // 是状态域专属规则，保留在本查询。占位符编号与参数顺序（?1=viewer、?2=now）不变。
    //
    // 好友方向必须与 domain::status::status_visible 的 friends 分支同源：
    // status_visible 调 `are_friends(owner, viewer)`，即 `friends.user_id = 作者`、
    // `friends.friend_id = 查看者`（作者把查看者列为好友）。这里用同一方向的相关
    // EXISTS；不能换成 viewer→owner 的 `friends_of_subquery`——生产接受好友会写双向
    // 行所以两者等价，但单向种子或方向漂移时批量 feed 会与单条详情判定不一致。
    let friend_author_to_viewer = "EXISTS (SELECT 1 FROM friends rel_friend \
         WHERE rel_friend.user_id = s.owner AND rel_friend.friend_id = ?1)";
    // 每人最新一条活跃状态：不存在同作者、同活跃窗口内 `(updated_at, id)` 更大的兄弟行。
    // 用 NOT EXISTS 而非 `MAX(rowid)`：PG `statuses` 无 rowid，且 `(updated_at, id)`
    // 平局打破在 SQLite/PG 上都是确定性的（id 为 TEXT 主键，字典序比较两后端一致）。
    let latest_per_owner = "NOT EXISTS (SELECT 1 FROM statuses s2 \
         WHERE s2.owner = s.owner AND s2.cleared_at IS NULL AND s2.expires_at > ?2 \
           AND (s2.updated_at > s.updated_at \
                OR (s2.updated_at = s.updated_at AND s2.id > s.id)))";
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
                OR (s.audience IN ('public', 'friends')
                    AND {friend_author_to_viewer}
                    AND {blocked}))
           AND {latest_per_owner}
         ORDER BY s.updated_at DESC, s.id DESC",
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

#[cfg(test)]
mod status_feed_tests {
    //! `feed_status_views` 的后端中立回归：audience 白名单 fail-closed、好友方向与
    //! `status_visible` 同源（作者→查看者）、双向拉黑、每人最新一条平局打破。
    //! SQLite 内存库必跑；真实 PG 等价测试见 [`postgres_status_feed_visibility_and_latest`]
    //! （`WXLIKE_TEST_PG_URL` 缺失时直接 return，不用 `#[ignore]`，由 pg_platform_tests.sh
    //! 的 `postgres_` filter 选中执行）。

    use super::feed_status_views;
    use crate::storage::{params, StorageConnection, StorageProfile};
    use crate::Db;

    const NOW: i64 = 1_700_000_000_000;
    const ACTIVE_EXPIRES: i64 = NOW + 86_400_000;

    fn open_sqlite() -> Db {
        Db::open_profile(StorageProfile::Sqlite { path: None }, None).expect("sqlite db")
    }

    fn seed_user(conn: &StorageConnection<'_>, id: &str, name: &str) {
        conn.execute(
            "INSERT INTO users(id, name, pw_salt, pw_hash, pw_rounds, created_at) \
             VALUES(?1, ?2, 'salt', 'hash', 1, ?3)",
            params![id, name, NOW],
        )
        .expect("seed user");
    }

    fn seed_status(
        conn: &StorageConnection<'_>,
        id: &str,
        owner: &str,
        audience: &str,
        updated_at: i64,
        expires_at: i64,
        cleared_at: Option<i64>,
    ) {
        conn.execute(
            "INSERT INTO statuses(id, owner, kind, text, media_id, background_media_id, audience,
                                  version, created_at, updated_at, expires_at, cleared_at)
             VALUES(?1, ?2, 'text', ?3, '', '', ?4, 1, ?5, ?6, ?7, ?8)",
            params![
                id,
                owner,
                format!("text-{id}"),
                audience,
                updated_at,
                updated_at,
                expires_at,
                cleared_at
            ],
        )
        .expect("seed status");
    }

    fn seed_friend(conn: &StorageConnection<'_>, user_id: &str, friend_id: &str) {
        conn.execute(
            "INSERT INTO friends(user_id, friend_id, remark, source, starred, created_at) \
             VALUES(?1, ?2, '', '', 0, ?3)",
            params![user_id, friend_id, NOW],
        )
        .expect("seed friend");
    }

    fn seed_block(conn: &StorageConnection<'_>, user_id: &str, blocked_id: &str) {
        conn.execute(
            "INSERT INTO blocks(user_id, blocked_id, created_at) VALUES(?1, ?2, ?3)",
            params![user_id, blocked_id, NOW],
        )
        .expect("seed block");
    }

    fn feed_ids(conn: &StorageConnection<'_>, viewer: &str) -> Vec<String> {
        let mut ids: Vec<String> = feed_status_views(conn, viewer, NOW)
            .expect("feed")
            .into_iter()
            .map(|v| v.id)
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn feed_audience_whitelist_fails_closed_and_self_sees_own_private() {
        let db = open_sqlite();
        let conn = db.acquire();
        for (id, name) in [
            ("u-bob", "bob"),
            ("u-alice", "alice"),
            ("u-carol", "carol"),
            ("u-dave", "dave"),
        ] {
            seed_user(&conn, id, name);
        }
        // 三个作者都把 bob 列为好友（作者→查看者方向）。
        seed_friend(&conn, "u-alice", "u-bob");
        seed_friend(&conn, "u-carol", "u-bob");
        seed_friend(&conn, "u-dave", "u-bob");
        // private 与未知 audience 必须 fail-closed；friends 合法可见。
        seed_status(&conn, "s-alice-priv", "u-alice", "private", NOW - 3_000, ACTIVE_EXPIRES, None);
        seed_status(&conn, "s-carol-unknown", "u-carol", "weird", NOW - 2_000, ACTIVE_EXPIRES, None);
        seed_status(&conn, "s-dave-friends", "u-dave", "friends", NOW - 1_000, ACTIVE_EXPIRES, None);
        // bob 自己的 private 状态：本人分支无视 audience，必须可见。
        seed_status(&conn, "s-bob-priv", "u-bob", "private", NOW - 500, ACTIVE_EXPIRES, None);

        assert_eq!(
            feed_ids(&conn, "u-bob"),
            vec!["s-bob-priv".to_string(), "s-dave-friends".to_string()],
            "private/未知 audience 对好友不可见；本人可见自己的 private"
        );
    }

    #[test]
    fn feed_friend_direction_matches_status_visible_author_to_viewer() {
        let db = open_sqlite();
        let conn = db.acquire();
        seed_user(&conn, "u-bob", "bob");
        seed_user(&conn, "u-alice", "alice");
        seed_status(&conn, "s-alice", "u-alice", "friends", NOW - 1_000, ACTIVE_EXPIRES, None);

        // 仅作者→查看者方向（alice 把 bob 列为好友）：与 status_visible 的
        // are_friends(owner=alice, viewer=bob) 一致，feed 可见。
        seed_friend(&conn, "u-alice", "u-bob");
        assert_eq!(feed_ids(&conn, "u-bob"), vec!["s-alice".to_string()]);

        // 反向只有 viewer→author 行（bob 把 alice 列为好友）：status_visible 判 false，
        // feed 也必须不可见，批量与单条同源。
        conn.execute("DELETE FROM friends", params![]).expect("clear friends");
        seed_friend(&conn, "u-bob", "u-alice");
        assert!(
            feed_ids(&conn, "u-bob").is_empty(),
            "viewer→owner 单向行不得放行作者 friends 受众"
        );
    }

    #[test]
    fn feed_block_is_bidirectional() {
        let db = open_sqlite();
        let conn = db.acquire();
        seed_user(&conn, "u-bob", "bob");
        seed_user(&conn, "u-alice", "alice");
        seed_friend(&conn, "u-alice", "u-bob");
        seed_status(&conn, "s-alice", "u-alice", "friends", NOW - 1_000, ACTIVE_EXPIRES, None);
        assert_eq!(feed_ids(&conn, "u-bob"), vec!["s-alice".to_string()]);

        // 查看者拉黑作者：不可见。
        seed_block(&conn, "u-bob", "u-alice");
        assert!(feed_ids(&conn, "u-bob").is_empty());
        conn.execute("DELETE FROM blocks", params![]).expect("clear blocks");

        // 作者拉黑查看者（反向）：同样不可见。
        seed_block(&conn, "u-alice", "u-bob");
        assert!(feed_ids(&conn, "u-bob").is_empty());
        conn.execute("DELETE FROM blocks", params![]).expect("clear blocks");

        // 解除后恢复。
        assert_eq!(feed_ids(&conn, "u-bob"), vec!["s-alice".to_string()]);
    }

    #[test]
    fn feed_latest_per_owner_uses_deterministic_tie_break_and_ignores_inactive() {
        let db = open_sqlite();
        let conn = db.acquire();
        seed_user(&conn, "u-bob", "bob");
        seed_user(&conn, "u-alice", "alice");
        seed_friend(&conn, "u-alice", "u-bob");

        // 同 updated_at 平局：id 字典序更大者胜出（确定性，不依赖 rowid）。
        seed_status(&conn, "a000000000000001", "u-alice", "friends", NOW - 1_000, ACTIVE_EXPIRES, None);
        seed_status(&conn, "a000000000000002", "u-alice", "friends", NOW - 1_000, ACTIVE_EXPIRES, None);
        assert_eq!(feed_ids(&conn, "u-bob"), vec!["a000000000000002".to_string()]);

        // 更新的一条胜出。
        seed_status(&conn, "a000000000000003", "u-alice", "friends", NOW - 500, ACTIVE_EXPIRES, None);
        assert_eq!(feed_ids(&conn, "u-bob"), vec!["a000000000000003".to_string()]);

        // 过期/已清除的兄弟行不参与"最新一条"竞争：旧活跃行仍应出现。
        seed_status(
            &conn,
            "a000000000000004",
            "u-alice",
            "friends",
            NOW - 9_000,
            NOW - 1,
            None,
        );
        seed_status(
            &conn,
            "a000000000000005",
            "u-alice",
            "friends",
            NOW - 8_000,
            ACTIVE_EXPIRES,
            Some(NOW - 100),
        );
        assert_eq!(feed_ids(&conn, "u-bob"), vec!["a000000000000003".to_string()]);
    }

    #[test]
    fn postgres_status_feed_visibility_and_latest_per_owner() {
        // 真实 PG 等价测试：无 WXLIKE_TEST_PG_URL 时静默 return（CI pg-integration job
        // 要求至少一个 postgres_ 测试真正连库，见 pg_platform_tests.sh）。
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let db = Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db");
        let conn = db.acquire();
        let cleanup = |c: &StorageConnection<'_>| {
            for sql in [
                "DELETE FROM status_reactions WHERE status_id LIKE 'pgstatus-%'",
                "DELETE FROM statuses WHERE id LIKE 'pgstatus-%'",
                "DELETE FROM friends WHERE user_id LIKE 'pgstatus-%' OR friend_id LIKE 'pgstatus-%'",
                "DELETE FROM blocks WHERE user_id LIKE 'pgstatus-%' OR blocked_id LIKE 'pgstatus-%'",
                "DELETE FROM users WHERE id LIKE 'pgstatus-%'",
            ] {
                c.execute(sql, params![]).expect("pg cleanup");
            }
        };
        cleanup(&conn);

        seed_user(&conn, "pgstatus-bob", "pg-bob");
        seed_user(&conn, "pgstatus-alice", "pg-alice");
        seed_user(&conn, "pgstatus-carol", "pg-carol");
        seed_user(&conn, "pgstatus-dave", "pg-dave");
        // 作者→查看者方向好友行。
        seed_friend(&conn, "pgstatus-alice", "pgstatus-bob");
        seed_friend(&conn, "pgstatus-carol", "pgstatus-bob");
        seed_friend(&conn, "pgstatus-dave", "pgstatus-bob");
        // alice 最新一条是 private（旧 friends 条被"每人最新"压掉）：必须整体不可见。
        seed_status(&conn, "pgstatus-a-old-friends", "pgstatus-alice", "friends", NOW - 3_000, ACTIVE_EXPIRES, None);
        seed_status(&conn, "pgstatus-a-priv", "pgstatus-alice", "private", NOW - 100, ACTIVE_EXPIRES, None);
        // carol 最新一条是未知 audience：fail-closed 排除。
        seed_status(&conn, "pgstatus-c-unknown", "pgstatus-carol", "bogus", NOW - 100, ACTIVE_EXPIRES, None);
        // dave 同 updated_at 平局两条，验证 PG 上 NOT EXISTS + id 平局打破可跑。
        seed_status(&conn, "pgstatus-d-tie1", "pgstatus-dave", "friends", NOW - 500, ACTIVE_EXPIRES, None);
        seed_status(&conn, "pgstatus-d-tie2", "pgstatus-dave", "friends", NOW - 500, ACTIVE_EXPIRES, None);

        let ids = feed_ids(&conn, "pgstatus-bob");
        assert_eq!(
            ids,
            vec!["pgstatus-d-tie2".to_string()],
            "PG feed 只留 dave 最新平局条；alice private / carol 未知 audience 被排除: {ids:?}"
        );

        // 双向拉黑在 PG 上同样生效：拉黑唯一可见作者 dave 后 feed 为空。
        seed_block(&conn, "pgstatus-bob", "pgstatus-dave");
        assert!(feed_ids(&conn, "pgstatus-bob").is_empty());
        cleanup(&conn);
    }
}
