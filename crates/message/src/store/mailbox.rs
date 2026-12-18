//! 时间线信箱方法：追加/通道校验、历史与增量拉取、已读游标、撤回/批量撤回、
//! 变更事件流、ephemeral 卡片与个人状态。

use rusqlite::{params, OptionalExtension as _};

use wxlike_core::tx::ConnectionTx as _;

use super::tx::{
    bump_change, insert_mailbox_tx, next_seq_tx, refresh_projection_after_recall_tx, row_to_mail,
    touch_projection_tx, MailInsert, ProjectionRowInput, MAIL_COLS,
};
use super::MessageStore;
use crate::model::{
    channel_class_of, BodyKind, CardUpdate, ChannelClass, MailChange, MailError, MailMessage,
    OwnerType, Result,
};

/// 完整 normal 通道追加（G03 submit 事务）所需的全部字段。
pub struct AppendWithMetaInput<'a> {
    pub owner: (OwnerType, &'a str),
    pub sender: &'a str,
    pub sender_device: &'a str,
    pub type_id: &'a str,
    pub msg_id: &'a str,
    pub payload: &'a str,
    pub body_kind: BodyKind,
    pub edit_version: u32,
    pub forward_of: Option<&'a str>,
}

impl MessageStore {
    /// **normal 通道**追加：注册表校验 → 原子分配序列号 → 写入时间线。
    ///
    /// `msg_id` 冲突时返回 `Ok(None)`（at-least-once 投递下的重复不是错误）。
    /// seq 分配与写入在同一个连接锁内完成——单点生成，禁止多写节点各自分配。
    pub fn append(
        &self,
        owner: (OwnerType, &str),
        sender: &str,
        type_id: &str,
        msg_id: &str,
        payload: &str,
    ) -> Result<Option<u64>> {
        self.append_with_meta(&AppendWithMetaInput {
            owner,
            sender,
            sender_device: "",
            type_id,
            msg_id,
            payload,
            body_kind: BodyKind::Plain,
            edit_version: 0,
            forward_of: None,
        })
    }

    /// Full normal-channel append used by the G03 submit transaction.
    pub fn append_with_meta(&self, input: &AppendWithMetaInput<'_>) -> Result<Option<u64>> {
        let AppendWithMetaInput {
            owner,
            sender,
            sender_device,
            type_id,
            msg_id,
            payload,
            body_kind,
            edit_version,
            forward_of,
        } = *input;
        let (ot, oid) = self.owner_pair(owner)?;
        match channel_class_of(type_id) {
            Some(ChannelClass::Normal) => {}
            Some(ChannelClass::HighPriority) => {
                return Err(MailError::WrongChannel(
                    type_id.to_string(),
                    "high_priority",
                ))
            }
            Some(ChannelClass::Ephemeral) => {
                return Err(MailError::WrongChannel(type_id.to_string(), "ephemeral"))
            }
            None => return Err(MailError::UnregisteredType(type_id.to_string())),
        }
        let now = wxlike_core::types::now_ms();
        let mut c = self.c();
        c.with_tx_opt(|tx| -> Result<Option<u64>> {
            let seq = next_seq_tx(tx, ot, oid)?;
            let row = MailInsert {
                owner_type: ot,
                owner_id: oid,
                seq,
                msg_id,
                sender,
                sender_device,
                type_id,
                payload,
                now_ms: now,
                body_kind,
                edit_version,
                forward_of,
            };
            if !insert_mailbox_tx(tx, &row)? {
                // 重复投递：静默，不是错误。这里必须回滚，不能提交——`next_seq_tx`
                // 已经把 seq 加上去了，提交就等于为一条没有落库的消息烧掉一个序号。
                return Ok(None);
            }
            touch_projection_tx(
                tx,
                &ProjectionRowInput {
                    ot,
                    oid,
                    seq,
                    sender,
                    type_id,
                    payload,
                    body_kind,
                    withdrawn: false,
                    now,
                },
            )?;
            Ok(Some(seq))
        })
    }

    /// **high_priority 通道**显式拒绝落库的入口：存在性说明语义（网关直投），
    /// 调用方可据此做编译期/运行期双重防护。
    pub fn append_high_priority(&self, type_id: &str) -> Result<()> {
        match channel_class_of(type_id) {
            Some(ChannelClass::HighPriority) => Ok(()),
            Some(other) => Err(MailError::WrongChannel(
                type_id.to_string(),
                other.as_static(),
            )),
            None => Err(MailError::UnregisteredType(type_id.to_string())),
        }
    }

    /// **ephemeral 通道**：落库、不占序列号、不进时间线。`target_msg_id`
    /// 指向被更新的卡片（红包领取 → 红包卡片）。返回该属主内单调的 rowid，
    /// 客户端按 rowid 增量拉取。
    pub fn append_ephemeral(
        &self,
        owner: (OwnerType, &str),
        sender: &str,
        type_id: &str,
        msg_id: &str,
        target_msg_id: &str,
        payload: &str,
    ) -> Result<i64> {
        let (ot, oid) = self.owner_pair(owner)?;
        match channel_class_of(type_id) {
            Some(ChannelClass::Ephemeral) => {}
            Some(other) => {
                return Err(MailError::WrongChannel(
                    type_id.to_string(),
                    other.as_static(),
                ))
            }
            None => return Err(MailError::UnregisteredType(type_id.to_string())),
        }
        let _ = sender; // ephemeral 事件记录在 payload 内；保留签名对称性
        let c = self.c();
        c.execute(
            "INSERT INTO ephemeral(owner_type, owner_id, msg_id, target_msg_id, type_id, payload, sent_at_ms)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                ot,
                oid,
                msg_id,
                target_msg_id,
                type_id,
                payload,
                wxlike_core::types::now_ms() as i64
            ],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// 某条消息在属主内的序列号（不存在返回 `None`）。
    pub fn seq_of(&self, owner: (OwnerType, &str), msg_id: &str) -> Result<Option<u64>> {
        let (ot, oid) = self.owner_pair(owner)?;
        let c = self.c();
        Ok(c.query_row(
            "SELECT seq FROM mailbox WHERE owner_type = ?1 AND owner_id = ?2 AND msg_id = ?3",
            params![ot, oid, msg_id],
            |r| r.get::<_, i64>(0).map(|v| v as u64),
        )
        .optional()?)
    }

    /// 某条消息的作者（不存在返回 `None`）。撤回鉴权用：调用方据此决定
    /// 走 `withdraw`（本人）还是 `withdraw_as`（管理员代撤）。
    pub fn sender_of(&self, owner: (OwnerType, &str), msg_id: &str) -> Result<Option<String>> {
        let (ot, oid) = self.owner_pair(owner)?;
        let c = self.c();
        Ok(c.query_row(
            "SELECT sender FROM mailbox WHERE owner_type = ?1 AND owner_id = ?2 AND msg_id = ?3",
            params![ot, oid, msg_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
    }

    /// 倒序取一页：`before_seq` 之前的 `limit` 条（history 的翻页语义）。
    ///
    /// 返回 (升序 rows, next_before)：`next_before` 是这一页最老的 seq，
    /// 下一页拿它继续往前翻；`None` = 已经到头。
    ///
    /// 为什么单独一个方法而不是给 `fetch` 加参数：两者的游标语义相反
    /// （增量同步用 after，历史翻页用 before），混在一个签名里迟早传错。
    pub fn fetch_before(
        &self,
        owner: (OwnerType, &str),
        before_seq: u64,
        limit: usize,
    ) -> Result<(Vec<MailMessage>, Option<u64>)> {
        let (ot, oid) = self.owner_pair(owner)?;
        let limit = limit.clamp(1, 200);
        let c = self.c();
        let mut stmt = c.prepare(&format!(
            "SELECT {MAIL_COLS}
               FROM mailbox
              WHERE owner_type = ?1 AND owner_id = ?2 AND (?3 = 0 OR seq < ?3)
              ORDER BY seq DESC LIMIT ?4"
        ))?;
        let mut rows = stmt
            .query_map(
                params![ot, oid, before_seq as i64, limit as i64],
                row_to_mail,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if rows.is_empty() {
            return Ok((Vec::new(), None));
        }
        let next_before = rows[rows.len() - 1].seq;
        let exhausted = rows.len() < limit;
        rows.reverse();
        Ok((rows, if exhausted { None } else { Some(next_before) }))
    }

    /// 拉取属主某属主内 `after_seq` 之后的 timeline（升序、限量）。
    /// 返回 `next_after`：客户端持续翻页的游标；`None` = 已到头。
    pub fn fetch(
        &self,
        owner: (OwnerType, &str),
        after_seq: u64,
        limit: usize,
    ) -> Result<(Vec<MailMessage>, Option<u64>)> {
        let (ot, oid) = self.owner_pair(owner)?;
        let limit = limit.clamp(1, 1000) as i64;
        let c = self.c();
        let mut stmt = c.prepare(&format!(
            "SELECT {MAIL_COLS}
             FROM mailbox WHERE owner_type = ?1 AND owner_id = ?2 AND seq > ?3
             ORDER BY seq LIMIT ?4"
        ))?;
        let rows = stmt
            .query_map(params![ot, oid, after_seq as i64, limit], row_to_mail)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if rows.len() < limit as usize {
            return Ok((rows, None));
        }
        let next = rows.last().map(|m| m.seq);
        Ok((rows, next))
    }

    /// 补洞探测：返回属主当前最大 seq 与“客户端声称已见到的最大 seq”。
    /// 差值超过阈值即触发兜底全量（蓝图 4.3，OpenIM 五层的第 1/3 层）。
    pub fn head_seq(&self, owner: (OwnerType, &str)) -> Result<u64> {
        let (ot, oid) = self.owner_pair(owner)?;
        let c = self.c();
        Ok(c.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM mailbox WHERE owner_type = ?1 AND owner_id = ?2",
            params![ot, oid],
            |r| r.get::<_, i64>(0).map(|v| v as u64),
        )?)
    }

    /// 已读确认：游标只前进不后退（迟到的高游标被拒绝是协议层的错序防护）。
    pub fn ack(&self, owner: (OwnerType, &str), user: &str, seq: u64) -> Result<bool> {
        let (ot, oid) = self.owner_pair(owner)?;
        let now = wxlike_core::types::now_ms() as i64;
        let mut c = self.c();
        // 条件前进 UPDATE + 无行 INSERT 收敛进同一事务（#635 P1-5）：避免两个并发
        // 首次 ack 都在 UPDATE 0 行后走到"SELECT 无行 → INSERT"，从而撞唯一约束
        // 或写入重复游标行；事务内的 UPDATE 行锁/连接锁也让前进判定串行化。
        c.with_tx(|tx| -> Result<bool> {
            let changed = tx.execute(
                "UPDATE read_cursor SET last_ack_seq = ?4, updated_at = ?5
                 WHERE owner_type = ?1 AND owner_id = ?2 AND user_id = ?3 AND last_ack_seq < ?4",
                params![ot, oid, user, seq as i64, now],
            )?;
            if changed == 1 {
                return Ok(true);
            }
            // 无行或游标已更高：无行则插入（首次 ack 允许任意值）
            let has: Option<i64> = tx
                .query_row(
                    "SELECT last_ack_seq FROM read_cursor
                     WHERE owner_type = ?1 AND owner_id = ?2 AND user_id = ?3",
                    params![ot, oid, user],
                    |r| r.get(0),
                )
                .optional()?;
            if has.is_none() {
                tx.execute(
                    "INSERT INTO read_cursor(owner_type, owner_id, user_id, last_ack_seq, updated_at)
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![ot, oid, user, seq as i64, now],
                )?;
                return Ok(true);
            }
            Ok(false) // 已有更高游标：no-op
        })
    }

    /// 未读数 = 属主最新 seq − 个人游标。线性差值是 ZSET 排名差的 SQLite 过渡
    /// 等价（蓝图 4.2），万人规模迁移 Redis 时此签名不变。
    pub fn unread(&self, owner: (OwnerType, &str), user: &str) -> Result<u64> {
        let (ot, oid) = self.owner_pair(owner)?;
        let c = self.c();
        let head: u64 = c.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM mailbox WHERE owner_type = ?1 AND owner_id = ?2",
            params![ot, oid],
            |r| r.get::<_, i64>(0).map(|v| v as u64),
        )?;
        let cursor: u64 = c
            .query_row(
                "SELECT last_ack_seq FROM read_cursor
                 WHERE owner_type = ?1 AND owner_id = ?2 AND user_id = ?3",
                params![ot, oid, user],
                |r| r.get::<_, i64>(0).map(|v| v as u64),
            )
            .optional()?
            .unwrap_or(0);
        Ok(head.saturating_sub(cursor))
    }

    /// 撤回（逻辑删除 + 变更事件）：只有作者本人在信箱内可行；目标不存在或
    /// 非本人消息时整体拒绝（与过渡 hub 语义一致， forged recall 无痕迹）。
    pub fn withdraw(&self, owner: (OwnerType, &str), msg_id: &str, actor: &str) -> Result<()> {
        self.withdraw_within(owner, msg_id, actor, None)
    }

    /// Author recall with an optional server-enforced window. `None` keeps the
    /// legacy (unlimited) behaviour for callers that already gate the command.
    pub fn withdraw_within(
        &self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
        window_ms: Option<u64>,
    ) -> Result<()> {
        let (ot, oid) = self.owner_pair(owner)?;
        let now = wxlike_core::types::now_ms();
        let mut c = self.c();
        c.with_tx(|tx| -> Result<()> {
            let sent: Option<i64> = tx
                .query_row(
                    "SELECT sent_at_ms FROM mailbox
                 WHERE owner_type = ?1 AND owner_id = ?2 AND msg_id = ?3 AND sender = ?4
                   AND withdrawn = 0",
                    params![ot, oid, msg_id, actor],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(sent) = sent else {
                return Err(MailError::WithdrawRefused);
            };
            if let Some(window) = window_ms {
                let age = now.saturating_sub(sent as u64);
                if age > window {
                    return Err(MailError::RecallWindowElapsed(age));
                }
            }
            let touched = tx.execute(
                "UPDATE mailbox SET withdrawn = 1, recalled_at_ms = ?5
             WHERE owner_type = ?1 AND owner_id = ?2 AND msg_id = ?3 AND sender = ?4 AND withdrawn = 0",
                params![ot, oid, msg_id, actor, now as i64],
            )?;
            if touched != 1 {
                return Err(MailError::WithdrawRefused);
            }
            bump_change(tx, ot, oid, msg_id, "recall", actor)?;
            refresh_projection_after_recall_tx(tx, ot, oid, msg_id, now)?;
            Ok(())
        })
    }

    /// 管理员代撤（频道/群管层用）：与 [`MessageStore::withdraw`] 的唯一区别是
    /// **不要求 actor 是作者**——权限判断归调用方（平台层的 `delete-any-message`
    /// 权限点），信箱只多开一个入口；变更事件里的 actor 仍是动手的那个人，
    /// 谁撤的必须可查（不变式 7）。
    pub fn withdraw_as(&self, owner: (OwnerType, &str), msg_id: &str, actor: &str) -> Result<()> {
        let (ot, oid) = self.owner_pair(owner)?;
        let now = wxlike_core::types::now_ms();
        let mut c = self.c();
        c.with_tx(|tx| -> Result<()> {
            let touched = tx.execute(
                "UPDATE mailbox SET withdrawn = 1, recalled_at_ms = ?4
             WHERE owner_type = ?1 AND owner_id = ?2 AND msg_id = ?3 AND withdrawn = 0",
                params![ot, oid, msg_id, now as i64],
            )?;
            if touched != 1 {
                return Err(MailError::WithdrawRefused);
            }
            bump_change(tx, ot, oid, msg_id, "recall", actor)?;
            refresh_projection_after_recall_tx(tx, ot, oid, msg_id, now)?;
            Ok(())
        })
    }

    /// 批量撤回（“一键撤回本次全部”）：全部成功才提交，否则整体回滚。
    /// 返回实际撤回的条数。
    pub fn withdraw_batch(
        &self,
        owner: (OwnerType, &str),
        msg_ids: &[&str],
        actor: &str,
    ) -> Result<usize> {
        let (ot, oid) = self.owner_pair(owner)?;
        let now = wxlike_core::types::now_ms();
        let mut c = self.c();
        c.with_tx(|tx| -> Result<usize> {
            let mut done = 0usize;
            for msg_id in msg_ids {
                let touched = tx.execute(
                    "UPDATE mailbox SET withdrawn = 1, recalled_at_ms = ?5
                 WHERE owner_type = ?1 AND owner_id = ?2 AND msg_id = ?3 AND sender = ?4 AND withdrawn = 0",
                    params![ot, oid, msg_id, actor, now as i64],
                )?;
                if touched == 1 {
                    done += 1;
                    bump_change(tx, ot, oid, msg_id, "recall", actor)?;
                    refresh_projection_after_recall_tx(tx, ot, oid, msg_id, now)?;
                }
            }
            if done != msg_ids.len() {
                return Err(MailError::WithdrawRefused); // 整批拒绝，不半提交
            }
            Ok(done)
        })
    }

    /// 信箱变更事件流：`since_version` 之后的增量（离线端重连补同步——
    /// 撤回跨端状态同步的读扩散形态）。
    pub fn changes(
        &self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> Result<(Vec<MailChange>, Option<u64>)> {
        let (ot, oid) = self.owner_pair(owner)?;
        let limit = limit.clamp(1, 1000) as i64;
        let c = self.c();
        let mut stmt = c.prepare(
            "SELECT version, msg_id, kind, actor, at_ms FROM mailbox_change
             WHERE owner_type = ?1 AND owner_id = ?2 AND version > ?3 ORDER BY version LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(params![ot, oid, since_version as i64, limit], |r| {
                Ok(MailChange {
                    version: r.get::<_, i64>(0)? as u64,
                    msg_id: r.get(1)?,
                    kind: r.get(2)?,
                    actor: r.get(3)?,
                    at_ms: r.get::<_, i64>(4)? as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let next = rows.last().map(|c| c.version);
        if rows.len() < limit as usize {
            return Ok((rows, None));
        }
        Ok((rows, next))
    }

    /// ephemeral 卡片更新增量拉取（rowid 游标）。
    pub fn fetch_ephemeral(
        &self,
        owner: (OwnerType, &str),
        after_rowid: i64,
        limit: usize,
    ) -> Result<(Vec<CardUpdate>, Option<i64>)> {
        let (ot, oid) = self.owner_pair(owner)?;
        let limit = limit.clamp(1, 1000) as i64;
        let c = self.c();
        let mut stmt = c.prepare(
            "SELECT rowid_hint, type_id, payload, target_msg_id, sent_at_ms
             FROM ephemeral WHERE owner_type = ?1 AND owner_id = ?2 AND rowid_hint > ?3
             ORDER BY rowid_hint LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(params![ot, oid, after_rowid, limit], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let next = rows
            .last()
            .map(|r| r.0)
            .filter(|_| rows.len() == limit as usize);
        if rows.is_empty() {
            return Ok((Vec::new(), None));
        }
        let updates = rows
            .into_iter()
            .map(
                |(rowid, type_id, payload, target_msg_id, sent_at_ms)| CardUpdate {
                    rowid,
                    owner: (owner.0, oid.to_string()),
                    type_id,
                    payload,
                    target_msg_id,
                    sent_at_ms: sent_at_ms as u64,
                },
            )
            .collect();
        Ok((updates, next))
    }

    /// 个人状态（删除/置顶/标记未读）：只动自己的视图。
    pub fn set_user_state(
        &self,
        owner: (OwnerType, &str),
        seq: u64,
        user: &str,
        state: &str,
    ) -> Result<()> {
        let (ot, oid) = self.owner_pair(owner)?;
        let c = self.c();
        c.execute(
            "INSERT OR IGNORE INTO msg_user_state(owner_type, owner_id, seq, user_id, state_type)
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![ot, oid, seq as i64, user, state],
        )?;
        Ok(())
    }
}
