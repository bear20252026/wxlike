//! 通知收件箱（search-v1）：业务写同事务插入，dedupe_key 部分唯一索引去重，
//! read_at 是服务端列、跨端共享；已读推进限定本人（up_to_seq 含 或 ids≤200）。

use rusqlite::{params, Connection, Transaction};
use serde_json::{json, Value};

use crate::error::{ContentError, Result};
use crate::Content;

/// 在业务事务内插入一条通知（dedupe_key 冲突时静默忽略，不刷屏）。
///
/// `seq` 按用户单调递增；调用方必须持有事务，保证「业务写 + 通知」同提交。
pub(crate) fn notify_in_tx(
    tx: &Transaction,
    user_id: &str,
    kind: &str,
    actor_id: &str,
    target_kind: &str,
    target_id: &str,
    text: &str,
    dedupe_key: &str,
) -> Result<()> {
    let seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq),0)+1 FROM notifications WHERE user_id=?1",
        params![user_id],
        |r| r.get(0),
    )?;
    let id = crate::new_id("ntf");
    tx.execute(
        "INSERT OR IGNORE INTO notifications
            (id,user_id,seq,kind,actor_id,target_kind,target_id,text,dedupe_key,read_at,created_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,NULL,?10)",
        params![
            id,
            user_id,
            seq,
            kind,
            actor_id,
            target_kind,
            target_id,
            text,
            dedupe_key,
            crate::now_ms_global()
        ],
    )?;
    Ok(())
}

/// 通知列表（before_seq 游标，倒序）+ unread_count。
impl Content {
    pub fn notifications_list(
        &self,
        user: &str,
        before_seq: Option<i64>,
        limit: i64,
    ) -> Result<Value> {
        let conn = self.lock();
        let limit = limit.clamp(1, 100);
        let mut stmt = conn.prepare(
            "SELECT id,seq,kind,actor_id,target_kind,target_id,text,read_at,created_at
             FROM notifications WHERE user_id=?1 AND (?2 IS NULL OR seq < ?2)
             ORDER BY seq DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![user, before_seq, limit], |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "seq": r.get::<_, i64>(1)?,
                "kind": r.get::<_, String>(2)?,
                "actor_id": r.get::<_, String>(3)?,
                "target_kind": r.get::<_, String>(4)?,
                "target_id": r.get::<_, String>(5)?,
                "text": r.get::<_, String>(6)?,
                "read_at": r.get::<_, Option<i64>>(7)?,
                "created_at": r.get::<_, i64>(8)?,
            }))
        })?;
        let items: Vec<Value> = rows.collect::<rusqlite::Result<_>>()?;
        let unread = unread_count(&conn, user)?;
        let next_cursor = items.last().and_then(|v| v["seq"].as_i64());
        Ok(json!({
            "items": items,
            "next_cursor": next_cursor,
            "has_more": items.len() as i64 == limit,
            "unread_count": unread,
            "snapshot_version": crate::now_ms_global(),
        }))
    }

    /// 已读推进：up_to_seq（含）或 ids 列表（≤200）；返回 updated 与最新 unread_count。
    pub fn notifications_read(
        &self,
        user: &str,
        up_to_seq: Option<i64>,
        ids: &[String],
    ) -> Result<Value> {
        if ids.len() > 200 {
            return Err(ContentError::BadInput("ids 单次最多 200 条".into()));
        }
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let now = crate::now_ms_global();
        let mut updated = 0i64;
        if let Some(seq) = up_to_seq {
            updated = tx.execute(
                "UPDATE notifications SET read_at=?1 WHERE user_id=?2 AND read_at IS NULL AND seq<=?3",
                params![now, user, seq],
            )? as i64;
        } else if !ids.is_empty() {
            for id in ids {
                updated += tx.execute(
                    "UPDATE notifications SET read_at=?1 WHERE user_id=?2 AND id=?3 AND read_at IS NULL",
                    params![now, user, id],
                )? as i64;
            }
        } else {
            return Err(ContentError::BadInput("必须提供 up_to_seq 或 ids".into()));
        }
        tx.commit()?;
        let unread = unread_count(&conn, user)?;
        Ok(json!({ "updated": updated, "unread_count": unread, "snapshot_version": now }))
    }
}

fn unread_count(conn: &Connection, user: &str) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM notifications WHERE user_id=?1 AND read_at IS NULL",
        params![user],
        |r| r.get(0),
    )?)
}
