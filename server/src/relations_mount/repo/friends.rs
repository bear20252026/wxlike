//! **仓储层**（`friends`）：只干 SQL。可见性 `pub(crate)`——
//! handler 层在编译期看不到这里，绕不过去。

use wxlike_platform::error::Result;
use wxlike_platform::storage::{params, StorageConnection, StorageDialect};

use crate::relations_mount::domain::friends::{FriendRecord, RequestRecord};

/// 增量通讯录变更行。
pub(crate) struct ChangeRecord {
    pub seq: i64,
    pub subject_id: String,
    pub kind: String,
    pub changed_at: i64,
}

/// relations 薄读行 → 平台好友申请记录（六字段逐字搬运，序列化形状不变）。
fn request_record_from(r: wxlike_relations::friend_read::FriendRequestRow) -> RequestRecord {
    RequestRecord {
        id: r.id,
        from_uid: r.from_uid,
        to_uid: r.to_uid,
        message: r.message,
        status: r.status,
        created_at: r.created_at,
    }
}

/// 追加一条通讯录变更日志（`/api/friends/changes` 的游标源）。
///
/// 刻意保留在平台 repo：`contact_log` 是平台地址簿同步专属表（`user_id` 外键指向
/// `users`、注销级联在 `repo/account.rs` 的 `"messages"` 清理桶、handler 侧还有
/// `has_more`/`cursor` 编排），未纳入 relations 规范 schema；只下沉 SELECT 会造成
/// 同表读写归属割裂，故 `log`/[`changes`]/[`changes_head`] 一并保留原样。
pub(crate) async fn log(
    c: &StorageConnection,
    user: &str,
    subject: &str,
    kind: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO contact_log(user_id, subject_id, kind, changed_at) VALUES(?1, ?2, ?3, ?4)",
        params![user, subject, kind, now],
    )
    .await?;
    Ok(())
}

pub(crate) use wxlike_platform::domain::repo::users::user_exists;

/// 同一对 (from, to) 只保留一条申请；返回已有 id 与状态。
/// SQL 收敛到 [`wxlike_relations::friend_read::friend_request_by_pair_via`]（经
/// `RelExec` 端口，SQLite/PG 同一份）；重复申请判定与双向通讯录日志仍在平台域层。
pub(crate) async fn request_by_pair(
    c: &StorageConnection,
    from_uid: &str,
    to_uid: &str,
) -> Result<Option<(String, String)>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend_read::friend_request_by_pair_via(&exec, from_uid, to_uid)
        .await
        .map_err(Into::into)
}

/// 新建 pending 好友申请。SQL 收敛到
/// [`wxlike_relations::friend::insert_friend_request_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；重复申请判定与双向通讯录日志仍在平台域层。
pub(crate) async fn insert_request(
    c: &StorageConnection,
    id: &str,
    from_uid: &str,
    to_uid: &str,
    message: &str,
    now: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend::insert_friend_request_via(&exec, id, from_uid, to_uid, message, now)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 重开申请（平台口径：无条件置回 pending，不校验旧状态）。SQL 收敛到
/// [`wxlike_relations::friend::reopen_friend_request_via`]。
pub(crate) async fn reopen_request(
    c: &StorageConnection,
    id: &str,
    message: &str,
    now: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend::reopen_friend_request_via(&exec, id, message, now)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 按 id 取申请行。SQL 收敛到
/// [`wxlike_relations::friend_read::friend_request_by_id_via`]；平台 `RequestRecord`
/// 由 relations 中立行逐字段搬运，`status` 保留原文（含平台口径 `declined`）。
pub(crate) async fn request_by_id(
    c: &StorageConnection,
    req_id: &str,
) -> Result<Option<RequestRecord>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let row = wxlike_relations::friend_read::friend_request_by_id_via(&exec, req_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(row.map(request_record_from))
}

/// 条件接受申请：仅 pending 行被置为 accepted，返回是否命中（并发抢占由调用方
/// 据 `false` 转 Conflict）。SQL 收敛到
/// [`wxlike_relations::friend::accept_friend_request_via`]。
pub(crate) async fn accept_request(c: &StorageConnection, req_id: &str) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let changed = wxlike_relations::friend::accept_friend_request_via(&exec, req_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(changed == 1)
}

/// 条件拒绝申请：仅 pending 行被置为平台口径的 `declined`（非富命令的 `rejected`）。
/// SQL 收敛到 [`wxlike_relations::friend::decline_friend_request_via`]。
pub(crate) async fn decline_request(c: &StorageConnection, req_id: &str) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let changed = wxlike_relations::friend::decline_friend_request_via(&exec, req_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(changed == 1)
}

/// 幂等写入单向好友行（`ON CONFLICT DO NOTHING`）；双向由接受流程调用两次。
/// SQL 收敛到 [`wxlike_relations::friend::ensure_friend_via`]。
pub(crate) async fn ensure_friend(
    c: &StorageConnection,
    user_id: &str,
    friend_id: &str,
    source: &str,
    now: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend::ensure_friend_via(&exec, user_id, friend_id, source, now)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 收件箱：pending 申请，创建时间倒序（无 LIMIT）。SQL 收敛到
/// [`wxlike_relations::friend_read::incoming_friend_requests_via`]。
pub(crate) async fn incoming_requests(
    c: &StorageConnection,
    me: &str,
) -> Result<Vec<RequestRecord>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let rows = wxlike_relations::friend_read::incoming_friend_requests_via(&exec, me)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(rows.into_iter().map(request_record_from).collect())
}

/// 发件箱：全部状态申请，创建时间倒序（无状态过滤、无 LIMIT）。SQL 收敛到
/// [`wxlike_relations::friend_read::outgoing_friend_requests_via`]。
pub(crate) async fn outgoing_requests(
    c: &StorageConnection,
    me: &str,
) -> Result<Vec<RequestRecord>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let rows = wxlike_relations::friend_read::outgoing_friend_requests_via(&exec, me)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(rows.into_iter().map(request_record_from).collect())
}

/// 好友通讯录列表（复杂读模型，**刻意保留在平台 repo，不下沉薄 via**）。
///
/// 未迁原因（#571 方向 3 评估）：① JOIN 的对方资料表按方言切换——SQLite 物理表
/// `users(id)`、PG 物理表 `identity_user(user_id)`，属平台 identity 专属表，
/// `RelExec` 端口不暴露方言、relations 规范 schema 也不拥有该表；② 行映射含
/// `tags` JSON 文本 `unwrap_or([])` 兜底与 12 列平台 [`FriendRecord`] 投影，
/// 不是可逐字等价搬运的薄查询。若未来要下沉，需先在端口层引入方言/资料表抽象与
/// 等价测试。下方 SQL 语义、参数顺序、`ORDER BY f.created_at` 与 NULL/空串映射保持不变。
pub(crate) async fn friends(c: &StorageConnection, me: &str) -> Result<Vec<FriendRecord>> {
    // 一次 JOIN 带出对方昵称/头像/签名/性别/地区，客户端无需再逐行调
    // GET /api/profile/{id}（消除 N+1）。LEFT JOIN 保证对方账号被注销时
    // 好友关系行仍返回，资料字段退化为空串。
    //
    // 隐私：SELECT 列表刻意不含 phone——手机号只在本人 profile 返回。
    // SQLite 物理表 users(id)，PG 物理表 identity_user(user_id)，按方言选表。
    let (users_table, users_id_col) = match c.dialect() {
        StorageDialect::Sqlite => ("users", "id"),
        StorageDialect::Postgres => ("identity_user", "user_id"),
    };
    let sql = format!(
        "SELECT f.friend_id, f.remark, f.source, f.created_at, f.starred, f.tags, f.friend_group, u.name, u.avatar, u.signature, u.gender, u.region FROM friends f LEFT JOIN {users_table} u ON u.{users_id_col} = f.friend_id WHERE f.user_id = ?1 ORDER BY f.created_at"
    );
    let stmt = c.prepare(&sql)?;
    let rows = stmt
        .query_map(params![me], |r| {
            Ok(FriendRecord {
                friend_id: r.get(0)?,
                remark: r.get(1)?,
                source: r.get(2)?,
                created_at: r.get(3)?,
                starred: r.get::<_, i64>(4)? != 0,
                tags: serde_json::from_str(&r.get::<_, String>(5)?)
                    .unwrap_or(serde_json::json!([])),
                friend_group: r.get(6)?,
                nickname: r.get(7)?,
                avatar: r.get(8)?,
                signature: r.get(9)?,
                gender: r.get(10)?,
                region: r.get(11)?,
            })
        })
        .await?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

/// 单方向好友行存在判断（`a → b` 一行即 true；**不是**双向互友判定）。
/// SQL 收敛到 [`wxlike_relations::friend_read::friend_exists_via`]。注意与
/// [`wxlike_relations::friend::mutual_friends_via`]（双向 COUNT==2）区分：平台
/// 移除好友前的方向预检、陌生人首条消息短路都用本函数。
pub(crate) async fn are_friends(c: &StorageConnection, a: &str, b: &str) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend_read::friend_exists_via(&exec, a, b)
        .await
        .map_err(Into::into)
}

/// 更新某方向好友备注，返回是否命中（调用方据 `false` 转 NotFound）。
/// SQL 收敛到 [`wxlike_relations::friend::set_friend_remark_via`]。
pub(crate) async fn set_remark(
    c: &StorageConnection,
    me: &str,
    friend: &str,
    remark: &str,
) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let changed = wxlike_relations::friend::set_friend_remark_via(&exec, remark, me, friend)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(changed == 1)
}

/// 按方向删除好友行（单向；双向由移除流程调用两次，忽略行数）。
/// SQL 收敛到 [`wxlike_relations::friend::delete_friend_via`]。
pub(crate) async fn delete_friend(
    c: &StorageConnection,
    user_id: &str,
    friend_id: &str,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend::delete_friend_via(&exec, user_id, friend_id)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 增量拉取 `seq > since` 的通讯录变更（`ORDER BY seq LIMIT ?3`）。
/// 保留在平台 repo，原因见 [`log`]：`contact_log` 为平台同步专属表。
pub(crate) async fn changes(
    c: &StorageConnection,
    me: &str,
    since: i64,
    limit: i64,
) -> Result<Vec<ChangeRecord>> {
    let stmt = c.prepare(
        "SELECT seq, subject_id, kind, changed_at FROM contact_log WHERE user_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
    )?;
    let rows = stmt
        .query_map(params![me, since, limit], |r| {
            Ok(ChangeRecord {
                seq: r.get(0)?,
                subject_id: r.get(1)?,
                kind: r.get(2)?,
                changed_at: r.get(3)?,
            })
        })
        .await?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

/// 当前最大变更序号（无记录时为 0），供客户端初始化游标。
/// 保留在平台 repo，原因见 [`log`]。
pub(crate) async fn changes_head(c: &StorageConnection, me: &str) -> Result<i64> {
    let seq = c
        .query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM contact_log WHERE user_id = ?1",
            params![me],
            |r| r.get(0),
        )
        .await?;
    Ok(seq)
}

#[cfg(test)]
mod pg_tests {
    use super::{
        accept_request, changes, changes_head, ensure_friend, friends, incoming_requests,
        insert_request, log, request_by_pair,
    };
    use wxlike_platform::storage::{params, StorageConnection, StorageProfile};
    use wxlike_platform::Db;

    const PREFIX: &str = "pgtest-fr-";

    fn pg_db() -> Option<Db> {
        let url = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db"))
    }

    async fn cleanup(conn: &StorageConnection) {
        for sql in [
            "DELETE FROM contact_log WHERE user_id LIKE ?1",
            "DELETE FROM friends WHERE user_id LIKE ?1 OR friend_id LIKE ?1",
            "DELETE FROM friend_requests WHERE from_uid LIKE ?1 OR to_uid LIKE ?1",
            "DELETE FROM identity_user WHERE user_id LIKE ?1",
        ] {
            conn.execute(sql, params![format!("{PREFIX}%")])
                .await
                .expect("cleanup friends");
        }
    }

    /// 原生 PG 读写：contact_log 游标增量、friends 列表 JOIN identity_user 投影、
    /// 星标/标签/分组局部更新，以及好友申请按对查询/收件箱/接受。
    #[tokio::test]
    async fn postgres_friends_changes_list_meta_and_request_flow() {
        let Some(db) = pg_db() else { return };
        let conn = db.acquire();
        cleanup(&conn).await;

        let me = format!("{PREFIX}me");
        let pal = format!("{PREFIX}pal");

        // 通讯录变更日志：全局 IDENTITY seq，按用户过滤 + 游标增量。
        log(&conn, &me, &pal, "friend.add", 100)
            .await
            .expect("log add");
        log(&conn, &me, "pgtest-fr-x", "friend.remove", 200)
            .await
            .expect("log remove");
        let head = changes_head(&conn, &me).await.expect("head");
        assert!(head > 0);
        let all = changes(&conn, &me, 0, 10).await.expect("changes");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].subject_id, pal);
        let since = changes(&conn, &me, all[0].seq, 10)
            .await
            .expect("changes since");
        assert_eq!(since.len(), 1);
        assert_eq!(since[0].kind, "friend.remove");

        // 好友列表：PG 分支 JOIN identity_user 取昵称等资料列。
        conn.execute(
            "INSERT INTO identity_user(user_id, name, pw_hash, created_at) VALUES(?1, ?2, ?3, ?4)",
            params![pal, "PG 好友", "phc", 1_i64],
        )
        .await
        .expect("seed pal");
        ensure_friend(&conn, &me, &pal, "manual", 100)
            .await
            .expect("ensure friend");
        let list = friends(&conn, &me).await.expect("friends");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].friend_id, pal);
        assert_eq!(list[0].nickname, "PG 好友");
        assert!(!list[0].starred);
        assert_eq!(list[0].tags, serde_json::json!([]));

        // 局部元数据更新（COALESCE 保留未传字段）：星标/标签/分组。
        crate::relations_mount::repo::relations::patch_friend_meta(
            &conn,
            &me,
            &pal,
            Some(1),
            Some(r#"["vip"]"#.to_string()),
            Some("同事".to_string()),
        )
        .await
        .expect("patch meta");
        let list2 = friends(&conn, &me).await.expect("friends2");
        assert_eq!(list2.len(), 1);
        assert!(list2[0].starred);
        assert_eq!(list2[0].friend_group, "同事");
        assert_eq!(list2[0].tags, serde_json::json!(["vip"]));

        // 好友申请：按对查 pending、收件箱、条件接受。
        let req_id = format!("{PREFIX}req1");
        insert_request(&conn, &req_id, &me, &pal, "hi", 300)
            .await
            .expect("insert request");
        let pair = request_by_pair(&conn, &me, &pal)
            .await
            .expect("pair")
            .expect("some");
        assert_eq!(pair.0, req_id);
        assert_eq!(pair.1, "pending");
        let incoming = incoming_requests(&conn, &pal).await.expect("incoming");
        assert_eq!(incoming.len(), 1);
        assert_eq!(incoming[0].message, "hi");
        assert!(accept_request(&conn, &req_id).await.expect("accept"));
        let pair_after = request_by_pair(&conn, &me, &pal)
            .await
            .expect("pair after")
            .expect("some");
        assert_eq!(pair_after.1, "accepted");

        cleanup(&conn).await;
    }
}
