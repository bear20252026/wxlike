//! 仓储层（`call_signaling`）：1v1 通话信令会话的 SQL。
//!
//! 可见性 `pub(in crate::domain)`——handler 层在编译期看不到这里，绕不过去。
//! 参数一律走绑定（`params!` / `?N`），不拼用户输入进 SQL。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

/// 一行 `call_session`（与表结构逐列对应；字段声明顺序与 SELECT 列序解耦，
/// 所有构造点均按字段名赋值，故此处重排不影响读写）。
pub(in crate::domain) struct CallSessionRow {
    pub ended_at: i64,
    pub created_at: i64,
    pub state: String,
    pub kind: String,
    pub callee_id: String,
    pub caller_id: String,
    pub conv_id: String,
    pub id: String,
}

/// 用户是否存在（邀请前显式校验，避免外键报错被折成 500）。
pub(in crate::domain) fn user_exists(conn: &StorageConnection<'_>, user_id: &str) -> Result<bool> {
    let exists = conn
        .query_row(
            "SELECT 1 FROM users WHERE id = ?1 LIMIT 1",
            params![user_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some();
    Ok(exists)
}

pub(in crate::domain) fn insert_session(
    conn: &StorageConnection<'_>,
    row: &CallSessionRow,
) -> Result<()> {
    conn.execute(
        "INSERT INTO call_session(id, conv_id, caller_id, callee_id, kind, state, created_at, ended_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            row.id,
            row.conv_id,
            row.caller_id,
            row.callee_id,
            row.kind,
            row.state,
            row.created_at,
            row.ended_at
        ],
    )?;
    Ok(())
}

pub(in crate::domain) fn get_session(
    conn: &StorageConnection<'_>,
    id: &str,
) -> Result<Option<CallSessionRow>> {
    conn.query_row(
        "SELECT id, conv_id, caller_id, callee_id, kind, state, created_at, ended_at FROM call_session WHERE id = ?1",
        params![id],
        |r| {
            Ok(CallSessionRow {
                id: r.get(0)?,
                conv_id: r.get(1)?,
                caller_id: r.get(2)?,
                callee_id: r.get(3)?,
                kind: r.get(4)?,
                state: r.get(5)?,
                created_at: r.get(6)?,
                ended_at: r.get(7)?,
            })
        },
    )
    .optional()
}

/// 条件推进状态：仅当当前状态等于 `expected` 时更新，返回受影响行数。
/// 并发/重复动作撞车时 `changed == 0`，由域层折成冲突。
pub(in crate::domain) fn advance_state(
    conn: &StorageConnection<'_>,
    id: &str,
    expected: &str,
    next: &str,
    ended_at: i64,
) -> Result<usize> {
    conn.execute(
        "UPDATE call_session SET state = ?1, ended_at = ?2 WHERE id = ?3 AND state = ?4",
        params![next, ended_at, id, expected],
    )
}
