//! **仓储层**（`groups`）：只干 SQL 适配。可见性 `pub(crate)`——
//! handler 层在编译期看不到这里，绕不过去。
//!
//! 业务规则（谁能建群、谁能移除谁、成员上限、解散语义）留在
//! [`crate::relations_mount::domain::groups`]；本文件只负责语句、事务边界外的读写与行映射。
//!
//! 方向 3（#571）：群资料 / 成员 / 分页 / 汇总等后端中立读模型已收敛到
//! `wxlike_relations::group::*_via`（经 [`wxlike_platform::storage::sql_port::RelExecAdapter`]
//! 走 `RelExec` 端口）。本文件保留：
//! * 平台领域行类型（[`MemberRow`] / [`GroupSummary`]）与 relations 行的映射；
//! * `RelError → PlatformError` 错误映射；
//! * 平台幂等基础设施表 `idempotency` 的手写 SQL（非 relations 属表，见下）。
//!
//! 刻意保留原样、未下沉的查询：
//! * [`idempotent_response`] / [`remember_idempotent`]：`idempotency` 是平台
//!   建群 / 回执幂等基础设施，与 `with_tx` 事务边界和 HTTP 回执编排强耦合，
//!   不属于 relations 规范属表，不硬搬。
//! * `groups.members_version` 的**触发器自增与进程内缓存失效编排**仍在平台域层；
//!   其只读 SELECT 已下沉到 [`wxlike_relations::group::group_members_version_via`]。

use crate::relations_mount::domain::groups::{GroupSummary, MemberRow};
use wxlike_platform::error::Result;
use wxlike_platform::storage::{params, OptionalExt as _, StorageConnection, StorageDialect};

/// 读一条幂等回执：`(response_json, request_hash)`。
/// 复合主键 `(user_id, key)` 让不同用户的同键互不干扰（S-04）。
pub(crate) async fn idempotent_response(
    conn: &StorageConnection,
    user_id: &str,
    key: &str,
) -> Result<Option<(String, String)>> {
    conn.query_row(
        "SELECT response, request_hash FROM idempotency WHERE user_id = ?1 AND key = ?2",
        params![user_id, key],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .await
    .optional()
}

pub(crate) async fn remember_idempotent(
    conn: &StorageConnection,
    user_id: &str,
    key: &str,
    request_hash: &str,
    response_json: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO idempotency(user_id, key, request_hash, response, created_at) VALUES(?1, ?2, ?3, ?4, ?5) ON CONFLICT(user_id, key) DO NOTHING",
        params![user_id, key, request_hash, response_json, now],
    )
    .await?;
    Ok(())
}

pub(crate) async fn member_ids(conn: &StorageConnection, group_id: &str) -> Result<Vec<String>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_member_ids_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

pub(crate) use wxlike_platform::domain::repo::users::user_exists;

/// 插入群主表行。SQL 收敛到
/// [`wxlike_relations::group::insert_group_row_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；建群幂等与 `with_tx` 边界仍在平台域层。
pub(crate) async fn insert_group(
    conn: &StorageConnection,
    id: &str,
    name: &str,
    owner: &str,
    now: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::insert_group_row_via(&exec, id, name, owner, now)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 幂等加入群成员（`ON CONFLICT(group_id, user_id) DO NOTHING`，重复加入 0 行）。
///
/// SQL 收敛到 [`wxlike_relations::group::insert_group_member_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只做 `RelExecAdapter` 适配与错误映射，
/// 权限、成员上限与事务边界仍在平台域层（建群 `with_tx`、加人循环）。
pub(crate) async fn insert_member(
    conn: &StorageConnection,
    group_id: &str,
    user_id: &str,
    role: &str,
    now: i64,
) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::insert_group_member_via(&exec, group_id, user_id, role, now)
        .await
        .map_err(Into::into)
}

pub(crate) async fn group_header(
    conn: &StorageConnection,
    group_id: &str,
) -> Result<Option<(String, String, String, i64)>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    let row = wxlike_relations::group::group_header_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(row.map(|r| (r.id, r.name, r.owner_uid, r.created_at)))
}

pub(crate) async fn group_exists(conn: &StorageConnection, group_id: &str) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_exists_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

/// 事务内锁定群行并确认群存在（#652 HIGH 6）。
///
/// PG：`SELECT ... FOR UPDATE` 让同一群的并发加人/踢人/审批在群行上串行，
/// 成员上限计数与最后管理员计数因此不会在 READ COMMITTED 下被并发突破；
/// SQLite：`Db::with_tx` 已在进程内 `Mutex<Connection>` 上持锁，写事务天然
/// 串行，且 SQLite 不支持 `FOR UPDATE` 语法，故只做存在性读取。
/// 群不存在时 `query_row` 以 `NotFound` 失败，调用方无需再单独查存在性。
pub(crate) async fn lock_group_row(conn: &StorageConnection, group_id: &str) -> Result<()> {
    let sql = match conn.dialect() {
        StorageDialect::Postgres => "SELECT id FROM groups WHERE id = ?1 FOR UPDATE",
        StorageDialect::Sqlite => "SELECT id FROM groups WHERE id = ?1",
    };
    conn.query_row(sql, params![group_id], |r| r.get::<_, String>(0))
        .await?;
    Ok(())
}

/// 群成员名单的当前 DB 版本（`groups.members_version`）。群不存在返回 `None`。
///
/// 版本由 `group_members` 上的 INSERT/DELETE 触发器原子自增（见
/// `storage::migrate::migrate_group_members_version`）；进程内缓存据此做跨节点
/// 失效校验，而不是靠 TTL 猜测。只读 SELECT 已下沉到
/// [`wxlike_relations::group::group_members_version_via`]，触发器与缓存编排仍在平台。
pub(crate) async fn group_members_version(
    conn: &StorageConnection,
    group_id: &str,
) -> Result<Option<i64>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_members_version_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

pub(crate) async fn role_of(
    conn: &StorageConnection,
    group_id: &str,
    user_id: &str,
) -> Result<Option<String>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_member_role_via(&exec, group_id, user_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

pub(crate) async fn members(conn: &StorageConnection, group_id: &str) -> Result<Vec<MemberRow>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    let rows = wxlike_relations::group::group_members_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(rows
        .into_iter()
        .map(|r| MemberRow {
            user_id: r.user_id,
            role: r.role,
            my_remark: r.my_remark,
            joined_at: r.joined_at,
        })
        .collect())
}

pub(crate) async fn members_page(
    conn: &StorageConnection,
    group_id: &str,
    after_user: Option<&str>,
    limit: i64,
) -> Result<Vec<MemberRow>> {
    // 键集游标、负数哨兵省略 LIMIT、死游标空页、参数顺序等语义全部在
    // `wxlike_relations::group::group_members_page_via` 内逐字保留；这里只做
    // 端口适配与行映射。
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    let rows = wxlike_relations::group::group_members_page_via(&exec, group_id, after_user, limit)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(rows
        .into_iter()
        .map(|r| MemberRow {
            user_id: r.user_id,
            role: r.role,
            my_remark: r.my_remark,
            joined_at: r.joined_at,
        })
        .collect())
}

pub(crate) async fn summary(conn: &StorageConnection, me: &str) -> Result<Vec<GroupSummary>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    let rows = wxlike_relations::group::group_summary_via(&exec, me)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(rows
        .into_iter()
        .map(|r| GroupSummary {
            id: r.id,
            name: r.name,
            owner_uid: r.owner_uid,
            my_role: r.my_role,
            member_count: r.member_count,
        })
        .collect())
}

pub(crate) async fn member_count(conn: &StorageConnection, group_id: &str) -> Result<i64> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_member_count_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

pub(crate) async fn has_member(
    conn: &StorageConnection,
    group_id: &str,
    user_id: &str,
) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_has_member_via(&exec, group_id, user_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

/// 按群 + 用户方向删除成员行，返回受影响行数（非成员为 0；平台踢人/退群在
/// 调用前已做成员与权限校验，故这里不把 0 行转成错误）。
///
/// SQL 收敛到 [`wxlike_relations::group::delete_group_member_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只做 `RelExecAdapter` 适配与错误映射，
/// 编排仍在平台域层。
pub(crate) async fn delete_member(
    conn: &StorageConnection,
    group_id: &str,
    user_id: &str,
) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::delete_group_member_via(&exec, group_id, user_id)
        .await
        .map_err(Into::into)
}

/// 成员个人群备注 UPDATE，返回受影响行数（调用方 `ensure_updated`）。
/// SQL 收敛到 [`wxlike_relations::group::set_group_member_remark_via`]。
pub(crate) async fn set_my_remark(
    conn: &StorageConnection,
    group_id: &str,
    user_id: &str,
    remark: &str,
) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::set_group_member_remark_via(&exec, remark, group_id, user_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

pub(crate) async fn groups_of_user(conn: &StorageConnection, user_id: &str) -> Result<Vec<String>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_ids_of_user_via(&exec, user_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

pub(crate) async fn owner_of(conn: &StorageConnection, group_id: &str) -> Result<Option<String>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_owner_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

/// 群改名：只更新 `groups.name`；调用方负责权限与名称校验。SQL 收敛到
/// [`wxlike_relations::group::rename_group_via`]。
pub(crate) async fn rename_group(
    conn: &StorageConnection,
    group_id: &str,
    name: &str,
) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::rename_group_via(&exec, name, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

/// 角色任免（owner/admin/member）；调用方负责"谁能改谁"的规则。SQL 收敛到
/// [`wxlike_relations::group::set_group_member_role_via`]。
pub(crate) async fn set_member_role(
    conn: &StorageConnection,
    group_id: &str,
    user_id: &str,
    role: &str,
) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::set_group_member_role_via(&exec, role, group_id, user_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

/// 群内管理员数量（不含 owner——owner 是独立角色，不占 admin 名额）。
pub(crate) async fn count_admins(conn: &StorageConnection, group_id: &str) -> Result<i64> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::group_admin_count_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
}

/// 写群可见性（UPSERT `group_meta.visibility`）。SQL 收敛到
/// [`wxlike_relations::group::set_group_visibility_via`]；owner 校验在平台域层。
pub(crate) async fn set_visibility(
    conn: &StorageConnection,
    group_id: &str,
    visibility: &str,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::set_group_visibility_via(&exec, group_id, visibility)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 解散软删标记（逐字保留平台口径：INSERT 分支硬编码 `'public'`，CONFLICT 分支
/// 只更新 `dissolved_at/dissolved_by`）。SQL 收敛到
/// [`wxlike_relations::group::mark_group_dissolved_via`]；owner 校验与成员通知在平台域层。
pub(crate) async fn mark_dissolved(
    conn: &StorageConnection,
    group_id: &str,
    now: i64,
    actor: &str,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    wxlike_relations::group::mark_group_dissolved_via(&exec, group_id, now, actor)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

pub(crate) async fn meta_of(
    conn: &StorageConnection,
    group_id: &str,
) -> Result<Option<(String, Option<i64>)>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(conn);
    let row = wxlike_relations::group::group_meta_via(&exec, group_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(row.map(|r| (r.visibility, r.dissolved_at)))
}

#[cfg(test)]
mod members_page_sql_tests {
    // SQL 构造器已随分页读模型下沉到 relations 规范层；这里保留平台侧的
    // 字符串形状断言（断言内容与迁移前逐字一致），防止占位符 / LIMIT 回退。
    use wxlike_relations::group::members_page_sql_via as members_page_sql;

    #[tokio::test]
    async fn unlimited_sql_omits_limit_for_both_cursor_modes() {
        assert!(!members_page_sql(true, true).contains("LIMIT"));
        assert!(!members_page_sql(false, true).contains("LIMIT"));
    }

    #[tokio::test]
    async fn limited_sql_keeps_parameterized_limit() {
        assert!(members_page_sql(true, false).contains("LIMIT ?4"));
        assert!(members_page_sql(false, false).contains("LIMIT ?2"));
    }
}

#[cfg(test)]
mod pg_tests {
    use super::{
        delete_member, group_exists, group_header, groups_of_user, has_member, idempotent_response,
        insert_group, insert_member, lock_group_row, mark_dissolved, member_count, members,
        members_page, meta_of, remember_idempotent, rename_group, role_of, set_member_role,
        set_visibility, summary,
    };
    use wxlike_platform::storage::{params, StorageConnection, StorageProfile};
    use wxlike_platform::Db;

    const PREFIX: &str = "pgtest-grp-";

    fn pg_db() -> Option<Db> {
        let url = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db"))
    }

    async fn cleanup(conn: &StorageConnection) {
        for sql in [
            "DELETE FROM idempotency WHERE user_id LIKE ?1",
            "DELETE FROM group_members WHERE group_id LIKE ?1",
            "DELETE FROM group_meta WHERE group_id LIKE ?1",
            "DELETE FROM groups WHERE id LIKE ?1",
        ] {
            conn.execute(sql, params![format!("{PREFIX}%")])
                .await
                .expect("cleanup groups");
        }
    }

    /// 原生 PG 读写：幂等回执复合主键 DO NOTHING、建群/成员/计数/角色/汇总、
    /// 键集分页、事务内 FOR UPDATE 锁群、改名/可见性/解散与踢人。
    #[tokio::test]
    async fn postgres_groups_idempotency_members_page_summary_and_lock() {
        let Some(db) = pg_db() else { return };
        let conn = db.acquire();
        cleanup(&conn).await;

        let owner = format!("{PREFIX}o");
        let u2 = format!("{PREFIX}u2");
        let g = format!("{PREFIX}g1");

        // 幂等：同 (user_id,key) 重复写入 DO NOTHING，首条回执保留。
        remember_idempotent(&conn, &owner, "key1", "hash1", r#"{"ok":true}"#, 100)
            .await
            .expect("remember");
        let resp = idempotent_response(&conn, &owner, "key1")
            .await
            .expect("read")
            .expect("some");
        assert_eq!(resp.0, r#"{"ok":true}"#);
        assert_eq!(resp.1, "hash1");
        remember_idempotent(&conn, &owner, "key1", "hash2", r#"{"ok":false}"#, 200)
            .await
            .expect("remember dup");
        let resp2 = idempotent_response(&conn, &owner, "key1")
            .await
            .expect("read2")
            .expect("some");
        assert_eq!(resp2.0, r#"{"ok":true}"#);
        assert_eq!(resp2.1, "hash1");

        // 建群 + 两名成员。
        insert_group(&conn, &g, "PG 群", &owner, 100)
            .await
            .expect("create group");
        assert!(group_exists(&conn, &g).await.expect("exists"));
        let header = group_header(&conn, &g)
            .await
            .expect("header")
            .expect("some");
        assert_eq!(header.0, g);
        assert_eq!(header.1, "PG 群");
        assert_eq!(header.2, owner);
        insert_member(&conn, &g, &owner, "owner", 100)
            .await
            .expect("member owner");
        insert_member(&conn, &g, &u2, "member", 200)
            .await
            .expect("member u2");
        assert_eq!(member_count(&conn, &g).await.expect("count"), 2);
        assert!(has_member(&conn, &g, &u2).await.expect("has u2"));
        assert_eq!(
            role_of(&conn, &g, &owner).await.expect("role").as_deref(),
            Some("owner")
        );
        assert_eq!(members(&conn, &g).await.expect("members").len(), 2);
        assert!(groups_of_user(&conn, &owner)
            .await
            .expect("groups")
            .contains(&g));

        let sum = summary(&conn, &owner).await.expect("summary");
        assert_eq!(sum.len(), 1);
        assert_eq!(sum[0].id, g);
        assert_eq!(sum[0].member_count, 2);
        assert_eq!(sum[0].my_role, "owner");

        // 键集分页：首页 1 人（owner, joined_at=100），游标后第二页为 u2。
        let page1 = members_page(&conn, &g, None, 1).await.expect("page1");
        assert_eq!(page1.len(), 1);
        assert_eq!(page1[0].user_id, owner);
        let after = page1[0].user_id.clone();
        let page2 = members_page(&conn, &g, Some(after.as_str()), 10)
            .await
            .expect("page2");
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0].user_id, u2);

        // 事务内锁群行（PG FOR UPDATE 分支）。
        let g_tx = g.clone();
        db.with_tx(move |c| async move { lock_group_row(&c, &g_tx).await })
            .await
            .expect("lock tx");

        // 角色任免、改名、可见性 UPSERT、解散软删、踢人。
        set_member_role(&conn, &g, &u2, "admin")
            .await
            .expect("set role");
        assert_eq!(
            role_of(&conn, &g, &u2).await.expect("role u2").as_deref(),
            Some("admin")
        );
        rename_group(&conn, &g, "PG 群改名").await.expect("rename");
        assert_eq!(
            group_header(&conn, &g)
                .await
                .expect("header2")
                .expect("some")
                .1,
            "PG 群改名"
        );
        set_visibility(&conn, &g, "private")
            .await
            .expect("visibility");
        let meta = meta_of(&conn, &g).await.expect("meta").expect("some");
        assert_eq!(meta.0, "private");
        assert_eq!(meta.1, None);
        mark_dissolved(&conn, &g, 300, &owner)
            .await
            .expect("dissolve");
        let meta2 = meta_of(&conn, &g).await.expect("meta2").expect("some");
        assert_eq!(meta2.0, "private");
        assert_eq!(meta2.1, Some(300));
        assert_eq!(
            delete_member(&conn, &g, &u2).await.expect("delete member"),
            1
        );
        assert_eq!(member_count(&conn, &g).await.expect("count after"), 1);

        cleanup(&conn).await;
    }
}
