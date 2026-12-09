//! 会话管理桌面侧扩展（G03 桌面三块之二：会话管理）。
//!
//! 语义分开（任务硬要求）：
//! * **本地删除** [`MessageStore::session_delete_local`]：只影响本机用户的会话列表，
//!   消息仍在服务端信箱与本地历史库；进入 [`DELETE_RECOVER_WINDOW_MS`] 恢复窗口，
//!   窗口内可 [`MessageStore::session_restore_local`] 恢复，过期由
//!   [`MessageStore::session_purge_expired_local_deletes`] 物理清墓碑。
//! * **全端删除** [`MessageStore::delete_conversation`]（G03-03 既有）：软删会话投影
//!   并发 `conversation.deleted` / `search.index.remove` / `attachment.release` 域事件，
//!   权限由调用方（服务端/桥）裁决；本模块不重复实现。
//! * **置顶/免打扰/归档**复用 G03-03 的 `conversation_pref`（跨端偏好，同值幂等不升 version）。
//! * **标记未读**是本机视图状态（`session_unread_flag`），不回写共享 `read_cursor`，
//!   避免一台设备标记未读把其他设备的已读游标回退；已读时清除标记。
//!
//! 所有写操作幂等：重复同值不产生新状态/新事件；批量操作逐条返回结果，
//! 部分失败不伪装成整批成功（前端据此回滚/提示，不做假乐观）。

use rusqlite::{params, OptionalExtension as _};
use wxlike_core::tx::ConnectionTx as _;

use super::conversations::PrefField;
use super::{MailError, MessageStore, Result};

/// 本地删除后的可恢复窗口：7 天。窗口内列表默认隐藏但可在"已删除"里恢复。
pub const DELETE_RECOVER_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// 本地删除墓碑状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalDeleteState {
    pub conv_id: String,
    /// `deleted`（恢复窗口内）| `restored`（已恢复，墓碑保留作审计）。
    pub status: String,
    pub deleted_at_ms: u64,
    pub recover_until_ms: u64,
    pub restored_at_ms: Option<u64>,
}

/// 批量操作中单条结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchOpResult {
    pub conv_id: String,
    pub action: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// 批量操作汇总：逐条结果，`failed>0` 时调用方必须如实展示，不得回整批成功。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatchReport {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub results: Vec<BatchOpResult>,
}

impl BatchReport {
    fn push(&mut self, conv_id: &str, action: &str, ok: bool, error: Option<String>) {
        self.total += 1;
        if ok {
            self.succeeded += 1;
        } else {
            self.failed += 1;
        }
        self.results.push(BatchOpResult {
            conv_id: conv_id.to_string(),
            action: action.to_string(),
            ok,
            error,
        });
    }
}

impl MessageStore {
    /// 标记未读：把本机手动基线压到"最后一条之前"，保证未读至少 +1；
    /// 不触碰共享 read_cursor。重复调用以最新 head 为准（幂等覆盖）。
    pub fn session_mark_unread(&self, user: &str, conv_id: &str) -> Result<u64> {
        let now = wxlike_core::types::now_ms();
        let mut conn = self.c();
        conn.with_tx(|tx| -> Result<u64> {
            let head: Option<i64> = tx
                .query_row(
                    "SELECT last_seq FROM conversation_projection
                      WHERE conv_id = ?1 AND deleted = 0",
                    params![conv_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(head) = head else {
                return Err(MailError::BadOwner(conv_id.to_string()));
            };
            if head <= 0 {
                return Err(MailError::InvalidInput("会话还没有消息，无法标记未读"));
            }
            // 基线 = head-1：未读 = head - 基线 = 1（有新消息时自然增长）。
            let baseline = head - 1;
            tx.execute(
                "INSERT INTO session_unread_flag(user_id, conv_id, manual_unread_seq, marked_at_ms)
                 VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(user_id, conv_id) DO UPDATE SET
                   manual_unread_seq = excluded.manual_unread_seq,
                   marked_at_ms = excluded.marked_at_ms",
                params![user, conv_id, baseline, now as i64],
            )?;
            Ok((head - baseline) as u64)
        })
    }

    /// 清除手动未读标记（标记已读时调用）。幂等：无标记也算成功。
    pub fn session_clear_unread_flag(&self, user: &str, conv_id: &str) -> Result<()> {
        let c = self.c();
        c.execute(
            "DELETE FROM session_unread_flag WHERE user_id = ?1 AND conv_id = ?2",
            params![user, conv_id],
        )?;
        Ok(())
    }

    /// 标记已读：推进账号读游标（单调不回退）并清除本机手动未读标记。
    pub fn session_mark_read(
        &self,
        user: &str,
        device_id: &str,
        conv_id: &str,
        seq: u64,
    ) -> Result<bool> {
        let advanced = self.read_ack(user, device_id, conv_id, seq)?;
        self.session_clear_unread_flag(user, conv_id)?;
        Ok(advanced)
    }

    /// 本地删除（可恢复窗口）。幂等：窗口内重复删除返回原墓碑，不延长窗口、
    /// 不重复发事件；窗口过期后再删视为新的一次删除。
    pub fn session_delete_local(&self, user: &str, conv_id: &str) -> Result<LocalDeleteState> {
        let now = wxlike_core::types::now_ms();
        let mut conn = self.c();
        conn.with_tx(|tx| -> Result<LocalDeleteState> {
            let existing: Option<(String, i64, i64, Option<i64>)> = tx
                .query_row(
                    "SELECT status, deleted_at_ms, recover_until_ms, restored_at_ms
                       FROM session_local_delete
                      WHERE user_id = ?1 AND conv_id = ?2",
                    params![user, conv_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            if let Some((status, deleted_at, recover_until, restored_at)) = existing {
                if status == "deleted" && recover_until > now as i64 {
                    return Ok(LocalDeleteState {
                        conv_id: conv_id.to_string(),
                        status,
                        deleted_at_ms: deleted_at as u64,
                        recover_until_ms: recover_until as u64,
                        restored_at_ms: restored_at.map(|v| v as u64),
                    });
                }
            }
            let recover_until = now + DELETE_RECOVER_WINDOW_MS;
            tx.execute(
                "INSERT INTO session_local_delete(user_id, conv_id, status, deleted_at_ms,
                                                 recover_until_ms, restored_at_ms)
                 VALUES(?1, ?2, 'deleted', ?3, ?4, NULL)
                 ON CONFLICT(user_id, conv_id) DO UPDATE SET
                   status = 'deleted',
                   deleted_at_ms = excluded.deleted_at_ms,
                   recover_until_ms = excluded.recover_until_ms,
                   restored_at_ms = NULL",
                params![user, conv_id, now as i64, recover_until as i64],
            )?;
            emit_session_event(tx, user, conv_id, "conversation.deleted_local", "{}", now)?;
            Ok(LocalDeleteState {
                conv_id: conv_id.to_string(),
                status: "deleted".into(),
                deleted_at_ms: now,
                recover_until_ms: recover_until,
                restored_at_ms: None,
            })
        })
    }

    /// 恢复本地删除。窗口内/已恢复都返回 `true`；从未删除返回 `false`（幂等 no-op）。
    pub fn session_restore_local(&self, user: &str, conv_id: &str) -> Result<bool> {
        let now = wxlike_core::types::now_ms();
        let mut conn = self.c();
        let changed = conn.with_tx(|tx| -> Result<u64> {
            let changed = tx.execute(
                "UPDATE session_local_delete
                    SET status = 'restored', restored_at_ms = ?3
                  WHERE user_id = ?1 AND conv_id = ?2 AND status = 'deleted'",
                params![user, conv_id, now as i64],
            )?;
            if changed > 0 {
                emit_session_event(tx, user, conv_id, "conversation.restored_local", "{}", now)?;
            }
            Ok(changed as u64)
        })?;
        Ok(changed > 0)
    }

    /// 读单个会话的本地删除状态（无墓碑 = None）。
    pub fn session_local_delete_get(
        &self,
        user: &str,
        conv_id: &str,
    ) -> Result<Option<LocalDeleteState>> {
        let c = self.c();
        let row = c
            .query_row(
                "SELECT status, deleted_at_ms, recover_until_ms, restored_at_ms
                   FROM session_local_delete
                  WHERE user_id = ?1 AND conv_id = ?2",
                params![user, conv_id],
                |r| {
                    Ok(LocalDeleteState {
                        conv_id: conv_id.to_string(),
                        status: r.get(0)?,
                        deleted_at_ms: r.get::<_, i64>(1)? as u64,
                        recover_until_ms: r.get::<_, i64>(2)? as u64,
                        restored_at_ms: r.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// 列出某用户在恢复窗口内的本地删除会话（回收站）。
    pub fn session_list_deleted(&self, user: &str, now_ms: u64) -> Result<Vec<LocalDeleteState>> {
        let c = self.c();
        let mut stmt = c.prepare(
            "SELECT conv_id, status, deleted_at_ms, recover_until_ms, restored_at_ms
               FROM session_local_delete
              WHERE user_id = ?1 AND status = 'deleted' AND recover_until_ms > ?2
              ORDER BY deleted_at_ms DESC",
        )?;
        let rows = stmt
            .query_map(params![user, now_ms as i64], |r| {
                Ok(LocalDeleteState {
                    conv_id: r.get(0)?,
                    status: r.get(1)?,
                    deleted_at_ms: r.get::<_, i64>(2)? as u64,
                    recover_until_ms: r.get::<_, i64>(3)? as u64,
                    restored_at_ms: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 物理清理已过恢复窗口的墓碑（不删服务端消息，只清本机删除记录）。
    pub fn session_purge_expired_local_deletes(&self, now_ms: u64) -> Result<u64> {
        let c = self.c();
        let deleted = c.execute(
            "DELETE FROM session_local_delete
              WHERE status = 'deleted' AND recover_until_ms <= ?1",
            params![now_ms as i64],
        )?;
        Ok(deleted as u64)
    }

    /// 批量置顶/免打扰/归档：逐条幂等写入，部分失败如实汇总。
    pub fn session_batch_pref(
        &self,
        user: &str,
        conv_ids: &[String],
        field: PrefField,
        value: bool,
    ) -> Result<BatchReport> {
        let mut report = BatchReport::default();
        let action = match field {
            PrefField::Pinned => "pin",
            PrefField::Muted => "mute",
            PrefField::Archived => "archive",
        };
        for conv_id in conv_ids {
            match self.set_conversation_pref(user, conv_id, field, value) {
                Ok(_) => report.push(conv_id, action, true, None),
                Err(e) => report.push(conv_id, action, false, Some(e.to_string())),
            }
        }
        Ok(report)
    }

    /// 批量标记已读：逐条推进游标并清手动标记。
    pub fn session_batch_mark_read(
        &self,
        user: &str,
        device_id: &str,
        conv_ids: &[String],
        seq: u64,
    ) -> Result<BatchReport> {
        let mut report = BatchReport::default();
        for conv_id in conv_ids {
            match self.session_mark_read(user, device_id, conv_id, seq) {
                Ok(_) => report.push(conv_id, "mark_read", true, None),
                Err(e) => report.push(conv_id, "mark_read", false, Some(e.to_string())),
            }
        }
        Ok(report)
    }

    /// 批量本地删除（可恢复窗口）。
    pub fn session_batch_delete_local(
        &self,
        user: &str,
        conv_ids: &[String],
    ) -> Result<BatchReport> {
        let mut report = BatchReport::default();
        for conv_id in conv_ids {
            match self.session_delete_local(user, conv_id) {
                Ok(_) => report.push(conv_id, "delete_local", true, None),
                Err(e) => report.push(conv_id, "delete_local", false, Some(e.to_string())),
            }
        }
        Ok(report)
    }

    /// 批量恢复本地删除。
    pub fn session_batch_restore_local(
        &self,
        user: &str,
        conv_ids: &[String],
    ) -> Result<BatchReport> {
        let mut report = BatchReport::default();
        for conv_id in conv_ids {
            match self.session_restore_local(user, conv_id) {
                Ok(_) => report.push(conv_id, "restore_local", true, None),
                Err(e) => report.push(conv_id, "restore_local", false, Some(e.to_string())),
            }
        }
        Ok(report)
    }
}

/// 会话域事件写入（与 conversations.rs 的 emit_event 同表，保持事件流单一）。
fn emit_session_event(
    tx: &rusqlite::Transaction<'_>,
    actor: &str,
    conv_id: &str,
    kind: &str,
    payload: &str,
    now: u64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO conversation_event(actor, conv_id, kind, payload, at_ms)
         VALUES(?1, ?2, ?3, ?4, ?5)",
        params![actor, conv_id, kind, payload, now as i64],
    )?;
    Ok(())
}
