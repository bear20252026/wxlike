//! 陌生人消息请求箱与「允许陌生人发起」开关（#571 方向 3）。
//!
//! 平台 `repo/relations.rs` 里 `message_requests` 的 insert/query/supersede/
//! decide/accepted 判定与 `user_settings.allow_strangers` 的 get/set（含 UPSERT）
//! 原本是平台手写 SQL。本模块把**SQL 文本、参数顺序、状态机谓词与排序**逐字下沉到
//! 后端中立的 [`RelExec`] 薄端口（`*_via`），SQLite 直连测试与平台
//! 平台异步 RelExec 适配器（SQLite/PG 双后端）共用同一份。
//!
//! # 等价性锚点（逐字保持平台原 SQL 语义）
//!
//! * `upsert_message_request_via` 保留 `ON CONFLICT(from_uid, to_uid, status)
//!   DO UPDATE ... WHERE message_requests.status = 'pending'`：只有 pending 行被
//!   幂等覆盖文本/时间；已 accepted/declined 的行不被改写（PG 的 ON CONFLICT DO
//!   UPDATE WHERE 同时可见目标行与 EXCLUDED，裸 status 会列名歧义，故限定表名）。
//! * 收件箱 `incoming` 只取 `status='pending'` 并按 `created_at DESC`；发件箱
//!   `outgoing` **不带状态过滤**（保留全部状态）、`LIMIT 50`、同样倒序。
//! * `decide_message_request_via` 是条件 UPDATE：`id + to_uid + status='pending'`
//!   三谓词，返回命中行数；平台据此 `ensure_updated` 把 0 行转 NotFound。
//! * `accepted_message_request_via` 只做 `status='accepted'` 的存在判断（单向许可，
//!   不做双向合并）。
//! * `allow_strangers_via` 无设置行时返回 `None`（平台域层据此默认 `true`）；
//!   `set_allow_strangers_via` 走 `ON CONFLICT(user_id) DO UPDATE` UPSERT。
//!
//! 平台域层仍保留全部编排：id 校验、文本长度、`user_exists`、拉黑前置闸门、
//! `ensure_updated` 0 行转 NotFound、HTTP 状态码/错误码/文案与 `MessageGate` 决策；
//! 本模块只执行 SQL 与行映射，不做额外判定。

use crate::exec::{RelExec, RelKind, RelParam, RelValue};
use crate::{RelError, Result};

/// 陌生人请求行的中立投影（平台侧再映射回自己的 `StrangerRequest`，字段顺序不变）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageRequest {
    pub id: String,
    pub from_uid: String,
    pub to_uid: String,
    pub text: String,
    pub status: String,
    pub created_at: i64,
}

fn read_request_row(row: Vec<RelValue>) -> Result<MessageRequest> {
    let mut it = row.into_iter();
    let id = it
        .next()
        .ok_or_else(|| RelError::Corrupt("message_requests.id"))?
        .into_text()?;
    let from_uid = it
        .next()
        .ok_or_else(|| RelError::Corrupt("message_requests.from_uid"))?
        .into_text()?;
    let to_uid = it
        .next()
        .ok_or_else(|| RelError::Corrupt("message_requests.to_uid"))?
        .into_text()?;
    let text = it
        .next()
        .ok_or_else(|| RelError::Corrupt("message_requests.text"))?
        .into_text()?;
    let status = it
        .next()
        .ok_or_else(|| RelError::Corrupt("message_requests.status"))?
        .into_text()?;
    let created_at = it
        .next()
        .ok_or_else(|| RelError::Corrupt("message_requests.created_at"))?
        .into_int()?;
    Ok(MessageRequest {
        id,
        from_uid,
        to_uid,
        text,
        status,
        created_at,
    })
}

/// 幂等写入一条 pending 陌生人请求：同 `(from_uid, to_uid, status)` 已有 pending
/// 行时更新文本与时间；其余状态行不动。返回受影响行数（正常为 1；冲突但 WHERE
/// 不满足时为 0，平台按既有语义忽略行数）。
const UPSERT_MESSAGE_REQUEST_SQL: &str =
    "INSERT INTO message_requests(id, from_uid, to_uid, text, status, created_at) \
     VALUES(?1, ?2, ?3, ?4, 'pending', ?5) \
     ON CONFLICT(from_uid, to_uid, status) DO UPDATE SET \
       text = excluded.text, created_at = excluded.created_at \
     WHERE message_requests.status = 'pending'";

/// 经 [`RelExec`] 幂等写入/覆盖一条 pending 陌生人请求；`exec` 由调用方提供
/// （rusqlite `Connection` 或平台 平台异步 RelExec 适配器）。
pub async fn upsert_message_request_via<E: RelExec + ?Sized>(
    exec: &E,
    id: &str,
    from_uid: &str,
    to_uid: &str,
    text: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        UPSERT_MESSAGE_REQUEST_SQL,
        &[
            RelParam::Text(id.to_string()),
            RelParam::Text(from_uid.to_string()),
            RelParam::Text(to_uid.to_string()),
            RelParam::Text(text.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

/// 收件箱：发给 `user` 的 pending 请求，按创建时间倒序（最近在前）。
const INCOMING_MESSAGE_REQUESTS_SQL: &str =
    "SELECT id, from_uid, to_uid, text, status, created_at \
     FROM message_requests \
     WHERE to_uid = ?1 AND status = 'pending' ORDER BY created_at DESC";

/// 经 [`RelExec`] 列出 `user` 收到的 pending 陌生人请求（`created_at DESC`）。
pub async fn incoming_message_requests_via<E: RelExec + ?Sized>(
    exec: &E,
    user: &str,
) -> Result<Vec<MessageRequest>> {
    let rows = exec
        .query_many(
            INCOMING_MESSAGE_REQUESTS_SQL,
            &[RelParam::Text(user.to_string())],
            &[
                RelKind::Text,
                RelKind::Text,
                RelKind::Text,
                RelKind::Text,
                RelKind::Text,
                RelKind::Int,
            ],
        )
        .await?;
    rows.into_iter().map(read_request_row).collect()
}

/// 发件箱：`user` 发出的全部请求（**不过滤状态**，accepted/declined 都保留），
/// 按创建时间倒序、最多 50 条。
const OUTGOING_MESSAGE_REQUESTS_SQL: &str =
    "SELECT id, from_uid, to_uid, text, status, created_at \
     FROM message_requests \
     WHERE from_uid = ?1 ORDER BY created_at DESC LIMIT 50";

/// 经 [`RelExec`] 列出 `user` 发出的陌生人请求（全状态、`created_at DESC LIMIT 50`）。
pub async fn outgoing_message_requests_via<E: RelExec + ?Sized>(
    exec: &E,
    user: &str,
) -> Result<Vec<MessageRequest>> {
    let rows = exec
        .query_many(
            OUTGOING_MESSAGE_REQUESTS_SQL,
            &[RelParam::Text(user.to_string())],
            &[
                RelKind::Text,
                RelKind::Text,
                RelKind::Text,
                RelKind::Text,
                RelKind::Text,
                RelKind::Int,
            ],
        )
        .await?;
    rows.into_iter().map(read_request_row).collect()
}

/// 条件决定一条请求：仅 `id` 命中、收件人为 `user`、且当前为 pending 的行被置为
/// `status`（平台传 `accepted`/`declined`）。返回命中行数（0 = 已被决定/越权，
/// 平台据此 `ensure_updated` 转 NotFound）。参数顺序与平台原 SQL 一致：
/// `?1=status, ?2=id, ?3=user`。
const DECIDE_MESSAGE_REQUEST_SQL: &str = "UPDATE message_requests SET status = ?1 \
     WHERE id = ?2 AND to_uid = ?3 AND status = 'pending'";

/// 经 [`RelExec`] 条件更新陌生人请求状态，返回受影响行数。
pub async fn decide_message_request_via<E: RelExec + ?Sized>(
    exec: &E,
    status: &str,
    id: &str,
    user: &str,
) -> Result<usize> {
    exec.exec(
        DECIDE_MESSAGE_REQUEST_SQL,
        &[
            RelParam::Text(status.to_string()),
            RelParam::Text(id.to_string()),
            RelParam::Text(user.to_string()),
        ],
    )
    .await
}

/// 直发许可：存在 `from_uid → to_uid` 的 accepted 请求（单向，不做双向合并）。
const ACCEPTED_MESSAGE_REQUEST_SQL: &str = "SELECT 1 FROM message_requests \
     WHERE from_uid = ?1 AND to_uid = ?2 AND status = 'accepted'";

/// 经 [`RelExec`] 判断 `from` 是否曾被 `to` 接受过陌生人请求。
pub async fn accepted_message_request_via<E: RelExec + ?Sized>(
    exec: &E,
    from_uid: &str,
    to_uid: &str,
) -> Result<bool> {
    let row = exec
        .query(
            ACCEPTED_MESSAGE_REQUEST_SQL,
            &[
                RelParam::Text(from_uid.to_string()),
                RelParam::Text(to_uid.to_string()),
            ],
            &[RelKind::Int],
        )
        .await?;
    Ok(row.is_some())
}

/// 读取用户的陌生人开关原始值：无 `user_settings` 行返回 `None`（平台域层据此默认
/// 允许）；有行返回 `allow_strangers` 的 0/1 整数。
const ALLOW_STRANGERS_SQL: &str = "SELECT allow_strangers FROM user_settings WHERE user_id = ?1";

/// 经 [`RelExec`] 读取 `user` 的 `allow_strangers`（无设置行 = `None`）。
pub async fn allow_strangers_via<E: RelExec + ?Sized>(exec: &E, user: &str) -> Result<Option<i64>> {
    let row = exec
        .query(
            ALLOW_STRANGERS_SQL,
            &[RelParam::Text(user.to_string())],
            &[RelKind::Int],
        )
        .await?;
    match row {
        Some(values) => {
            let value = values
                .into_iter()
                .next()
                .ok_or_else(|| RelError::Corrupt("user_settings.allow_strangers"))?;
            Ok(Some(value.into_int()?))
        }
        None => Ok(None),
    }
}

/// 写入用户陌生人开关（UPSERT：首次插入、重复更新 `allow_strangers`）。
const SET_ALLOW_STRANGERS_SQL: &str =
    "INSERT INTO user_settings(user_id, allow_strangers) VALUES(?1, ?2) \
     ON CONFLICT(user_id) DO UPDATE SET allow_strangers = excluded.allow_strangers";

/// 经 [`RelExec`] UPSERT `user` 的陌生人开关，返回受影响行数（正常为 1）。
pub async fn set_allow_strangers_via<E: RelExec + ?Sized>(
    exec: &E,
    user: &str,
    allow: bool,
) -> Result<usize> {
    exec.exec(
        SET_ALLOW_STRANGERS_SQL,
        &[
            RelParam::Text(user.to_string()),
            RelParam::Int(i64::from(allow)),
        ],
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;
    use rusqlite::Connection;

    fn insert_request(
        conn: &Connection,
        id: &str,
        from: &str,
        to: &str,
        text: &str,
        status: &str,
        now: i64,
    ) {
        conn.execute(
            "INSERT INTO message_requests(id, from_uid, to_uid, text, status, created_at) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![id, from, to, text, status, now],
        )
        .unwrap();
    }

    fn count_requests(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM message_requests", [], |r| r.get(0))
            .unwrap()
    }

    #[tokio::test]
    async fn upsert_pending_is_idempotent_and_supersedes_text_and_time() {
        let conn = db();
        assert_eq!(
            upsert_message_request_via(&conn, "r1", "u1", "u2", "在吗", 1_000)
                .await
                .unwrap(),
            1
        );
        // 同 from→to→pending 再次写入：不新增行，文本与时间被覆盖。
        assert_eq!(
            upsert_message_request_via(&conn, "r1-new", "u1", "u2", "再问一次", 2_000)
                .await
                .unwrap(),
            1
        );
        assert_eq!(count_requests(&conn), 1);
        let row = incoming_message_requests_via(&conn, "u2")
            .await
            .unwrap()
            .pop()
            .unwrap();
        // ON CONFLICT DO UPDATE 只覆盖 text/created_at，主键 id 保留首行值
        // （平台每次生成的新随机 id 仅用于 INSERT，冲突更新不改 id）。
        assert_eq!(row.id, "r1");
        assert_eq!(row.text, "再问一次");
        assert_eq!(row.created_at, 2_000);
        assert_eq!(row.status, "pending");
    }

    #[tokio::test]
    async fn upsert_keeps_decided_row_untouched_and_inserts_new_pending_when_status_differs() {
        let conn = db();
        insert_request(&conn, "r1", "u1", "u2", "hi", "accepted", 1_000);
        // 唯一键是 (from_uid, to_uid, status)：accepted 行与新写入的 pending 行
        // 状态键不同，不构成冲突，故新增一条 pending；已决定的 r1 文本/状态/时间不变。
        let n = upsert_message_request_via(&conn, "r2", "u1", "u2", "new", 2_000)
            .await
            .unwrap();
        assert_eq!(n, 1, "状态键不同 → 走 INSERT");
        assert_eq!(count_requests(&conn), 2);
        let (text, status, created_at): (String, String, i64) = conn
            .query_row(
                "SELECT text, status, created_at FROM message_requests WHERE id = 'r1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(text, "hi");
        assert_eq!(status, "accepted");
        assert_eq!(created_at, 1_000);
        let pending = incoming_message_requests_via(&conn, "u2").await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, "r2");
        assert_eq!(pending[0].text, "new");
        assert_eq!(pending[0].created_at, 2_000);
    }

    #[tokio::test]
    async fn decide_flips_pending_once_and_respects_recipient_and_state() {
        let conn = db();
        insert_request(&conn, "r1", "u1", "u2", "hi", "pending", 1_000);
        insert_request(&conn, "r2", "u1", "u3", "hi", "pending", 1_000);

        // 收件人 u2 接受 r1：命中 1 行。
        assert_eq!(
            decide_message_request_via(&conn, "accepted", "r1", "u2")
                .await
                .unwrap(),
            1
        );
        // 重复决定：pending 已被抢占，0 行。
        assert_eq!(
            decide_message_request_via(&conn, "declined", "r1", "u2")
                .await
                .unwrap(),
            0
        );
        // 非收件人 u3 不能决定 r1（to_uid 谓词）。
        assert_eq!(
            decide_message_request_via(&conn, "declined", "r1", "u3")
                .await
                .unwrap(),
            0
        );
        // 决定不存在的 id：0 行。
        assert_eq!(
            decide_message_request_via(&conn, "declined", "nope", "u2")
                .await
                .unwrap(),
            0
        );
        // r2 仍可被 u3 拒绝。
        assert_eq!(
            decide_message_request_via(&conn, "declined", "r2", "u3")
                .await
                .unwrap(),
            1
        );

        let status_of = |id: &str| -> String {
            conn.query_row(
                "SELECT status FROM message_requests WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(status_of("r1"), "accepted");
        assert_eq!(status_of("r2"), "declined");
    }

    #[tokio::test]
    async fn accepted_permission_is_directional() {
        let conn = db();
        insert_request(&conn, "r1", "u1", "u2", "hi", "accepted", 1_000);
        assert!(accepted_message_request_via(&conn, "u1", "u2")
            .await
            .unwrap());
        // 反向不成立（单向许可，不做双向合并）。
        assert!(!accepted_message_request_via(&conn, "u2", "u1")
            .await
            .unwrap());
        // pending / declined 不算直发许可。
        insert_request(&conn, "r2", "u3", "u2", "hi", "pending", 1_100);
        assert!(!accepted_message_request_via(&conn, "u3", "u2")
            .await
            .unwrap());
        insert_request(&conn, "r3", "u4", "u2", "hi", "declined", 1_200);
        assert!(!accepted_message_request_via(&conn, "u4", "u2")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn incoming_only_pending_desc_and_outgoing_all_statuses_limited() {
        let conn = db();
        // u2 收到：两条 pending（时间乱序）+ 一条 accepted（不应进收件箱）。
        insert_request(&conn, "r1", "u1", "u2", "a", "pending", 1_000);
        insert_request(&conn, "r2", "u3", "u2", "b", "pending", 2_000);
        insert_request(&conn, "r3", "u4", "u2", "c", "accepted", 3_000);
        let incoming = incoming_message_requests_via(&conn, "u2").await.unwrap();
        assert_eq!(incoming.len(), 2);
        assert_eq!(incoming[0].id, "r2", "created_at DESC，最近在前");
        assert_eq!(incoming[1].id, "r1");

        // u1 发出：含 pending/accepted/declined 全部状态，倒序。
        insert_request(&conn, "r4", "u1", "u5", "d", "accepted", 4_000);
        insert_request(&conn, "r5", "u1", "u6", "e", "declined", 5_000);
        let outgoing = outgoing_message_requests_via(&conn, "u1").await.unwrap();
        assert_eq!(outgoing.len(), 3, "发件箱不过滤状态");
        assert_eq!(outgoing[0].id, "r5");
        assert_eq!(outgoing[1].id, "r4");
        assert_eq!(outgoing[2].id, "r1");

        // LIMIT 50：插入 51 条不同收件人的发出请求，只返回最近 50 条。
        for i in 0..51 {
            insert_request(
                &conn,
                &format!("bulk{i:02}"),
                "u9",
                &format!("to{i:02}"),
                "x",
                "pending",
                10_000 + i,
            );
        }
        let bulk = outgoing_message_requests_via(&conn, "u9").await.unwrap();
        assert_eq!(bulk.len(), 50);
        assert_eq!(bulk[0].id, "bulk50", "倒序后第一条是最大时间戳");
    }

    #[tokio::test]
    async fn allow_strangers_defaults_absent_then_upserts_and_updates() {
        let conn = db();
        // 无设置行：None（平台域层据此默认 true）。
        assert_eq!(allow_strangers_via(&conn, "u1").await.unwrap(), None);

        // 首次写入 false：UPSERT 命中 1 行，读回 0。
        assert_eq!(
            set_allow_strangers_via(&conn, "u1", false).await.unwrap(),
            1
        );
        assert_eq!(allow_strangers_via(&conn, "u1").await.unwrap(), Some(0));

        // 重复写入 true：更新同一行（不新增），读回 1。
        assert_eq!(set_allow_strangers_via(&conn, "u1", true).await.unwrap(), 1);
        assert_eq!(allow_strangers_via(&conn, "u1").await.unwrap(), Some(1));
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM user_settings WHERE user_id = 'u1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "UPSERT 不产生第二行");

        // 用户隔离：u2 仍无设置行。
        assert_eq!(allow_strangers_via(&conn, "u2").await.unwrap(), None);
        set_allow_strangers_via(&conn, "u2", false).await.unwrap();
        assert_eq!(allow_strangers_via(&conn, "u2").await.unwrap(), Some(0));
        assert_eq!(allow_strangers_via(&conn, "u1").await.unwrap(), Some(1));
    }
}
