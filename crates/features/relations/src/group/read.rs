//! 群读模型薄端口（方向 3 · #571）：把平台 `repo::groups` 里**后端中立、
//! 逐字等价**的群资料 / 成员 / 分页 / 汇总 SELECT 收敛到 `RelExec` 端口。
//!
//! 与 `super::profile` / `super::members` 里的富命令不同：这里的 `*_via`
//! 只逐字执行平台既有单条 SQL（含 `ORDER BY`、键集游标、`LIMIT` 省略、
//! 相关子查询），不做权限判定、不做 JSON 映射、不改变 0 行 / NULL 语义；
//! 平台 repo 只保留 平台异步 RelExec 适配器 适配、`RelError → PlatformError` 映射
//! 与结果行到平台领域类型的映射。
//!
//! 刻意**不**下沉的查询（见最终报告）：
//! * `idempotency_response` / `remember_idempotent`：平台幂等基础设施表，
//!   与建群事务 / 回执编排强耦合，不属于 relations 属表；
//! * 成员缓存版本 `groups.members_version` 的**触发器与缓存失效编排**仍在
//!   平台域层；本模块只下沉其只读 SELECT（[`group_members_version_via`]）。

use crate::exec::{RelExec, RelKind, RelParam, RelValue};
use crate::{RelError, Result};

// ───────────────────────────────────────────────────────────────────────────
// 行类型（relations 侧只存文本 / 整数，不依赖平台领域类型）
// ───────────────────────────────────────────────────────────────────────────

/// `groups` 表头行：`(id, name, owner_uid, created_at)`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupHeaderRow {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub created_at: i64,
}

/// 群成员展示行（`user_id, role, my_remark, joined_at`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMemberRow {
    pub user_id: String,
    pub role: String,
    pub my_remark: String,
    pub joined_at: i64,
}

/// 群列表汇总行（`groups g JOIN group_members m` + 成员数相关子查询）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupSummaryRow {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub my_role: String,
    pub member_count: i64,
}

/// `group_meta` 行：可见性 + 解散时间（缺行由平台折成 public / 未解散）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMetaRow {
    pub visibility: String,
    pub dissolved_at: Option<i64>,
}

const MEMBER_KINDS: [RelKind; 4] = [RelKind::Text, RelKind::Text, RelKind::Text, RelKind::Int];

fn member_row(mut row: Vec<RelValue>) -> Result<GroupMemberRow> {
    let joined_at = row
        .pop()
        .ok_or_else(|| RelError::Corrupt("member joined_at missing"))?
        .into_int()?;
    let my_remark = row
        .pop()
        .ok_or_else(|| RelError::Corrupt("member my_remark missing"))?
        .into_text()?;
    let role = row
        .pop()
        .ok_or_else(|| RelError::Corrupt("member role missing"))?
        .into_text()?;
    let user_id = row
        .pop()
        .ok_or_else(|| RelError::Corrupt("member user_id missing"))?
        .into_text()?;
    Ok(GroupMemberRow {
        user_id,
        role,
        my_remark,
        joined_at,
    })
}

fn map_member_rows(rows: Vec<Vec<RelValue>>) -> Result<Vec<GroupMemberRow>> {
    rows.into_iter().map(member_row).collect()
}

async fn scalar_int<E: RelExec + ?Sized>(
    exec: &E,
    sql: &str,
    params: &[RelParam],
    what: &'static str,
) -> Result<i64> {
    let row = exec
        .query(sql, params, &[RelKind::Int])
        .await?
        .ok_or_else(|| RelError::Corrupt(what))?;
    row.into_iter()
        .next()
        .ok_or_else(|| RelError::Corrupt(what))?
        .into_int()
}

// ───────────────────────────────────────────────────────────────────────────
// 群资料 / 存在性
// ───────────────────────────────────────────────────────────────────────────

/// 群表头（平台 `group_header`；群不存在返回 `None`）。
const GROUP_HEADER_SQL: &str = "SELECT id, name, owner_uid, created_at FROM groups WHERE id = ?1";

pub async fn group_header_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Option<GroupHeaderRow>> {
    let Some(row) = exec
        .query(
            GROUP_HEADER_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Text, RelKind::Text, RelKind::Text, RelKind::Int],
        )
        .await?
    else {
        return Ok(None);
    };
    let mut it = row.into_iter();
    let id = it
        .next()
        .ok_or_else(|| RelError::Corrupt("group id missing"))?
        .into_text()?;
    let name = it
        .next()
        .ok_or_else(|| RelError::Corrupt("group name missing"))?
        .into_text()?;
    let owner_uid = it
        .next()
        .ok_or_else(|| RelError::Corrupt("group owner missing"))?
        .into_text()?;
    let created_at = it
        .next()
        .ok_or_else(|| RelError::Corrupt("group created_at missing"))?
        .into_int()?;
    Ok(Some(GroupHeaderRow {
        id,
        name,
        owner_uid,
        created_at,
    }))
}

/// 群是否存在（平台 `group_exists`；不看解散状态——解散是软删，`groups` 行保留）。
const GROUP_EXISTS_SQL: &str = "SELECT 1 FROM groups WHERE id = ?1";

pub async fn group_exists_via<E: RelExec + ?Sized>(exec: &E, group_id: &str) -> Result<bool> {
    Ok(exec
        .query(
            GROUP_EXISTS_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Int],
        )
        .await?
        .is_some())
}

/// 群成员名单的当前 DB 版本（平台 `group_members_version`；群不存在 `None`）。
///
/// 版本由 `group_members` 上的触发器原子自增；进程内缓存的失效编排仍在平台域层，
/// 这里只下沉只读 SELECT。
const GROUP_MEMBERS_VERSION_SQL: &str = "SELECT members_version FROM groups WHERE id = ?1";

pub async fn group_members_version_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Option<i64>> {
    let Some(row) = exec
        .query(
            GROUP_MEMBERS_VERSION_SQL,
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
            .ok_or_else(|| RelError::Corrupt("members_version missing"))?
            .into_int()?,
    ))
}

/// 群主 id（平台 `owner_of`；群不存在 `None`）。
const GROUP_OWNER_SQL: &str = "SELECT owner_uid FROM groups WHERE id = ?1";

pub async fn group_owner_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Option<String>> {
    let Some(row) = exec
        .query(
            GROUP_OWNER_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Text],
        )
        .await?
    else {
        return Ok(None);
    };
    Ok(Some(
        row.into_iter()
            .next()
            .ok_or_else(|| RelError::Corrupt("owner_uid missing"))?
            .into_text()?,
    ))
}

/// 群元数据（平台 `meta_of`）：`(visibility, dissolved_at)`；无 `group_meta` 行 `None`。
const GROUP_META_SQL: &str = "SELECT visibility, dissolved_at FROM group_meta WHERE group_id = ?1";

pub async fn group_meta_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Option<GroupMetaRow>> {
    let Some(row) = exec
        .query(
            GROUP_META_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Text, RelKind::OptInt],
        )
        .await?
    else {
        return Ok(None);
    };
    let mut it = row.into_iter();
    let visibility = it
        .next()
        .ok_or_else(|| RelError::Corrupt("group_meta.visibility missing"))?
        .into_text()?;
    let dissolved_at = it
        .next()
        .ok_or_else(|| RelError::Corrupt("group_meta.dissolved_at missing"))?
        .opt_int()?;
    Ok(Some(GroupMetaRow {
        visibility,
        dissolved_at,
    }))
}

// ───────────────────────────────────────────────────────────────────────────
// 成员读取
// ───────────────────────────────────────────────────────────────────────────

/// 群内某用户的角色原文（平台 `role_of`；非成员 `None`）。
///
/// 与富命令 [`super::role_of`] 不同：这里返回原始字符串，角色封闭集合校验与
/// 损坏行策略仍由平台域层按既有口径处理（平台 repo 历史上不把坏 role 折成错误）。
const GROUP_MEMBER_ROLE_SQL: &str =
    "SELECT role FROM group_members WHERE group_id = ?1 AND user_id = ?2";

pub async fn group_member_role_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
) -> Result<Option<String>> {
    let Some(row) = exec
        .query(
            GROUP_MEMBER_ROLE_SQL,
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
            .ok_or_else(|| RelError::Corrupt("member role missing"))?
            .into_text()?,
    ))
}

/// 群成员全量名单（平台 `members`）：`ORDER BY joined_at, user_id`。
const GROUP_MEMBERS_SQL: &str =
    "SELECT user_id, role, my_remark, joined_at FROM group_members WHERE group_id = ?1 ORDER BY joined_at, user_id";

pub async fn group_members_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Vec<GroupMemberRow>> {
    let rows = exec
        .query_many(
            GROUP_MEMBERS_SQL,
            &[RelParam::Text(group_id.to_string())],
            &MEMBER_KINDS,
        )
        .await?;
    map_member_rows(rows)
}

/// 群成员 id 列表（平台 `member_ids`）：`ORDER BY joined_at`。
///
/// 注意与富命令 [`super::members`] 的排序不同（后者按角色 CASE 排序）；
/// 这里逐字保留平台口径，不复用富命令 SQL。
const GROUP_MEMBER_IDS_SQL: &str =
    "SELECT user_id FROM group_members WHERE group_id = ?1 ORDER BY joined_at";

pub async fn group_member_ids_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
) -> Result<Vec<String>> {
    let rows = exec
        .query_many(
            GROUP_MEMBER_IDS_SQL,
            &[RelParam::Text(group_id.to_string())],
            &[RelKind::Text],
        )
        .await?;
    rows.into_iter()
        .map(|row| {
            row.into_iter()
                .next()
                .ok_or_else(|| RelError::Corrupt("member id missing"))?
                .into_text()
        })
        .collect()
}

/// 群成员总数（平台 `member_count`，`repo/groups.rs` 与 `repo/groups_admin` 共用）。
const GROUP_MEMBER_COUNT_SQL: &str = "SELECT COUNT(*) FROM group_members WHERE group_id = ?1";

pub async fn group_member_count_via<E: RelExec + ?Sized>(exec: &E, group_id: &str) -> Result<i64> {
    scalar_int(
        exec,
        GROUP_MEMBER_COUNT_SQL,
        &[RelParam::Text(group_id.to_string())],
        "group member count missing",
    )
    .await
}

/// 群内 admin 数量（平台 `count_admins`；不含 owner）。
const GROUP_ADMIN_COUNT_SQL: &str =
    "SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND role = 'admin'";

pub async fn group_admin_count_via<E: RelExec + ?Sized>(exec: &E, group_id: &str) -> Result<i64> {
    scalar_int(
        exec,
        GROUP_ADMIN_COUNT_SQL,
        &[RelParam::Text(group_id.to_string())],
        "group admin count missing",
    )
    .await
}

/// 某用户是否为群成员（平台 `has_member`）。
const GROUP_HAS_MEMBER_SQL: &str =
    "SELECT 1 FROM group_members WHERE group_id = ?1 AND user_id = ?2";

pub async fn group_has_member_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
) -> Result<bool> {
    Ok(exec
        .query(
            GROUP_HAS_MEMBER_SQL,
            &[
                RelParam::Text(group_id.to_string()),
                RelParam::Text(user_id.to_string()),
            ],
            &[RelKind::Int],
        )
        .await?
        .is_some())
}

/// 某用户加入的全部群 id（平台 `groups_of_user`）：`ORDER BY group_id`。
const GROUP_IDS_OF_USER_SQL: &str =
    "SELECT group_id FROM group_members WHERE user_id = ?1 ORDER BY group_id";

pub async fn group_ids_of_user_via<E: RelExec + ?Sized>(
    exec: &E,
    user_id: &str,
) -> Result<Vec<String>> {
    let rows = exec
        .query_many(
            GROUP_IDS_OF_USER_SQL,
            &[RelParam::Text(user_id.to_string())],
            &[RelKind::Text],
        )
        .await?;
    rows.into_iter()
        .map(|row| {
            row.into_iter()
                .next()
                .ok_or_else(|| RelError::Corrupt("group id missing"))?
                .into_text()
        })
        .collect()
}

// ───────────────────────────────────────────────────────────────────────────
// 成员分页（键集游标，逐字保留平台动态 SQL 与参数顺序）
// ───────────────────────────────────────────────────────────────────────────

/// 成员分页 SQL：`after_cursor` 表示是否带键集游标，`unlimited` 表示不限量
/// （省略 LIMIT 子句，PG 不接受 `LIMIT -1`，#635 P1-3）。
pub fn members_page_sql_via(after_cursor: bool, unlimited: bool) -> &'static str {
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

/// 群成员游标分页（平台 `members_page`）。
///
/// 语义逐字保留：
/// * `after_user` 缺省 / 空串 = 从第一页开始；
/// * 游标行已不在群里（被移出）= **空页**，不从头再给；
/// * `limit < 0` = 省略 LIMIT（双后端一致），`limit = 0` 走 `LIMIT 0` 返回空页；
/// * 游标页参数顺序 `[group, joined_at, after_user, limit]`，无游标页 `[group, limit]`。
pub async fn group_members_page_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    after_user: Option<&str>,
    limit: i64,
) -> Result<Vec<GroupMemberRow>> {
    // SQLite 允许 `LIMIT -1` 表示不限量，但 PG 直接拒绝负数 LIMIT（#635 P1-3）。
    // 负数（core 层 None 映射的 -1 哨兵）改为省略 LIMIT 子句，双后端语义一致；
    // `limit = 0` 仍走 `LIMIT 0` 返回空页。
    let unlimited = limit < 0;
    let Some(after) = after_user.filter(|u| !u.is_empty()) else {
        let sql = members_page_sql_via(false, unlimited);
        let rows = if unlimited {
            exec.query_many(sql, &[RelParam::Text(group_id.to_string())], &MEMBER_KINDS)
                .await?
        } else {
            exec.query_many(
                sql,
                &[RelParam::Text(group_id.to_string()), RelParam::Int(limit)],
                &MEMBER_KINDS,
            )
            .await?
        };
        return map_member_rows(rows);
    };

    // 先取游标行的 joined_at；游标不存在（已退群 / 被踢）→ 空页。
    let cursor = exec
        .query(
            "SELECT joined_at FROM group_members WHERE group_id = ?1 AND user_id = ?2",
            &[
                RelParam::Text(group_id.to_string()),
                RelParam::Text(after.to_string()),
            ],
            &[RelKind::Int],
        )
        .await?;
    let Some(mut cursor_row) = cursor else {
        return Ok(Vec::new());
    };
    let joined = cursor_row
        .pop()
        .ok_or_else(|| RelError::Corrupt("cursor joined_at missing"))?
        .into_int()?;

    let sql = members_page_sql_via(true, unlimited);
    let rows = if unlimited {
        exec.query_many(
            sql,
            &[
                RelParam::Text(group_id.to_string()),
                RelParam::Int(joined),
                RelParam::Text(after.to_string()),
            ],
            &MEMBER_KINDS,
        )
        .await?
    } else {
        exec.query_many(
            sql,
            &[
                RelParam::Text(group_id.to_string()),
                RelParam::Int(joined),
                RelParam::Text(after.to_string()),
                RelParam::Int(limit),
            ],
            &MEMBER_KINDS,
        )
        .await?
    };
    map_member_rows(rows)
}

// ───────────────────────────────────────────────────────────────────────────
// 群列表汇总
// ───────────────────────────────────────────────────────────────────────────

/// 我加入的群汇总（平台 `summary`）：JOIN 成员行 + 成员数相关子查询，
/// `ORDER BY g.created_at DESC`。
///
/// 刻意**不**加 `group_meta.dissolved_at IS NULL` 过滤：平台历史口径是解散软删后
/// 群仍出现在 `/api/groups/mine`（成员行保留供审计），解散排除发生在入群 / 扫码
/// 闸门（`group_qr_joinability`）与共同群交集（[`super::common_group_ids_via`]）。
const GROUP_SUMMARY_SQL: &str = "SELECT g.id, g.name, g.owner_uid, m.role, \
     (SELECT COUNT(*) FROM group_members gm WHERE gm.group_id = g.id) \
     FROM groups g JOIN group_members m ON m.group_id = g.id \
     WHERE m.user_id = ?1 ORDER BY g.created_at DESC";

pub async fn group_summary_via<E: RelExec + ?Sized>(
    exec: &E,
    me: &str,
) -> Result<Vec<GroupSummaryRow>> {
    let rows = exec
        .query_many(
            GROUP_SUMMARY_SQL,
            &[RelParam::Text(me.to_string())],
            &[
                RelKind::Text,
                RelKind::Text,
                RelKind::Text,
                RelKind::Text,
                RelKind::Int,
            ],
        )
        .await?;
    rows.into_iter()
        .map(|mut row| {
            let member_count = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("summary member_count missing"))?
                .into_int()?;
            let my_role = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("summary role missing"))?
                .into_text()?;
            let owner_uid = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("summary owner missing"))?
                .into_text()?;
            let name = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("summary name missing"))?
                .into_text()?;
            let id = row
                .pop()
                .ok_or_else(|| RelError::Corrupt("summary id missing"))?
                .into_text()?;
            Ok(GroupSummaryRow {
                id,
                name,
                owner_uid,
                my_role,
                member_count,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::{insert_group_member_via, insert_group_row_via, mark_group_dissolved_via};
    use crate::testing::db;
    use rusqlite::Connection;

    async fn seed_group(conn: &Connection, id: &str, owner: &str, created_at: i64) {
        insert_group_row_via(conn, id, &format!("群{id}"), owner, created_at)
            .await
            .unwrap();
        insert_group_member_via(conn, id, owner, "owner", created_at)
            .await
            .unwrap();
    }

    async fn seed_member(conn: &Connection, group: &str, user: &str, role: &str, joined_at: i64) {
        insert_group_member_via(conn, group, user, role, joined_at)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn header_exists_owner_version_and_meta_roundtrip() {
        let conn = db();
        seed_group(&conn, "g1", "u1", 1_000).await;

        assert!(group_exists_via(&conn, "g1").await.unwrap());
        assert!(!group_exists_via(&conn, "missing").await.unwrap());

        let header = group_header_via(&conn, "g1")
            .await
            .unwrap()
            .expect("header");
        assert_eq!(header.id, "g1");
        assert_eq!(header.name, "群g1");
        assert_eq!(header.owner_uid, "u1");
        assert_eq!(header.created_at, 1_000);
        assert_eq!(group_header_via(&conn, "missing").await.unwrap(), None);

        assert_eq!(
            group_owner_via(&conn, "g1").await.unwrap().as_deref(),
            Some("u1")
        );
        assert_eq!(group_owner_via(&conn, "missing").await.unwrap(), None);

        // 规范 schema 幂等补列默认 0（与平台 `INTEGER NOT NULL DEFAULT 0` 对齐）。
        assert_eq!(
            group_members_version_via(&conn, "g1").await.unwrap(),
            Some(0)
        );
        assert_eq!(
            group_members_version_via(&conn, "missing").await.unwrap(),
            None
        );

        // 无 group_meta 行 → None（平台折成 public / 未解散）。
        assert_eq!(group_meta_via(&conn, "g1").await.unwrap(), None);
        mark_group_dissolved_via(&conn, "g1", 2_000, "u1")
            .await
            .unwrap();
        let meta = group_meta_via(&conn, "g1").await.unwrap().expect("meta");
        assert_eq!(meta.visibility, "public");
        assert_eq!(meta.dissolved_at, Some(2_000));
    }

    #[tokio::test]
    async fn members_list_orders_by_joined_at_then_user_id_and_roles() {
        let conn = db();
        seed_group(&conn, "g1", "u1", 1_000).await;
        // 同一 joined_at 的两名成员按 user_id 升序（tiebreak）。
        seed_member(&conn, "g1", "u9", "member", 1_100).await;
        seed_member(&conn, "g1", "u2", "member", 1_100).await;
        seed_member(&conn, "g1", "u3", "admin", 1_050).await;

        let members = group_members_via(&conn, "g1").await.unwrap();
        let ids: Vec<&str> = members.iter().map(|m| m.user_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["u1", "u3", "u2", "u9"],
            "joined_at 升序，同时间 user_id 升序"
        );
        let u3 = members.iter().find(|m| m.user_id == "u3").unwrap();
        assert_eq!(u3.role, "admin");
        assert_eq!(u3.my_remark, "");

        // 成员 id 列表口径只按 joined_at（不做 user_id tiebreak 之外的角色排序）。
        let ids = group_member_ids_via(&conn, "g1").await.unwrap();
        assert_eq!(ids, vec!["u1", "u3", "u2", "u9"]);

        assert_eq!(group_member_count_via(&conn, "g1").await.unwrap(), 4);
        assert_eq!(group_admin_count_via(&conn, "g1").await.unwrap(), 1);
        assert!(group_has_member_via(&conn, "g1", "u2").await.unwrap());
        assert!(!group_has_member_via(&conn, "g1", "nobody").await.unwrap());
        assert_eq!(
            group_member_role_via(&conn, "g1", "u3")
                .await
                .unwrap()
                .as_deref(),
            Some("admin")
        );
        assert_eq!(
            group_member_role_via(&conn, "g1", "nobody").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn members_page_cursor_dead_cursor_limit_zero_and_unlimited() {
        let conn = db();
        seed_group(&conn, "g1", "u1", 1_000).await;
        // 5 名成员 joined_at 递增（1100..1104），顺序即 m1..m5。
        for (i, name) in ["m1", "m2", "m3", "m4", "m5"].iter().enumerate() {
            seed_member(&conn, "g1", name, "member", 1_100 + i as i64).await;
        }
        let all = group_members_via(&conn, "g1").await.unwrap();
        assert_eq!(all.len(), 6);

        // 第一页 limit=2。
        let p1 = group_members_page_via(&conn, "g1", None, 2).await.unwrap();
        assert_eq!(
            p1.iter().map(|m| m.user_id.as_str()).collect::<Vec<_>>(),
            vec!["u1", "m1"]
        );

        // 游标之后 limit=2（游标行 joined_at 来自库内查询）。
        let p2 = group_members_page_via(&conn, "g1", Some("m1"), 2)
            .await
            .unwrap();
        assert_eq!(
            p2.iter().map(|m| m.user_id.as_str()).collect::<Vec<_>>(),
            vec!["m2", "m3"]
        );

        // 游标之后不限量（负数哨兵 → 省略 LIMIT）。
        let p3 = group_members_page_via(&conn, "g1", Some("m3"), -1)
            .await
            .unwrap();
        assert_eq!(
            p3.iter().map(|m| m.user_id.as_str()).collect::<Vec<_>>(),
            vec!["m4", "m5"]
        );

        // 最后一人之后 → 空页。
        let p4 = group_members_page_via(&conn, "g1", Some("m5"), 10)
            .await
            .unwrap();
        assert!(p4.is_empty());

        // 死游标（不在群里）→ 空页，不从头给。
        let pz = group_members_page_via(&conn, "g1", Some("outsider"), 10)
            .await
            .unwrap();
        assert!(pz.is_empty());

        // limit=0 → 空页。
        let p0 = group_members_page_via(&conn, "g1", None, 0).await.unwrap();
        assert!(p0.is_empty());

        // 空串游标等同无游标。
        let pempty = group_members_page_via(&conn, "g1", Some(""), 1)
            .await
            .unwrap();
        assert_eq!(pempty.len(), 1);
    }

    #[tokio::test]
    async fn summary_scopes_to_caller_and_counts_members() {
        let conn = db();
        seed_group(&conn, "g1", "u1", 1_000).await;
        seed_member(&conn, "g1", "u2", "member", 1_100).await;
        seed_group(&conn, "g2", "u2", 2_000).await;

        let mine = group_summary_via(&conn, "u1").await.unwrap();
        assert_eq!(mine.len(), 1, "u1 只在 g1（g2 owner 是 u2）");
        let g1 = &mine[0];
        assert_eq!(g1.id, "g1");
        assert_eq!(g1.my_role, "owner");
        assert_eq!(g1.member_count, 2);

        let u2 = group_summary_via(&conn, "u2").await.unwrap();
        let ids: Vec<&str> = u2.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, vec!["g2", "g1"], "按 created_at DESC：g2(2000) 在前");
        assert_eq!(u2.iter().find(|g| g.id == "g1").unwrap().my_role, "member");

        assert!(group_summary_via(&conn, "nobody").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn ids_of_user_ordered_by_group_id() {
        let conn = db();
        seed_group(&conn, "g-b", "u1", 1_000).await;
        seed_group(&conn, "g-a", "u1", 2_000).await;
        seed_member(&conn, "g-b", "u2", "member", 1_100).await;
        seed_member(&conn, "g-a", "u2", "member", 2_100).await;
        let ids = group_ids_of_user_via(&conn, "u2").await.unwrap();
        assert_eq!(ids, vec!["g-a", "g-b"], "ORDER BY group_id 字典序");
    }

    #[tokio::test]
    async fn members_page_sql_variants_keep_limit_placeholders() {
        assert!(!members_page_sql_via(true, true).contains("LIMIT"));
        assert!(!members_page_sql_via(false, true).contains("LIMIT"));
        assert!(members_page_sql_via(true, false).contains("LIMIT ?4"));
        assert!(members_page_sql_via(false, false).contains("LIMIT ?2"));
    }
}
