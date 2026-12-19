//! PgMessageStore 写路径与设备本地/事件流方法（从 `pg_store.rs` 拆出的子模块，保持单文件低于体量红线）。

use super::*;

impl PgMessageStore {
    // ---- 会话设备本地语义（#571 方向 2，M030 两表；对齐 SQLite session_manage.rs）----
    //
    // 这些方法目前是 PgMessageStore 原生方法，尚未挂到 MessageStorePort（避免与并行
    // 消息仓储代理的 port.rs 改动冲突）；下一批接入端口时在 port.rs 做最小追加。
    // 写路径只落在 session_unread_flag / session_local_delete / conversation_event，
    // 不改 server handler。

    /// 标记未读：把本机手动基线压到 `head-1`，保证未读至少 +1；不触碰共享 read_cursor。
    /// 重复调用以最新 head 为准（UPSERT 覆盖）。投影缺失报 `PgMessageError::BadOwner`，
    /// 会话无消息（head<=0）报 `PgMessageError::Channel` 包裹的 `InvalidInput`。
    pub async fn session_mark_unread(&self, user: &str, conv_id: &str) -> PgResult<u64> {
        let mut tx = self.pool.begin().await?;
        let head: Option<i64> = sqlx::query_scalar(
            "SELECT last_seq FROM conversation_projection WHERE conv_id = $1 AND deleted = 0",
        )
        .bind(conv_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(head) = head else {
            return Err(PgMessageError::BadOwner(conv_id.to_string()));
        };
        if head <= 0 {
            return Err(PgMessageError::Channel(MailError::InvalidInput(
                "会话还没有消息，无法标记未读",
            )));
        }
        // 基线 = head-1：未读 = head - 基线 = 1（有新消息时自然增长）。
        let baseline = head - 1;
        let now = wxlike_core::types::now_ms() as i64;
        sqlx::query(
            "INSERT INTO session_unread_flag(user_id, conv_id, manual_unread_seq, marked_at_ms)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id, conv_id) DO UPDATE SET
               manual_unread_seq = EXCLUDED.manual_unread_seq,
               marked_at_ms = EXCLUDED.marked_at_ms",
        )
        .bind(user)
        .bind(conv_id)
        .bind(baseline)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok((head - baseline) as u64)
    }

    /// 清除手动未读标记（标记已读时调用）。幂等：无标记也算成功。
    pub async fn session_clear_unread_flag(&self, user: &str, conv_id: &str) -> PgResult<()> {
        sqlx::query("DELETE FROM session_unread_flag WHERE user_id = $1 AND conv_id = $2")
            .bind(user)
            .bind(conv_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// 本地删除（可恢复窗口）。窗口内重复删除返回原墓碑、不延长窗口、不重复发事件；
    /// 窗口过期或已恢复后再删视为新的一次删除。对齐 SQLite `session_delete_local`。
    pub async fn session_local_delete(
        &self,
        user: &str,
        conv_id: &str,
    ) -> PgResult<LocalDeleteState> {
        let now = wxlike_core::types::now_ms();
        let mut tx = self.pool.begin().await?;

        let existing = sqlx::query(
            "SELECT status, deleted_at_ms, recover_until_ms, restored_at_ms
               FROM session_local_delete
              WHERE user_id = $1 AND conv_id = $2",
        )
        .bind(user)
        .bind(conv_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(row) = existing {
            let status: String = row.try_get(0)?;
            let deleted_at: i64 = row.try_get(1)?;
            let recover_until: i64 = row.try_get(2)?;
            let restored_at: Option<i64> = row.try_get(3)?;
            if status == "deleted" && recover_until > now as i64 {
                // 窗口内幂等返回原墓碑；只读，tx 随函数返回回滚。
                return Ok(LocalDeleteState {
                    conv_id: conv_id.to_string(),
                    status,
                    deleted_at_ms: deleted_at.max(0) as u64,
                    recover_until_ms: recover_until.max(0) as u64,
                    restored_at_ms: restored_at.map(|v| v.max(0) as u64),
                });
            }
        }

        let recover_until = now + DELETE_RECOVER_WINDOW_MS;
        sqlx::query(
            "INSERT INTO session_local_delete(user_id, conv_id, status, deleted_at_ms,
                                               recover_until_ms, restored_at_ms)
             VALUES ($1, $2, 'deleted', $3, $4, NULL)
             ON CONFLICT (user_id, conv_id) DO UPDATE SET
               status = 'deleted',
               deleted_at_ms = EXCLUDED.deleted_at_ms,
               recover_until_ms = EXCLUDED.recover_until_ms,
               restored_at_ms = NULL",
        )
        .bind(user)
        .bind(conv_id)
        .bind(now as i64)
        .bind(recover_until as i64)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO conversation_event(actor, conv_id, kind, payload, at_ms)
             VALUES ($1, $2, 'conversation.deleted_local', '{}', $3)",
        )
        .bind(user)
        .bind(conv_id)
        .bind(now as i64)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        Ok(LocalDeleteState {
            conv_id: conv_id.to_string(),
            status: "deleted".to_string(),
            deleted_at_ms: now,
            recover_until_ms: recover_until,
            restored_at_ms: None,
        })
    }

    /// 恢复本地删除。窗口内 / 已恢复都返回 `true`；从未删除返回 `false`（幂等 no-op）。
    pub async fn session_restore_local(&self, user: &str, conv_id: &str) -> PgResult<bool> {
        let now = wxlike_core::types::now_ms() as i64;
        let mut tx = self.pool.begin().await?;
        let changed = sqlx::query(
            "UPDATE session_local_delete
                SET status = 'restored', restored_at_ms = $3
              WHERE user_id = $1 AND conv_id = $2 AND status = 'deleted'",
        )
        .bind(user)
        .bind(conv_id)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed > 0 {
            sqlx::query(
                "INSERT INTO conversation_event(actor, conv_id, kind, payload, at_ms)
                 VALUES ($1, $2, 'conversation.restored_local', '{}', $3)",
            )
            .bind(user)
            .bind(conv_id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(changed > 0)
    }

    /// 读单个会话的本地删除状态（无墓碑 = `None`）。
    pub async fn session_local_delete_get(
        &self,
        user: &str,
        conv_id: &str,
    ) -> PgResult<Option<LocalDeleteState>> {
        let row = sqlx::query(
            "SELECT status, deleted_at_ms, recover_until_ms, restored_at_ms
               FROM session_local_delete
              WHERE user_id = $1 AND conv_id = $2",
        )
        .bind(user)
        .bind(conv_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(LocalDeleteState {
            conv_id: conv_id.to_string(),
            status: row.try_get::<String, _>(0)?,
            deleted_at_ms: row.try_get::<i64, _>(1)?.max(0) as u64,
            recover_until_ms: row.try_get::<i64, _>(2)?.max(0) as u64,
            restored_at_ms: row.try_get::<Option<i64>, _>(3)?.map(|v| v.max(0) as u64),
        }))
    }

    /// 列出某用户在恢复窗口内的本地删除会话（回收站），按删除时间倒序。
    pub async fn session_list_deleted(
        &self,
        user: &str,
        now_ms: u64,
    ) -> PgResult<Vec<LocalDeleteState>> {
        let rows = sqlx::query(
            "SELECT conv_id, status, deleted_at_ms, recover_until_ms, restored_at_ms
               FROM session_local_delete
              WHERE user_id = $1 AND status = 'deleted' AND recover_until_ms > $2
              ORDER BY deleted_at_ms DESC",
        )
        .bind(user)
        .bind(now_ms as i64)
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(LocalDeleteState {
                conv_id: row.try_get::<String, _>(0)?,
                status: row.try_get::<String, _>(1)?,
                deleted_at_ms: row.try_get::<i64, _>(2)?.max(0) as u64,
                recover_until_ms: row.try_get::<i64, _>(3)?.max(0) as u64,
                restored_at_ms: row.try_get::<Option<i64>, _>(4)?.map(|v| v.max(0) as u64),
            });
        }
        Ok(out)
    }

    /// 物理清理已过恢复窗口的墓碑（不删服务端消息，只清本机删除记录）。
    pub async fn session_purge_expired_local_deletes(&self, now_ms: u64) -> PgResult<u64> {
        let deleted = sqlx::query(
            "DELETE FROM session_local_delete
              WHERE status = 'deleted' AND recover_until_ms <= $1",
        )
        .bind(now_ms as i64)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(deleted)
    }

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
        let now = now_ms as i64;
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
    ///    投递任务，按 `mailbox.owner_id = conv_id AND seq <= seq` 推进到 `stored`
    ///    （与 SQLite 同一条 UPDATE 语义，仅占位符风格不同）。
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
        let now = wxlike_core::types::now_ms() as i64;
        let seq_i64 = i64::try_from(seq).unwrap_or(i64::MAX);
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
                                    WHERE owner_id = $3 AND seq <= $5)",
            )
            .bind(user)
            .bind(device_id)
            .bind(conv_id)
            .bind(now)
            .bind(seq_i64)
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
        let now = wxlike_core::types::now_ms() as i64;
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

    /// 清空本人在某会话的本地历史水位（对齐 SQLite `MessageStore::clear_local_history`）。
    ///
    /// 仅影响该用户视图：消息仍在 `mailbox`，其他成员与搜索不受影响。事务内：
    /// 1. 投影必须存在且未删除（`deleted = 0`），否则 `PgMessageError::BadOwner`；
    /// 2. `before = min(before_seq, projection.last_seq)`（不超过当前头序）；
    /// 3. 与既有 `cleared_before_seq` 取 `max`，保证水位单调、旧值不能回退；
    /// 4. UPSERT `conversation_clear`；水位实际前进时写一条 `conversation.cleared`
    ///    域事件（对齐 SQLite `emit_event`）。返回写入后的水位。
    pub async fn clear_local_history(
        &self,
        user: &str,
        conv_id: &str,
        before_seq: u64,
    ) -> PgResult<u64> {
        let now = wxlike_core::types::now_ms() as i64;
        let mut tx = self.pool.begin().await?;

        let head: Option<i64> = sqlx::query_scalar(
            "SELECT last_seq FROM conversation_projection
              WHERE conv_id = $1 AND deleted = 0",
        )
        .bind(conv_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(head) = head else {
            return Err(PgMessageError::BadOwner(conv_id.to_string()));
        };
        let before = before_seq.min(head.max(0) as u64) as i64;

        let current: i64 = sqlx::query_scalar(
            "SELECT cleared_before_seq FROM conversation_clear
              WHERE user_id = $1 AND conv_id = $2",
        )
        .bind(user)
        .bind(conv_id)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or(0);
        let next = current.max(before);

        sqlx::query(
            "INSERT INTO conversation_clear(user_id, conv_id, cleared_before_seq, updated_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id, conv_id) DO UPDATE SET
               cleared_before_seq = EXCLUDED.cleared_before_seq,
               updated_at = EXCLUDED.updated_at",
        )
        .bind(user)
        .bind(conv_id)
        .bind(next)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        if next > current {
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
