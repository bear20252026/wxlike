//! PgMessageStore 写路径（从 `pg_store.rs` 拆出的子模块，保持单文件低于体量红线）。
//!
//! 仅保留已挂到 [`MessageStorePort`] 或被读路径/投递路径使用的写方法：撤回、
//! 成员变更入账、`stored_ack` 投递确认、`clear_local_history` 视图水位。
//! 早期 7 个从未接线的 `session_*` 设备本地写方法（mark_unread /
//! clear_unread_flag / local_delete / restore_local / local_delete_get /
//! list_deleted / purge_expired）已按 #657 反死代码红线删除：它们不在
//! `MessageStorePort` trait 中，全仓除 PG 集成测试外无生产调用，且本单不新增
//! HTTP API / server handler，无法接到真实生产路径。设备本地会话写语义的活实现
//! 是 SQLite 侧 [`crate::MessageStore`] 的 `session_manage.rs`（桌面 Tauri 桥与
//! g03 测试覆盖）；PG 读路径仍 LEFT JOIN M030 两表，见 `pg_store.rs` 的
//! `conversations` / `conversations_managed`。

use super::*;
use crate::{SyncDirective, DELTA_MAX};

impl PgMessageStore {
    /// 作者本人撤回（对齐 SQLite `MessageStore::withdraw`，无时间窗 legacy 入口）。
    ///
    /// 等价于 `PgMessageStore::withdraw_within` 传 `None`（不设服务端时间窗）；
    /// 作者校验、条件 UPDATE、`mailbox_change` 事件与最新消息投影刷新均由
    /// `PgMessageStore::withdraw_inner` 统一完成，语义与 SQLite 完全一致。
    pub async fn withdraw(
        &self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> PgResult<()> {
        self.withdraw_inner(owner, msg_id, actor, None, true).await
    }

    /// 作者撤回 + 可选服务端时间窗（对齐 SQLite `MessageStore::withdraw_within`）。
    ///
    /// `window_ms = None` 保持 legacy 无限窗行为；`Some(window)` 时消息年龄
    /// （`now - sent_at_ms`，饱和减法）超过窗口返回
    /// `MailError::RecallWindowElapsed`（携带实际年龄，与 SQLite 逐字等价）。
    /// 超窗判定在作者 / 未撤回前置校验通过之后、条件 UPDATE 之前，因此非作者或
    /// 已撤回仍优先返回 `MailError::WithdrawRefused`。
    pub async fn withdraw_within(
        &self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
        window_ms: Option<u64>,
    ) -> PgResult<()> {
        self.withdraw_inner(owner, msg_id, actor, window_ms, true)
            .await
    }

    /// 管理员代撤（对齐 SQLite `MessageStore::withdraw_as`）：**不要求 actor 是
    /// 作者**，权限判断归调用方（平台层 `delete-any-message` 权限点）；变更事件
    /// 的 actor 仍记录实际动手者，谁撤的可查。
    ///
    /// 与作者路径的唯一差别是 UPDATE 不带 `sender = $actor` 条件；消息不存在或
    /// 已撤回（`withdrawn = 0` 条件不满足）统一返回 `MailError::WithdrawRefused`。
    pub async fn withdraw_as(
        &self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> PgResult<()> {
        self.withdraw_inner(owner, msg_id, actor, None, false).await
    }

    /// 撤回公共事务实现：`require_author=true` 走作者校验 + 可选时间窗；
    /// `false` 为管理员代撤（无作者条件、无窗口）。两条路径都在同一事务内完成
    /// 条件 UPDATE → `mailbox_change` 版本事件 → 最新消息投影刷新；条件 UPDATE
    /// 0 行即提前返回错误（tx 随 drop 回滚），不写事件、不刷投影。
    async fn withdraw_inner(
        &self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
        window_ms: Option<u64>,
        require_author: bool,
    ) -> PgResult<()> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let now_ms = wxlike_core::types::now_ms();
        let now = saturating_i64(now_ms);
        let mut tx = self.pool.begin().await?;

        if require_author {
            // 作者 + 未撤回前置校验（对齐 SQLite SELECT ... sender=? AND withdrawn=0）。
            let sent: Option<i64> = sqlx::query_scalar(
                "SELECT sent_at_ms FROM mailbox
                  WHERE owner_type = $1 AND owner_id = $2 AND msg_id = $3
                    AND sender = $4 AND withdrawn = 0",
            )
            .bind(ot)
            .bind(oid)
            .bind(msg_id)
            .bind(actor)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(sent) = sent else {
                return Err(PgMessageError::Channel(MailError::WithdrawRefused));
            };
            if let Some(window) = window_ms {
                let age = now_ms.saturating_sub(sent.max(0) as u64);
                if age > window {
                    return Err(PgMessageError::Channel(MailError::RecallWindowElapsed(age)));
                }
            }
            let touched = sqlx::query(
                "UPDATE mailbox SET withdrawn = 1, recalled_at_ms = $5
                  WHERE owner_type = $1 AND owner_id = $2 AND msg_id = $3
                    AND sender = $4 AND withdrawn = 0",
            )
            .bind(ot)
            .bind(oid)
            .bind(msg_id)
            .bind(actor)
            .bind(now)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if touched != 1 {
                // 并发重复撤回：条件更新 0 行，回滚整个事务（不写事件/投影）。
                return Err(PgMessageError::Channel(MailError::WithdrawRefused));
            }
        } else {
            // 管理员代撤：不校验作者，仅以 withdrawn=0 条件兜底重复撤回。
            let touched = sqlx::query(
                "UPDATE mailbox SET withdrawn = 1, recalled_at_ms = $4
                  WHERE owner_type = $1 AND owner_id = $2 AND msg_id = $3 AND withdrawn = 0",
            )
            .bind(ot)
            .bind(oid)
            .bind(msg_id)
            .bind(now)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if touched != 1 {
                return Err(PgMessageError::Channel(MailError::WithdrawRefused));
            }
        }

        bump_change_pg(&mut tx, ot, oid, msg_id, "recall", actor, now).await?;
        refresh_projection_after_recall_pg(&mut tx, ot, oid, msg_id, now).await?;

        tx.commit().await?;
        Ok(())
    }

    /// 属主全部成员（对齐 SQLite `MessageStore::members`）：读 `member_snapshot`，
    /// 按 `user_id` 升序返回服务端扇出完整名单（不分页）；空表返回空 `Vec`。
    pub async fn members(&self, owner: (OwnerType, &str)) -> PgResult<Vec<String>> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let rows = sqlx::query(
            "SELECT user_id FROM member_snapshot
              WHERE owner_type = $1 AND owner_id = $2 ORDER BY user_id",
        )
        .bind(ot)
        .bind(oid)
        .fetch_all(&self.pool)
        .await?;
        let mut members = Vec::with_capacity(rows.len());
        for row in &rows {
            members.push(row.try_get::<String, _>(0)?);
        }
        Ok(members)
    }

    /// 设备持久化确认（对齐 SQLite `MessageStore::stored_ack`）。
    ///
    /// `seq = 0` 恒返回 `false` 且不落库（0 不是游标）。否则同一事务内：
    /// 1. `device_cursor` 单行 UPSERT：首次插入 `version=1`；冲突时仅当
    ///    `EXCLUDED.stored_cursor > device_cursor.stored_cursor` 才前进，
    ///    `stored_cursor` / `read_cursor` 取 GREATEST（read 游标不被 stored ack 回退），
    ///    `version = version + 1`；陈旧/重复时 `WHERE` 不成立、`RETURNING` 无行 → `false`。
    /// 2. 前进时把该用户、该设备（含通配 `target_device = '*'`）尚未 `stored` 的
    ///    投递任务，按 `mailbox.owner_type = owner_type AND owner_id = conv_id AND
    ///    seq <= seq` 推进到 `stored`（与 SQLite 同一条 UPDATE 语义，仅占位符风格不同）。
    ///    `owner_type` 先由投影/信箱解析（`owner_kind_of`），避免不同 owner_type 下
    ///    相同 `owner_id` 字符串跨属主误更新；会话未知（解析为 `None`）时在 begin /
    ///    推进游标之前显式返回 `PgMessageError::BadOwner`，不静默绑定 NULL 让任务
    ///    UPDATE 匹配 0 行而把真实投递任务滞留。
    pub async fn stored_ack(
        &self,
        user: &str,
        device_id: &str,
        conv_id: &str,
        seq: u64,
    ) -> PgResult<bool> {
        if seq == 0 {
            return Ok(false);
        }
        let now = now_i64();
        let seq_i64 = saturating_i64(seq);
        // 解析属主类型（投影优先，回退 mailbox）；在 begin/推进游标前只读。
        // 未知会话显式 BadOwner：不得静默继续（否则任务 UPDATE 绑 NULL 匹配 0 行而滞留）。
        let owner_type = self
            .owner_kind_of(conv_id)
            .await?
            .ok_or_else(|| PgMessageError::BadOwner(conv_id.to_string()))?
            .as_str()
            .to_string();
        let mut tx = self.pool.begin().await?;

        let advanced = sqlx::query(
            "INSERT INTO device_cursor(device_id, conv_id, stored_cursor, read_cursor, version, updated_at)
             VALUES ($1, $2, $3, 0, 1, $4)
             ON CONFLICT (device_id, conv_id) DO UPDATE SET
                 stored_cursor = GREATEST(device_cursor.stored_cursor, EXCLUDED.stored_cursor),
                 read_cursor = GREATEST(device_cursor.read_cursor, EXCLUDED.read_cursor),
                 version = device_cursor.version + 1,
                 updated_at = EXCLUDED.updated_at
             WHERE EXCLUDED.stored_cursor > device_cursor.stored_cursor
             RETURNING 1",
        )
        .bind(device_id)
        .bind(conv_id)
        .bind(seq_i64)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let advanced = advanced == 1;

        if advanced {
            sqlx::query(
                "UPDATE delivery_task
                    SET state = 'stored', lease_owner = NULL, lease_until = 0, updated_at = $4
                  WHERE target_user = $1
                    AND (target_device = '*' OR target_device = $2)
                    AND state <> 'stored'
                    AND msg_id IN (SELECT msg_id FROM mailbox
                                    WHERE owner_type = $6 AND owner_id = $3 AND seq <= $5)",
            )
            .bind(user)
            .bind(device_id)
            .bind(conv_id)
            .bind(now)
            .bind(seq_i64)
            .bind(owner_type)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(advanced)
    }

    /// 信箱变更事件流（对齐 SQLite `MessageStore::changes`）：`since_version`
    /// 之后按 version 升序最多 `limit` 条；满页返回末条 version 作下一页游标，
    /// 未满页（含空页）返回 `None`。
    pub async fn changes(
        &self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> PgResult<(Vec<MailChange>, Option<u64>)> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let limit = limit.clamp(1, CHANGE_PAGE_MAX as usize) as i64;
        let rows = sqlx::query(
            "SELECT version, msg_id, kind, actor, at_ms FROM mailbox_change
              WHERE owner_type = $1 AND owner_id = $2 AND version > $3
              ORDER BY version ASC LIMIT $4",
        )
        .bind(ot)
        .bind(oid)
        .bind(i64::try_from(since_version).unwrap_or(i64::MAX))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        let mut changes = Vec::with_capacity(rows.len());
        for row in &rows {
            changes.push(mail_change_from_row(row)?);
        }
        let next = changes.last().map(|c| c.version);
        if changes.len() < limit as usize {
            return Ok((changes, None));
        }
        Ok((changes, next))
    }

    /// 成员变更入账（对齐 SQLite `MessageStore::append_member_change`）。
    ///
    /// 版本号复用 `mailbox_change` 的独立 `#change` 序列（与 SQLite `bump_change`
    /// 完全同一 key 规则：`owner_seq(owner_type, owner_id || '#change')`），同一事务内
    /// 先写 `mailbox_change`（`msg_id = user_id`、`actor = "system"`）再写 `member_log`；
    /// 返回分配到的 version。**不另造 `#member` 序列**——SQLite 侧成员日志与信箱变更
    /// 共用同一 version 空间，保证离线端增量游标一致。
    pub async fn append_member_change(
        &self,
        owner: (OwnerType, &str),
        kind: &str,
        user_id: &str,
        payload: &str,
    ) -> PgResult<u64> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let now = now_i64();
        let mut tx = self.pool.begin().await?;

        let version = bump_change_pg(&mut tx, ot, oid, user_id, kind, "system", now).await?;
        sqlx::query(
            "INSERT INTO member_log(owner_type, owner_id, version, kind, user_id, payload, at_ms)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(ot)
        .bind(oid)
        .bind(version)
        .bind(kind)
        .bind(user_id)
        .bind(payload)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(version as u64)
    }

    /// 成员日志头版本（对齐 SQLite `MessageStore::member_head_version`）；无记录返回 0。
    pub async fn member_head_version(&self, owner: (OwnerType, &str)) -> PgResult<u64> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let head: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(version), 0) FROM member_log
              WHERE owner_type = $1 AND owner_id = $2",
        )
        .bind(ot)
        .bind(oid)
        .fetch_one(&self.pool)
        .await?;
        Ok(head.max(0) as u64)
    }

    /// 成员变更增量（对齐 SQLite `MessageStore::member_changes_since`）：
    /// `since_version` 之后按 version 升序最多 `limit` 条；不返回下一页游标
    /// （与 SQLite 一致，调用方按末条 version 续拉）。
    pub async fn member_changes_since(
        &self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> PgResult<Vec<MemberChange>> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let limit = limit.clamp(1, CHANGE_PAGE_MAX as usize) as i64;
        let rows = sqlx::query(
            "SELECT version, kind, user_id, payload FROM member_log
              WHERE owner_type = $1 AND owner_id = $2 AND version > $3
              ORDER BY version ASC LIMIT $4",
        )
        .bind(ot)
        .bind(oid)
        .bind(i64::try_from(since_version).unwrap_or(i64::MAX))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        let mut changes = Vec::with_capacity(rows.len());
        for row in &rows {
            changes.push(member_change_from_row(row)?);
        }
        Ok(changes)
    }

    /// 某条消息的作者（对齐 SQLite `MessageStore::sender_of`）：撤回鉴权用；
    /// 消息不存在返回 `None`。
    pub async fn sender_of(
        &self,
        owner: (OwnerType, &str),
        msg_id: &str,
    ) -> PgResult<Option<String>> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let sender = sqlx::query_scalar(
            "SELECT sender FROM mailbox
              WHERE owner_type = $1 AND owner_id = $2 AND msg_id = $3",
        )
        .bind(ot)
        .bind(oid)
        .bind(msg_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(sender)
    }

    /// 全量重建成员快照（对齐 SQLite `MessageStore::reset_member_snapshot`）：
    /// 单事务内先清后插，`ON CONFLICT DO NOTHING` 对重复输入幂等。
    pub async fn reset_member_snapshot(
        &self,
        owner: (OwnerType, &str),
        members: &[String],
    ) -> PgResult<()> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM member_snapshot WHERE owner_type = $1 AND owner_id = $2")
            .bind(ot)
            .bind(oid)
            .execute(&mut *tx)
            .await?;
        for user in members {
            sqlx::query(
                "INSERT INTO member_snapshot(owner_type, owner_id, user_id)
                 VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(ot)
            .bind(oid)
            .bind(user)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// 五层成员同步决策（对齐 SQLite `MessageStore::sync_plan`）。
    pub async fn sync_plan(
        &self,
        owner: (OwnerType, &str),
        client_version: u64,
    ) -> PgResult<SyncDirective> {
        let head = self.member_head_version(owner).await?;
        if client_version > head {
            return Ok(SyncDirective::FullResync);
        }
        if client_version == head {
            return Ok(SyncDirective::UpToDate);
        }
        if head - client_version > DELTA_MAX {
            return Ok(SyncDirective::BatchCollapse);
        }
        Ok(SyncDirective::Delta {
            since_version: client_version,
        })
    }

    /// 清空本人在某会话的本地历史水位（对齐 SQLite `MessageStore::clear_local_history`）。
    ///
    /// 仅影响该用户视图：消息仍在 `mailbox`，其他成员与搜索不受影响。事务内：
    /// 1. `SELECT last_seq ... FOR UPDATE` 锁投影行并读 head：投影必须存在且未删除
    ///    （`deleted = 0`），否则 `PgMessageError::BadOwner`；同 conv 的并发 clear
    ///    在此投影行上串行，`before = min(before_seq, head)` 与锁读一致；
    /// 2. `SELECT cleared_before_seq ... FOR UPDATE` 锁水位行（不存在则无行可锁，
    ///    投影行锁已保证同 conv 并发串行）；
    /// 3. `next = max(current, before)`，UPSERT 用 `GREATEST` + `WHERE EXCLUDED >
    ///    既有值` 双保险，READ COMMITTED 下并发乱序/旧值都不能把水位回退；
    /// 4. 仅当水位相对锁定读到的 `current` 实际前进时写一条 `conversation.cleared`
    ///    域事件（对齐 SQLite `emit_event`）；并发同值/陈旧值不重复发事件。
    ///
    /// 返回写入后的水位。
    pub async fn clear_local_history(
        &self,
        user: &str,
        conv_id: &str,
        before_seq: u64,
    ) -> PgResult<u64> {
        let now = now_i64();
        let mut tx = self.pool.begin().await?;

        // 1) 锁投影行并读 head（FOR UPDATE 与 last_seq 读取同一条语句，避免 head 漂移）。
        let head: Option<i64> = sqlx::query_scalar(
            "SELECT last_seq FROM conversation_projection
              WHERE conv_id = $1 AND deleted = 0 FOR UPDATE",
        )
        .bind(conv_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(head) = head else {
            return Err(PgMessageError::BadOwner(conv_id.to_string()));
        };
        let before = saturating_i64(before_seq.min(head.max(0) as u64));

        // 2) 锁水位行（若存在）；投影行锁已串行化同 conv 的并发 clear。
        let current: i64 = sqlx::query_scalar(
            "SELECT cleared_before_seq FROM conversation_clear
              WHERE user_id = $1 AND conv_id = $2 FOR UPDATE",
        )
        .bind(user)
        .bind(conv_id)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or(0);
        let next = current.max(before);

        // 3) 原子 UPSERT：GREATEST 单调 + WHERE 守卫；冲突且 EXCLUDED 不更大时 0 行、不 RETURNING。
        let advanced: Option<i64> = sqlx::query_scalar(
            "INSERT INTO conversation_clear(user_id, conv_id, cleared_before_seq, updated_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id, conv_id) DO UPDATE SET
               cleared_before_seq = GREATEST(conversation_clear.cleared_before_seq,
                                             EXCLUDED.cleared_before_seq),
               updated_at = EXCLUDED.updated_at
             WHERE EXCLUDED.cleared_before_seq > conversation_clear.cleared_before_seq
             RETURNING cleared_before_seq",
        )
        .bind(user)
        .bind(conv_id)
        .bind(next)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        let advanced = advanced.is_some();

        // 4) 仅实际前进（相对锁定的 current）才发事件；并发只可能有一个事务前进。
        if advanced && next > current {
            sqlx::query(
                "INSERT INTO conversation_event(actor, conv_id, kind, payload, at_ms)
                 VALUES ($1, $2, 'conversation.cleared', $3, $4)",
            )
            .bind(user)
            .bind(conv_id)
            .bind(format!("{{\"cleared_before_seq\":{next}}}"))
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(next.max(0) as u64)
    }
}

/// PG 版变更事件 version 单点分配（对齐 SQLite `bump_change`）：
/// 独立 `owner_seq` 行（`owner_id` 加 `#change` 后缀）原子 +1 并 `RETURNING`，
/// 再向 `mailbox_change` 写一行；version 空间与消息 seq 分离。
async fn bump_change_pg(
    conn: &mut PgConnection,
    ot: &str,
    oid: &str,
    msg_id: &str,
    kind: &str,
    actor: &str,
    now: i64,
) -> PgResult<i64> {
    let version: i64 = sqlx::query_scalar(
        "INSERT INTO owner_seq(owner_type, owner_id, seq) VALUES ($1, $2 || '#change', 1)
         ON CONFLICT (owner_type, owner_id)
         DO UPDATE SET seq = owner_seq.seq + 1
         RETURNING seq",
    )
    .bind(ot)
    .bind(oid)
    .fetch_one(&mut *conn)
    .await?;

    sqlx::query(
        "INSERT INTO mailbox_change(owner_type, owner_id, version, msg_id, kind, actor, at_ms)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(ot)
    .bind(oid)
    .bind(version)
    .bind(msg_id)
    .bind(kind)
    .bind(actor)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(version)
}

/// 撤回后仅当被撤消息是属主最新一条时刷新会话投影（对齐 SQLite
/// `refresh_projection_after_recall_tx`）：最新行被撤回 → 预览清空、
/// `last_withdrawn = 1`；更早的撤回不改变列表头（`latest_id != msg_id` 直接返回）。
async fn refresh_projection_after_recall_pg(
    conn: &mut PgConnection,
    ot: &str,
    oid: &str,
    msg_id: &str,
    now: i64,
) -> PgResult<()> {
    let latest = sqlx::query(
        "SELECT seq, msg_id, sender, type_id, payload, body_kind, withdrawn
           FROM mailbox WHERE owner_type = $1 AND owner_id = $2
          ORDER BY seq DESC LIMIT 1",
    )
    .bind(ot)
    .bind(oid)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = latest else {
        return Ok(());
    };
    let latest_id: String = row.try_get(1)?;
    if latest_id != msg_id {
        return Ok(());
    }

    let seq: i64 = row.try_get(0)?;
    let sender: String = row.try_get(2)?;
    let type_id: String = row.try_get(3)?;
    let payload: String = row.try_get(4)?;
    let body_kind: String = row.try_get(5)?;
    let withdrawn: i64 = row.try_get(6)?;
    // 撤回头消息不投影正文（客户端按 last_withdrawn 渲染占位）；密文同样不泄漏明文。
    let preview = if withdrawn != 0 || body_kind == "ciphertext" {
        String::new()
    } else {
        preview_of(&payload)
    };

    sqlx::query(
        "INSERT INTO conversation_projection(
             conv_id, owner_type, last_seq, last_at_ms, last_sender, last_type, preview,
             deleted, last_withdrawn, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 0, $8, $4)
         ON CONFLICT (conv_id) DO UPDATE SET
             owner_type = EXCLUDED.owner_type,
             last_seq = EXCLUDED.last_seq,
             last_at_ms = EXCLUDED.last_at_ms,
             last_sender = EXCLUDED.last_sender,
             last_type = EXCLUDED.last_type,
             preview = EXCLUDED.preview,
             last_withdrawn = EXCLUDED.last_withdrawn,
             deleted = 0,
             updated_at = EXCLUDED.updated_at
         WHERE EXCLUDED.last_seq >= conversation_projection.last_seq",
    )
    .bind(oid)
    .bind(ot)
    .bind(seq)
    .bind(now)
    .bind(sender)
    .bind(type_id)
    .bind(preview)
    .bind(withdrawn)
    .execute(conn)
    .await?;
    Ok(())
}

/// 解码一行 `mailbox_change` 为 `MailChange`（列序与 `PgMessageStore::changes` SELECT 一致）。
fn mail_change_from_row(row: &sqlx::postgres::PgRow) -> PgResult<MailChange> {
    Ok(MailChange {
        version: row.try_get::<i64, _>(0)?.max(0) as u64,
        msg_id: row.try_get(1)?,
        kind: row.try_get(2)?,
        actor: row.try_get(3)?,
        at_ms: row.try_get::<i64, _>(4)?.max(0) as u64,
    })
}

/// 解码一行 `member_log` 为 `MemberChange`（列序与 `PgMessageStore::member_changes_since` SELECT 一致）。
fn member_change_from_row(row: &sqlx::postgres::PgRow) -> PgResult<MemberChange> {
    Ok(MemberChange {
        version: row.try_get::<i64, _>(0)?.max(0) as u64,
        kind: row.try_get(1)?,
        user_id: row.try_get(2)?,
        payload: row.try_get(3)?,
    })
}
