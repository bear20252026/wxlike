//! **仓储层**（`groups`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。
//!
//! 业务规则（谁能建群、谁能移除谁、成员上限、解散语义）留在
//! [`crate::domain::groups`]；本文件只负责语句、事务边界外的读写与行映射。

use crate::domain::groups::{GroupSummary, MemberRow};
use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

/// 读一条幂等回执：`(response_json, request_hash)`。
/// 复合主键 `(user_id, key)` 让不同用户的同键互不干扰（S-04）。
pub(in crate::domain) fn idempotent_response(
    conn: &StorageConnection<'_>,
    user_id: &str,
    key: &str,
) -> Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT response, request_hash FROM idempotency WHERE user_id = ?1 AND key = ?2",
        params![user_id, key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

pub(in crate::domain) fn remember_idempotent(
    conn: &StorageConnection<'_>,
    user_id: &str,
    key: &str,
    request_hash: &str,
    response_json: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO idempotency(user_id, key, request_hash, response, created_at) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(user_id, key) DO NOTHING",
        params![user_id, key, request_hash, response_json, now],
    )?;
    Ok(())
}

pub(in crate::domain) fn member_ids(
    conn: &StorageConnection<'_>,
    group_id: &str,
) -> Result<Vec<String>> {
    let stmt =
        conn.prepare("SELECT user_id FROM group_members WHERE group_id = ?1 ORDER BY joined_at")?;
    let rows = stmt
        .query_map(params![group_id], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(in crate::domain) use crate::domain::repo::users::user_exists;

/// 插入群主表行。SQL 收敛到
/// [`wxlike_relations::group::insert_group_row_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；建群幂等与 `with_tx` 边界仍在平台域层。
pub(in crate::domain) fn insert_group(
    conn: &StorageConnection<'_>,
    id: &str,
    name: &str,
    owner: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    wxlike_relations::group::insert_group_row_via(&exec, id, name, owner, now)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

/// 幂等加入群成员（`ON CONFLICT(group_id, user_id) DO NOTHING`，重复加入 0 行）。
///
/// SQL 收敛到 [`wxlike_relations::group::insert_group_member_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只做 `StorageSqlExec` 适配与错误映射，
/// 权限、成员上限与事务边界仍在平台域层（建群 `with_tx`、加人循环）。
pub(in crate::domain) fn insert_member(
    conn: &StorageConnection<'_>,
    group_id: &str,
    user_id: &str,
    role: &str,
    now: i64,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    wxlike_relations::group::insert_group_member_via(&exec, group_id, user_id, role, now)
        .map_err(Into::into)
}

pub(in crate::domain) fn group_header(
    conn: &StorageConnection<'_>,
    group_id: &str,
) -> Result<Option<(String, String, String, i64)>> {
    conn.query_row(
        "SELECT id, name, owner_uid, created_at FROM groups WHERE id = ?1",
        params![group_id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
            ))
        },
    )
    .optional()
}

pub(in crate::domain) fn group_exists(
    conn: &StorageConnection<'_>,
    group_id: &str,
) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM groups WHERE id = ?1",
            params![group_id],
            |_| Ok(1i64),
        )
        .optional()?
        .is_some())
}

/// 群成员名单的当前 DB 版本（`groups.members_version`）。群不存在返回 `None`。
///
/// 版本由 `group_members` 上的 INSERT/DELETE 触发器原子自增（见
/// `storage::migrate::migrate_group_members_version`）；进程内缓存据此做跨节点
/// 失效校验，而不是靠 TTL 猜测。
pub(in crate::domain) fn group_members_version(
    conn: &StorageConnection<'_>,
    group_id: &str,
) -> Result<Option<i64>> {
    conn.query_row(
        "SELECT members_version FROM groups WHERE id = ?1",
        params![group_id],
        |r| r.get::<_, i64>(0),
    )
    .optional()
}

pub(in crate::domain) fn role_of(
    conn: &StorageConnection<'_>,
    group_id: &str,
    user_id: &str,
) -> Result<Option<String>> {
    conn.query_row(
        "SELECT role FROM group_members WHERE group_id = ?1 AND user_id = ?2",
        params![group_id, user_id],
        |r| r.get::<_, String>(0),
    )
    .optional()
}

pub(in crate::domain) fn members(
    conn: &StorageConnection<'_>,
    group_id: &str,
) -> Result<Vec<MemberRow>> {
    let stmt = conn.prepare(
        "SELECT user_id, role, my_remark, joined_at FROM group_members WHERE group_id = ?1 ORDER BY joined_at, user_id",
    )?;
    let rows = stmt.query_map(params![group_id], map_member)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

/// 成员分页 SQL：`after_cursor` 表示是否带键集游标，`unlimited` 表示不限量
/// （省略 LIMIT 子句，PG 不接受 `LIMIT -1`，#635 P1-3）。
fn members_page_sql(after_cursor: bool, unlimited: bool) -> &'static str {
    match (after_cursor, unlimited) {
        (true, true) => {
            "SELECT user_id, role, my_remark, joined_at FROM group_members \
             WHERE group_id = ?1 AND (joined_at > ?2 OR (joined_at = ?2 AND user_id > ?3)) \
             ORDER BY joined_at, user_id"
        }
        (true, false) => {
            "SELECT user_id, role, my_remark, joined_at FROM group_members \
             WHERE group_id = ?1 AND (joined_at > ?2 OR (joined_at = ?2 AND user_id > ?3)) \
             ORDER BY joined_at, user_id LIMIT ?4"
        }
        (false, true) => {
            "SELECT user_id, role, my_remark, joined_at FROM group_members \
             WHERE group_id = ?1 ORDER BY joined_at, user_id"
        }
        (false, false) => {
            "SELECT user_id, role, my_remark, joined_at FROM group_members \
             WHERE group_id = ?1 ORDER BY joined_at, user_id LIMIT ?2"
        }
    }
}

pub(in crate::domain) fn members_page(
    conn: &StorageConnection<'_>,
    group_id: &str,
    after_user: Option<&str>,
    limit: i64,
) -> Result<Vec<MemberRow>> {
    // SQLite 允许 `LIMIT -1` 表示不限量，但 PG 直接拒绝负数 LIMIT（#635 P1-3）。
    // 负数（core 层 None 映射的 -1 哨兵）改为省略 LIMIT 子句，双后端语义一致；
    // `limit = 0` 仍走 `LIMIT 0` 返回空页。
    let unlimited = limit < 0;
    let rows = match after_user.filter(|u| !u.is_empty()) {
        Some(after) => {
            let joined: Option<i64> = conn
                .query_row(
                    "SELECT joined_at FROM group_members WHERE group_id = ?1 AND user_id = ?2",
                    params![group_id, after],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(joined) = joined else {
                return Ok(Vec::new());
            };
            let stmt = conn.prepare(members_page_sql(true, unlimited))?;
            let mapped = if unlimited {
                stmt.query_map(params![group_id, joined, after], map_member)?
            } else {
                stmt.query_map(params![group_id, joined, after, limit], map_member)?
            };
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        }
        None => {
            let stmt = conn.prepare(members_page_sql(false, unlimited))?;
            let mapped = if unlimited {
                stmt.query_map(params![group_id], map_member)?
            } else {
                stmt.query_map(params![group_id, limit], map_member)?
            };
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        }
    };
    Ok(rows)
}

fn map_member(r: &crate::storage::StorageRow<'_>) -> Result<MemberRow> {
    Ok(MemberRow {
        user_id: r.get(0)?,
        role: r.get(1)?,
        my_remark: r.get(2)?,
        joined_at: r.get(3)?,
    })
}

pub(in crate::domain) fn summary(
    conn: &StorageConnection<'_>,
    me: &str,
) -> Result<Vec<GroupSummary>> {
    let stmt = conn.prepare(
        "SELECT g.id, g.name, g.owner_uid, m.role, (SELECT COUNT(*) FROM group_members gm WHERE gm.group_id = g.id) FROM groups g JOIN group_members m ON m.group_id = g.id WHERE m.user_id = ?1 ORDER BY g.created_at DESC",
    )?;
    let rows = stmt.query_map(params![me], |r| {
        Ok(GroupSummary {
            id: r.get(0)?,
            name: r.get(1)?,
            owner_uid: r.get(2)?,
            my_role: r.get(3)?,
            member_count: r.get(4)?,
        })
    })?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

pub(in crate::domain) fn member_count(conn: &StorageConnection<'_>, group_id: &str) -> Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM group_members WHERE group_id = ?1",
        params![group_id],
        |r| r.get(0),
    )
}

pub(in crate::domain) fn has_member(
    conn: &StorageConnection<'_>,
    group_id: &str,
    user_id: &str,
) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM group_members WHERE group_id = ?1 AND user_id = ?2",
            params![group_id, user_id],
            |_| Ok(1i64),
        )
        .optional()?
        .is_some())
}

/// 按群 + 用户方向删除成员行，返回受影响行数（非成员为 0；平台踢人/退群在
/// 调用前已做成员与权限校验，故这里不把 0 行转成错误）。
///
/// SQL 收敛到 [`wxlike_relations::group::delete_group_member_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只做 `StorageSqlExec` 适配与错误映射，
/// 编排仍在平台域层。
pub(in crate::domain) fn delete_member(
    conn: &StorageConnection<'_>,
    group_id: &str,
    user_id: &str,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    wxlike_relations::group::delete_group_member_via(&exec, group_id, user_id).map_err(Into::into)
}

/// 成员个人群备注 UPDATE，返回受影响行数（调用方 `ensure_updated`）。
/// SQL 收敛到 [`wxlike_relations::group::set_group_member_remark_via`]。
pub(in crate::domain) fn set_my_remark(
    conn: &StorageConnection<'_>,
    group_id: &str,
    user_id: &str,
    remark: &str,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    wxlike_relations::group::set_group_member_remark_via(&exec, remark, group_id, user_id)
        .map_err(crate::error::PlatformError::from)
}

pub(in crate::domain) fn groups_of_user(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<String>> {
    let stmt =
        conn.prepare("SELECT group_id FROM group_members WHERE user_id = ?1 ORDER BY group_id")?;
    let rows = stmt.query_map(params![user_id], |r| r.get::<_, String>(0))?;
    rows.collect::<std::result::Result<_, _>>()
}

pub(in crate::domain) fn owner_of(
    conn: &StorageConnection<'_>,
    group_id: &str,
) -> Result<Option<String>> {
    conn.query_row(
        "SELECT owner_uid FROM groups WHERE id = ?1",
        params![group_id],
        |r| r.get(0),
    )
    .optional()
}

/// 群改名：只更新 `groups.name`；调用方负责权限与名称校验。SQL 收敛到
/// [`wxlike_relations::group::rename_group_via`]。
pub(in crate::domain) fn rename_group(
    conn: &StorageConnection<'_>,
    group_id: &str,
    name: &str,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    wxlike_relations::group::rename_group_via(&exec, name, group_id)
        .map_err(crate::error::PlatformError::from)
}

/// 角色任免（owner/admin/member）；调用方负责"谁能改谁"的规则。SQL 收敛到
/// [`wxlike_relations::group::set_group_member_role_via`]。
pub(in crate::domain) fn set_member_role(
    conn: &StorageConnection<'_>,
    group_id: &str,
    user_id: &str,
    role: &str,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    wxlike_relations::group::set_group_member_role_via(&exec, role, group_id, user_id)
        .map_err(crate::error::PlatformError::from)
}

/// 群内管理员数量（不含 owner——owner 是独立角色，不占 admin 名额）。
pub(in crate::domain) fn count_admins(conn: &StorageConnection<'_>, group_id: &str) -> Result<i64> {
    conn.query_row(
        "SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND role = 'admin'",
        params![group_id],
        |r| r.get(0),
    )
}

/// 写群可见性（UPSERT `group_meta.visibility`）。SQL 收敛到
/// [`wxlike_relations::group::set_group_visibility_via`]；owner 校验在平台域层。
pub(in crate::domain) fn set_visibility(
    conn: &StorageConnection<'_>,
    group_id: &str,
    visibility: &str,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    wxlike_relations::group::set_group_visibility_via(&exec, group_id, visibility)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

/// 解散软删标记（逐字保留平台口径：INSERT 分支硬编码 `'public'`，CONFLICT 分支
/// 只更新 `dissolved_at/dissolved_by`）。SQL 收敛到
/// [`wxlike_relations::group::mark_group_dissolved_via`]；owner 校验与成员通知在平台域层。
pub(in crate::domain) fn mark_dissolved(
    conn: &StorageConnection<'_>,
    group_id: &str,
    now: i64,
    actor: &str,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    wxlike_relations::group::mark_group_dissolved_via(&exec, group_id, now, actor)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn meta_of(
    conn: &StorageConnection<'_>,
    group_id: &str,
) -> Result<Option<(String, Option<i64>)>> {
    conn.query_row(
        "SELECT visibility, dissolved_at FROM group_meta WHERE group_id = ?1",
        params![group_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

#[cfg(test)]
mod members_page_sql_tests {
    use super::members_page_sql;

    #[test]
    fn unlimited_sql_omits_limit_for_both_cursor_modes() {
        assert!(!members_page_sql(true, true).contains("LIMIT"));
        assert!(!members_page_sql(false, true).contains("LIMIT"));
    }

    #[test]
    fn limited_sql_keeps_parameterized_limit() {
        assert!(members_page_sql(true, false).contains("LIMIT ?4"));
        assert!(members_page_sql(false, false).contains("LIMIT ?2"));
    }
}
