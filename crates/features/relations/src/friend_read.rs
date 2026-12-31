//! 平台 `repo/friends.rs` 读路径的薄执行端口（#571 方向 3）。
//!
//! 写路径端口（申请/接受/拒绝/建好友行/备注/删除/拉黑）在 [`crate::friend`]；
//! 本模块只收敛**读查询**：好友申请的按对/按 id/收件箱/发件箱，以及单方向好友行
//! 存在判断。SQL 文本、参数顺序、排序与 NULL/Option 映射逐字保留平台原查询，只把
//! 执行通道换成 [`RelExec`]（SQLite 直连测试与平台 平台异步 RelExec 适配器 双后端共用）。
//!
//! 刻意放在独立模块而非追加进 `friend.rs`：`friend.rs` 已是超大热文件，方向 2 等
//! 并行线也在改它；新模块只在 `lib.rs` 追加一行 `pub mod`，降低合并冲突面。
//!
//! # 等价性锚点
//!
//! * 申请行 `status` 保留**原文字符串**（平台口径含 `'declined'`），不经过富命令
//!   [`crate::friend::Status`] 枚举解析——该枚举只认 pending/accepted/rejected/
//!   cancelled，会把平台的 `declined` 误判成坏行。
//! * `incoming_friend_requests_via` 只取 `status='pending'`、`created_at DESC`、
//!   **无 LIMIT**（区别于富命令 [`crate::friend::incoming`] 的带 limit 版本）。
//! * `outgoing_friend_requests_via` **不带状态过滤、无 LIMIT**（发送方要看 declined
//!   等终态），`created_at DESC`。
//! * [`friend_exists_via`] 是**单方向**存在判断（`user_id=?1 AND friend_id=?2`
//!   命中一行），与 [`crate::friend::mutual_friends_via`] 的双向 `COUNT == 2`
//!   语义不同；平台移除好友前的方向预检、陌生人首条消息短路都用前者。
//!
//! 平台域层仍负责行→`RequestRecord` 的类型搬运与 HTTP 编排；本模块不做额外判定/审计。

use crate::exec::{RelExec, RelKind, RelParam, RelValue};
use crate::{RelError, Result};

/// 平台 `friend_requests` 薄读行：六列原文，`status` 不做枚举转换。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendRequestRow {
    pub id: String,
    pub from_uid: String,
    pub to_uid: String,
    pub message: String,
    pub status: String,
    pub created_at: i64,
}

fn read_friend_request_row(row: Vec<RelValue>) -> Result<FriendRequestRow> {
    let mut it = row.into_iter();
    let id = it
        .next()
        .ok_or_else(|| RelError::Corrupt("friend_requests.id"))?
        .into_text()?;
    let from_uid = it
        .next()
        .ok_or_else(|| RelError::Corrupt("friend_requests.from_uid"))?
        .into_text()?;
    let to_uid = it
        .next()
        .ok_or_else(|| RelError::Corrupt("friend_requests.to_uid"))?
        .into_text()?;
    let message = it
        .next()
        .ok_or_else(|| RelError::Corrupt("friend_requests.message"))?
        .into_text()?;
    let status = it
        .next()
        .ok_or_else(|| RelError::Corrupt("friend_requests.status"))?
        .into_text()?;
    let created_at = it
        .next()
        .ok_or_else(|| RelError::Corrupt("friend_requests.created_at"))?
        .into_int()?;
    Ok(FriendRequestRow {
        id,
        from_uid,
        to_uid,
        message,
        status,
        created_at,
    })
}

/// 同一对 `(from_uid, to_uid)` 的申请 id 与状态（平台 `request_by_pair`）。
const FRIEND_REQUEST_BY_PAIR_SQL: &str =
    "SELECT id, status FROM friend_requests WHERE from_uid = ?1 AND to_uid = ?2";

/// 经 [`RelExec`] 按方向查一对申请，返回 `(id, status)`；无行返回 `None`。
pub async fn friend_request_by_pair_via<E: RelExec + ?Sized>(
    exec: &E,
    from_uid: &str,
    to_uid: &str,
) -> Result<Option<(String, String)>> {
    let row = exec
        .query(
            FRIEND_REQUEST_BY_PAIR_SQL,
            &[
                RelParam::Text(from_uid.to_string()),
                RelParam::Text(to_uid.to_string()),
            ],
            &[RelKind::Text, RelKind::Text],
        )
        .await?;
    match row {
        Some(values) => {
            let mut it = values.into_iter();
            let id = it
                .next()
                .ok_or_else(|| RelError::Corrupt("friend_requests.id"))?
                .into_text()?;
            let status = it
                .next()
                .ok_or_else(|| RelError::Corrupt("friend_requests.status"))?
                .into_text()?;
            Ok(Some((id, status)))
        }
        None => Ok(None),
    }
}

/// 按 id 取整条申请（平台 `request_by_id`）。
const FRIEND_REQUEST_BY_ID_SQL: &str =
    "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests WHERE id = ?1";

/// 经 [`RelExec`] 按 id 取申请行；无行返回 `None`。
pub async fn friend_request_by_id_via<E: RelExec + ?Sized>(
    exec: &E,
    req_id: &str,
) -> Result<Option<FriendRequestRow>> {
    let row = exec
        .query(
            FRIEND_REQUEST_BY_ID_SQL,
            &[RelParam::Text(req_id.to_string())],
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
    row.map(read_friend_request_row).transpose()
}

/// 收件箱：`to_uid = me` 且 pending，按创建时间倒序（平台 `incoming_requests`，
/// **无 LIMIT**，与富命令 [`crate::friend::incoming`] 的带 limit 版本不同）。
const INCOMING_FRIEND_REQUESTS_SQL: &str =
    "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests \
     WHERE to_uid = ?1 AND status = 'pending' ORDER BY created_at DESC";

/// 经 [`RelExec`] 列出 `me` 收到的 pending 好友申请（`created_at DESC`，无上限）。
pub async fn incoming_friend_requests_via<E: RelExec + ?Sized>(
    exec: &E,
    me: &str,
) -> Result<Vec<FriendRequestRow>> {
    let rows = exec
        .query_many(
            INCOMING_FRIEND_REQUESTS_SQL,
            &[RelParam::Text(me.to_string())],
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
    rows.into_iter().map(read_friend_request_row).collect()
}

/// 发件箱：`from_uid = me` 的全部状态申请，按创建时间倒序（平台 `outgoing_requests`，
/// **不带状态过滤、无 LIMIT**——发送方需要看到 declined 等终态）。
const OUTGOING_FRIEND_REQUESTS_SQL: &str =
    "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests \
     WHERE from_uid = ?1 ORDER BY created_at DESC";

/// 经 [`RelExec`] 列出 `me` 发出的全部好友申请（`created_at DESC`，全状态、无上限）。
pub async fn outgoing_friend_requests_via<E: RelExec + ?Sized>(
    exec: &E,
    me: &str,
) -> Result<Vec<FriendRequestRow>> {
    let rows = exec
        .query_many(
            OUTGOING_FRIEND_REQUESTS_SQL,
            &[RelParam::Text(me.to_string())],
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
    rows.into_iter().map(read_friend_request_row).collect()
}

/// 单方向好友行存在判断（平台 `are_friends`：`user_id=?1 AND friend_id=?2` 命中
/// 即 true）。与 [`crate::friend::mutual_friends_via`] 的双向 `COUNT == 2` 语义不同：
/// 平台移除好友前的方向预检、陌生人首条消息的 `are_friends` 短路都用这一条。
const FRIEND_EXISTS_SQL: &str = "SELECT 1 FROM friends WHERE user_id = ?1 AND friend_id = ?2";

/// 经 [`RelExec`] 判断某方向好友行是否存在（单向，不做双向合并）。
pub async fn friend_exists_via<E: RelExec + ?Sized>(
    exec: &E,
    user_id: &str,
    friend_id: &str,
) -> Result<bool> {
    let row = exec
        .query(
            FRIEND_EXISTS_SQL,
            &[
                RelParam::Text(user_id.to_string()),
                RelParam::Text(friend_id.to_string()),
            ],
            &[RelKind::Int],
        )
        .await?;
    Ok(row.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friend::{ensure_friend_via, mutual_friends_via};
    use crate::testing::db;

    #[tokio::test]
    async fn friend_request_read_vias_keep_platform_raw_status_order_and_direction() {
        let conn = db();
        // 直接种行以精确控制状态/时间戳（读端口不做状态机转换）。
        let seed = |id: &str, from: &str, to: &str, msg: &str, status: &str, now: i64| {
            conn.execute(
                "INSERT INTO friend_requests(id, from_uid, to_uid, message, status, created_at) \
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![id, from, to, msg, status, now],
            )
            .unwrap();
        };
        seed("r1", "u1", "u2", "m1", "pending", 1_000);
        seed("r2", "u1", "u3", "m2", "declined", 2_000);
        seed("r3", "u2", "u1", "m3", "accepted", 3_000);
        seed("r4", "u3", "u2", "m4", "pending", 4_000);
        seed("r5", "u5", "u2", "m5", "pending", 5_000);

        // by_pair：返回 id+原始状态（含平台口径 declined），无行 None。
        assert_eq!(
            friend_request_by_pair_via(&conn, "u1", "u2").await.unwrap(),
            Some(("r1".to_string(), "pending".to_string()))
        );
        assert_eq!(
            friend_request_by_pair_via(&conn, "u1", "u3").await.unwrap(),
            Some(("r2".to_string(), "declined".to_string()))
        );
        assert_eq!(
            friend_request_by_pair_via(&conn, "u9", "u9").await.unwrap(),
            None
        );

        // by_id：六列原文搬运，declined 不被富命令 Status 枚举判坏。
        let r2 = friend_request_by_id_via(&conn, "r2")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r2.id, "r2");
        assert_eq!(r2.from_uid, "u1");
        assert_eq!(r2.to_uid, "u3");
        assert_eq!(r2.message, "m2");
        assert_eq!(r2.status, "declined");
        assert_eq!(r2.created_at, 2_000);
        assert!(friend_request_by_id_via(&conn, "missing")
            .await
            .unwrap()
            .is_none());

        // 收件箱：仅 pending 且 to_uid=u2，created_at DESC（r5,r4,r1），无 LIMIT。
        let incoming = incoming_friend_requests_via(&conn, "u2").await.unwrap();
        assert_eq!(
            incoming.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["r5", "r4", "r1"]
        );
        assert!(incoming.iter().all(|r| r.status == "pending"));

        // 发件箱：from_uid=u1 全状态（pending+declined），created_at DESC（r2,r1）。
        let outgoing = outgoing_friend_requests_via(&conn, "u1").await.unwrap();
        assert_eq!(
            outgoing.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            vec!["r2", "r1"]
        );
        assert_eq!(outgoing[0].status, "declined", "发件箱保留终态");
        // u2 发出的 accepted 行也在发件箱（不过滤状态）。
        let out_u2 = outgoing_friend_requests_via(&conn, "u2").await.unwrap();
        assert_eq!(out_u2.len(), 1);
        assert_eq!(out_u2[0].id, "r3");

        // 单向好友存在判断：只写 u1→u2 一行时，正向 true、反向 false、双向互友 false。
        assert_eq!(
            ensure_friend_via(&conn, "u1", "u2", "request", 6_000)
                .await
                .unwrap(),
            1
        );
        assert!(friend_exists_via(&conn, "u1", "u2").await.unwrap());
        assert!(!friend_exists_via(&conn, "u2", "u1").await.unwrap());
        assert!(!mutual_friends_via(&conn, "u1", "u2").await.unwrap());
        // 补反向行后双向互友成立。
        assert_eq!(
            ensure_friend_via(&conn, "u2", "u1", "request", 6_100)
                .await
                .unwrap(),
            1
        );
        assert!(friend_exists_via(&conn, "u2", "u1").await.unwrap());
        assert!(mutual_friends_via(&conn, "u1", "u2").await.unwrap());
    }
}
