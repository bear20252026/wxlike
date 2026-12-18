//! **仓储层**（`friends`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection, StorageDialect};

use crate::domain::friends::{FriendRecord, RequestRecord};

/// 增量通讯录变更行。
pub(in crate::domain) struct ChangeRecord {
    pub seq: i64,
    pub subject_id: String,
    pub kind: String,
    pub changed_at: i64,
}

fn request_record(row: &crate::storage::StorageRow<'_>) -> Result<RequestRecord> {
    Ok(RequestRecord {
        id: row.get(0)?,
        from_uid: row.get(1)?,
        to_uid: row.get(2)?,
        message: row.get(3)?,
        status: row.get(4)?,
        created_at: row.get(5)?,
    })
}

/// Appends one address-book change for `user` about `subject`.
pub(in crate::domain) fn log(
    c: &StorageConnection<'_>,
    user: &str,
    subject: &str,
    kind: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO contact_log(user_id, subject_id, kind, changed_at) VALUES(?1, ?2, ?3, ?4)",
        params![user, subject, kind, now],
    )?;
    Ok(())
}

pub(in crate::domain) use crate::domain::repo::users::user_exists;

/// 同一对 (from, to) 只保留一条申请；返回已有 id 与状态。
pub(in crate::domain) fn request_by_pair(
    c: &StorageConnection<'_>,
    from_uid: &str,
    to_uid: &str,
) -> Result<Option<(String, String)>> {
    let row = c
        .query_row(
            "SELECT id, status FROM friend_requests WHERE from_uid = ?1 AND to_uid = ?2",
            params![from_uid, to_uid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row)
}

/// 新建 pending 好友申请。SQL 收敛到
/// [`wxlike_relations::friend::insert_friend_request_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；重复申请判定与双向通讯录日志仍在平台域层。
pub(in crate::domain) fn insert_request(
    c: &StorageConnection<'_>,
    id: &str,
    from_uid: &str,
    to_uid: &str,
    message: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::insert_friend_request_via(&exec, id, from_uid, to_uid, message, now)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

/// 重开申请（平台口径：无条件置回 pending，不校验旧状态）。SQL 收敛到
/// [`wxlike_relations::friend::reopen_friend_request_via`]。
pub(in crate::domain) fn reopen_request(
    c: &StorageConnection<'_>,
    id: &str,
    message: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::reopen_friend_request_via(&exec, id, message, now)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn request_by_id(
    c: &StorageConnection<'_>,
    req_id: &str,
) -> Result<Option<RequestRecord>> {
    let row = c
        .query_row(
            "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests WHERE id = ?1",
            params![req_id],
            request_record,
        )
        .optional()?;
    Ok(row)
}

/// 条件接受申请：仅 pending 行被置为 accepted，返回是否命中（并发抢占由调用方
/// 据 `false` 转 Conflict）。SQL 收敛到
/// [`wxlike_relations::friend::accept_friend_request_via`]。
pub(in crate::domain) fn accept_request(c: &StorageConnection<'_>, req_id: &str) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let changed = wxlike_relations::friend::accept_friend_request_via(&exec, req_id)
        .map_err(crate::error::PlatformError::from)?;
    Ok(changed == 1)
}

/// 条件拒绝申请：仅 pending 行被置为平台口径的 `declined`（非富命令的 `rejected`）。
/// SQL 收敛到 [`wxlike_relations::friend::decline_friend_request_via`]。
pub(in crate::domain) fn decline_request(c: &StorageConnection<'_>, req_id: &str) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let changed = wxlike_relations::friend::decline_friend_request_via(&exec, req_id)
        .map_err(crate::error::PlatformError::from)?;
    Ok(changed == 1)
}

/// 幂等写入单向好友行（`ON CONFLICT DO NOTHING`）；双向由接受流程调用两次。
/// SQL 收敛到 [`wxlike_relations::friend::ensure_friend_via`]。
pub(in crate::domain) fn ensure_friend(
    c: &StorageConnection<'_>,
    user_id: &str,
    friend_id: &str,
    source: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::ensure_friend_via(&exec, user_id, friend_id, source, now)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn incoming_requests(
    c: &StorageConnection<'_>,
    me: &str,
) -> Result<Vec<RequestRecord>> {
    let stmt = c.prepare(
        "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests WHERE to_uid = ?1 AND status = 'pending' ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map(params![me], request_record)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

pub(in crate::domain) fn outgoing_requests(
    c: &StorageConnection<'_>,
    me: &str,
) -> Result<Vec<RequestRecord>> {
    let stmt = c.prepare(
        "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests WHERE from_uid = ?1 ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map(params![me], request_record)?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

pub(in crate::domain) fn friends(c: &StorageConnection<'_>, me: &str) -> Result<Vec<FriendRecord>> {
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
    let rows = stmt.query_map(params![me], |r| {
        Ok(FriendRecord {
            friend_id: r.get(0)?,
            remark: r.get(1)?,
            source: r.get(2)?,
            created_at: r.get(3)?,
            starred: r.get::<_, i64>(4)? != 0,
            tags: serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or(serde_json::json!([])),
            friend_group: r.get(6)?,
            nickname: r.get(7)?,
            avatar: r.get(8)?,
            signature: r.get(9)?,
            gender: r.get(10)?,
            region: r.get(11)?,
        })
    })?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

pub(in crate::domain) fn are_friends(c: &StorageConnection<'_>, a: &str, b: &str) -> Result<bool> {
    let hit = c
        .query_row(
            "SELECT 1 FROM friends WHERE user_id = ?1 AND friend_id = ?2",
            params![a, b],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    Ok(hit.is_some())
}

/// 更新某方向好友备注，返回是否命中（调用方据 `false` 转 NotFound）。
/// SQL 收敛到 [`wxlike_relations::friend::set_friend_remark_via`]。
pub(in crate::domain) fn set_remark(
    c: &StorageConnection<'_>,
    me: &str,
    friend: &str,
    remark: &str,
) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let changed = wxlike_relations::friend::set_friend_remark_via(&exec, remark, me, friend)
        .map_err(crate::error::PlatformError::from)?;
    Ok(changed == 1)
}

/// 按方向删除好友行（单向；双向由移除流程调用两次，忽略行数）。
/// SQL 收敛到 [`wxlike_relations::friend::delete_friend_via`]。
pub(in crate::domain) fn delete_friend(
    c: &StorageConnection<'_>,
    user_id: &str,
    friend_id: &str,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::delete_friend_via(&exec, user_id, friend_id)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

pub(in crate::domain) fn changes(
    c: &StorageConnection<'_>,
    me: &str,
    since: i64,
    limit: i64,
) -> Result<Vec<ChangeRecord>> {
    let stmt = c.prepare(
        "SELECT seq, subject_id, kind, changed_at FROM contact_log WHERE user_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![me, since, limit], |r| {
        Ok(ChangeRecord {
            seq: r.get(0)?,
            subject_id: r.get(1)?,
            kind: r.get(2)?,
            changed_at: r.get(3)?,
        })
    })?;
    rows.collect::<std::result::Result<Vec<_>, _>>()
}

pub(in crate::domain) fn changes_head(c: &StorageConnection<'_>, me: &str) -> Result<i64> {
    let seq = c.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM contact_log WHERE user_id = ?1",
        params![me],
        |r| r.get(0),
    )?;
    Ok(seq)
}
