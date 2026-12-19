//! 原生 PostgreSQL 消息仓储（issue #571 方向 2）。
//!
//! 与 SQLite 版 [`crate::MessageStore`] 并存：SQLite 实现继续服务本地单测与
//! 桌面端，本模块只在服务端运行期由 PG 连接池驱动。所有 SQL 都是 sqlx 原生
//! 异步查询、`$1/$2` 占位符，不做运行时方言字符串改写，也不包 `spawn_blocking`。
//!
//! # 与 SQLite 语义逐项对齐
//!
//! * 序列号：`owner_seq` 单行 `INSERT ... ON CONFLICT DO UPDATE SET seq = seq+1
//!   RETURNING seq`，行锁串行化同一属主的并发分配；分配与 `mailbox` 插入在同一
//!   事务内，`msg_id` 唯一冲突时整体回滚，已递增的 seq 一并撤销，因此提交路径
//!   上序号连续、不重号（重复投递不烧号）。
//! * 时间线读取：`fetch` 升序 `seq > after`、`fetch_before` 降序取页后反转，
//!   限量分别 clamp 到 1..=1000 / 1..=200，游标取本页末条（与 SQLite 一致）。
//! * 已读水位：`ack` 用单条 `INSERT ... ON CONFLICT DO UPDATE ... WHERE
//!   EXCLUDED.last_ack_seq > read_cursor.last_ack_seq RETURNING 1` 原子完成首次写入、
//!   单调前进与陈旧拒绝；冲突但未前进时 `RETURNING` 无行（返回 `false`），游标只进不退。
//!   `unread = MAX(mailbox.seq) - COALESCE(read_cursor.last_ack_seq,0)` 饱和减法。
//! * 归档：`set_archived` 先确认 `conversation_projection` 存在（对齐 SQLite
//!   `ensure_conversation_exists_tx`，缺失报 `BadOwner`），再用一条 UPSERT 写
//!   `conversation_pref`：仅当 `archived` 实际变化时 `version = version + 1`，
//!   重复同值不 bump 版本；新行默认 `version=0`，首次置 true 为 `version=1`。
//!
//! 方向 2 写路径安全子集（#571 RFC）：`append`（事务 + owner_seq + 投影）、
//! `withdraw`（作者校验 + mailbox_change 版本事件 + 最新消息投影刷新）、
//! `members`（member_snapshot 升序全量名单）、`stored_ack`（device_cursor 单调
//! UPSERT + 同事务推进 delivery_task）。以上均由 M019/M020 既有表支撑。
//! 会话列表 `conversations` 另由 M030（G03/0003）的 `session_unread_flag` /
//! `session_local_delete` 两表支撑设备本地手动未读基线与本机删除恢复窗口，
//! 并提供 `session_mark_unread` / `session_clear_unread_flag` / `session_local_delete`
//! / `session_restore_local` / `session_local_delete_get` / `session_list_deleted`
//! / `session_purge_expired_local_deletes` 原生方法（尚未挂 MessageStorePort）。
//! 仍留后续批次：`changes` 变更事件流读取、`withdraw_as` / 时间窗撤回、
//! 成员变更入账（member_log）、conversation_clear 写路径、session_* 方法接入端口
//! 与 W1d/W1c 接线。

use sqlx::postgres::{PgConnection, PgPool, PgPoolOptions};
use sqlx::Row;

use crate::model::{
    channel_class_of, BodyKind, ChannelClass, MailChange, MailError, MailMessage, MemberChange,
    OwnerType,
};
use crate::{
    ConvPrefs, ConversationCursor, ConversationFilter, ConversationPage, ConversationRow,
    ConversationScope, LocalDeleteState, DELETE_RECOVER_WINDOW_MS, MAX_SCOPE_CONVERSATIONS,
};

/// mailbox SELECT 列顺序，必须与 [`row_to_mail`] 的下标一致（同 SQLite `MAIL_COLS`）。
const MAIL_COLS: &str = "seq, msg_id, sender, type_id, payload, sent_at_ms, withdrawn, \
     sender_device, body_kind, edit_version, recalled_at_ms, forward_of";

/// 会话列表预览长度上限，与 SQLite `PREVIEW_MAX_CHARS` 保持一致。
const PREVIEW_MAX_CHARS: usize = 120;

/// 连接池上限：服务端单实例的消息写并发由池容量兜底，避免无限建连。
const MAX_POOL_CONNECTIONS: u32 = 10;

/// `fetch` 单次拉取上限（对齐 SQLite clamp 1..=1000）。
const FETCH_AFTER_MAX: i64 = 1000;

/// `fetch_before` 单次拉取上限（对齐 SQLite clamp 1..=200）。
const FETCH_BEFORE_MAX: i64 = 200;

/// 会话列表单页上限（对齐 SQLite `MAX_PAGE`）。
const CONVERSATIONS_PAGE_MAX: usize = 200;

/// 变更事件 / 成员增量单次拉取上限（对齐 SQLite `changes` / `member_changes_since` clamp 1..=1000）。
const CHANGE_PAGE_MAX: i64 = 1000;

/// mailbox 行尾两列的下标（前 10 列就地读取），与 SQLite `row_to_mail` 对齐。
const C_MAIL_RECALLED: usize = 10;
const C_MAIL_FORWARD_OF: usize = 11;

/// PG 仓储错误：sqlx 错误直接透传，通道校验复用 [`MailError`]。
#[derive(Debug, thiserror::Error)]
pub enum PgMessageError {
    /// 数据库访问失败（连接、约束、SQL 等）。
    #[error("PostgreSQL storage failure: {0}")]
    Sql(#[from] sqlx::Error),
    /// 消息通道未注册或不属于 normal 通道。
    #[error("invalid message channel: {0}")]
    Channel(#[from] MailError),
    /// 会话投影/属主不存在（对齐 SQLite `MailError::BadOwner`）。
    #[error("unknown conversation or owner: {0}")]
    BadOwner(String),
}

/// PG 消息仓储结果别名。
pub type PgResult<T> = std::result::Result<T, PgMessageError>;

/// 原生 PostgreSQL 消息仓储。内部持有连接池，可廉价 `clone` 给并发任务共享。
#[derive(Clone)]
pub struct PgMessageStore {
    pool: PgPool,
}

impl PgMessageStore {
    /// 建立连接池并执行 `SELECT 1` 探活。`url` 为 sqlx 风格 DSN。
    pub async fn open(url: &str) -> PgResult<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(MAX_POOL_CONNECTIONS)
            .connect(url)
            .await?;
        sqlx::query("SELECT 1").execute(&pool).await?;
        Ok(Self { pool })
    }

    /// 从已有连接池构造（测试共享池 / 服务端注入）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 暴露底层池，供测试做断言与清理。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// normal 通道追加：注册表校验 → 事务内分配 seq 并写入时间线与投影。
    ///
    /// `msg_id` 重复时返回 `Ok(None)`（at-least-once 投递下的重复不是错误），
    /// 且事务回滚、不烧 seq；成功返回分配到的 `Some(seq)`。
    pub async fn append(
        &self,
        owner: (OwnerType, &str),
        sender: &str,
        type_id: &str,
        msg_id: &str,
        payload: &str,
    ) -> PgResult<Option<u64>> {
        let ot = owner.0.as_str();
        let oid = owner.1;
        match channel_class_of(type_id) {
            Some(ChannelClass::Normal) => {}
            Some(ChannelClass::HighPriority) => {
                return Err(PgMessageError::Channel(MailError::WrongChannel(
                    type_id.to_string(),
                    "high_priority",
                )));
            }
            Some(ChannelClass::Ephemeral) => {
                return Err(PgMessageError::Channel(MailError::WrongChannel(
                    type_id.to_string(),
                    "ephemeral",
                )));
            }
            None => {
                return Err(PgMessageError::Channel(MailError::UnregisteredType(
                    type_id.to_string(),
                )));
            }
        }

        let now = wxlike_core::types::now_ms() as i64;
        let mut tx = self.pool.begin().await?;

        // 单点原子分配：冲突时在同一行上 +1 并 RETURNING，行锁串行化并发。
        let seq: i64 = sqlx::query_scalar(
            "INSERT INTO owner_seq(owner_type, owner_id, seq) VALUES ($1, $2, 1)
             ON CONFLICT (owner_type, owner_id)
             DO UPDATE SET seq = owner_seq.seq + 1
             RETURNING seq",
        )
        .bind(ot)
        .bind(oid)
        .fetch_one(&mut *tx)
        .await?;

        let inserted = sqlx::query(
            "INSERT INTO mailbox(owner_type, owner_id, seq, msg_id, sender, type_id, payload,
                                 sent_at_ms, withdrawn, sender_device, body_kind, edit_version,
                                 recalled_at_ms, forward_of)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 0, '', 'plain', 0, NULL, NULL)",
        )
        .bind(ot)
        .bind(oid)
        .bind(seq)
        .bind(msg_id)
        .bind(sender)
        .bind(type_id)
        .bind(payload)
        .bind(now)
        .execute(&mut *tx)
        .await;

        match inserted {
            Ok(_) => {
                touch_projection(
                    &mut tx,
                    &ProjectionWrite {
                        ot,
                        oid,
                        seq,
                        sender,
                        type_id,
                        payload,
                        now,
                    },
                )
                .await?;
                tx.commit().await?;
                Ok(Some(seq as u64))
            }
            Err(e) if is_unique_violation(&e) => {
                // 重复 msg_id：回滚 seq 递增，保证提交路径无洞。
                let _ = tx.rollback().await;
                Ok(None)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e.into())
            }
        }
    }

    /// 增量拉取：`after_seq` 之后升序最多 `limit` 条；满页时返回末条 seq 作游标。
    pub async fn fetch(
        &self,
        owner: (OwnerType, &str),
        after_seq: u64,
        limit: usize,
    ) -> PgResult<(Vec<MailMessage>, Option<u64>)> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let limit = limit.clamp(1, FETCH_AFTER_MAX as usize) as i64;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {MAIL_COLS} FROM mailbox
              WHERE owner_type = $1 AND owner_id = $2 AND seq > $3
              ORDER BY seq ASC LIMIT $4"
        )))
        .bind(ot)
        .bind(oid)
        .bind(i64::try_from(after_seq).unwrap_or(i64::MAX))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        let mut mails = Vec::with_capacity(rows.len());
        for row in &rows {
            mails.push(row_to_mail(row)?);
        }
        if mails.len() < limit as usize {
            return Ok((mails, None));
        }
        let next = mails.last().map(|m| m.seq);
        Ok((mails, next))
    }

    /// 历史翻页：`before_seq` 之前降序取 `limit` 条，再反转为升序；
    /// 满页时返回本页最老 seq 作为下一页游标。`before_seq=0` 表示不设上界。
    pub async fn fetch_before(
        &self,
        owner: (OwnerType, &str),
        before_seq: u64,
        limit: usize,
    ) -> PgResult<(Vec<MailMessage>, Option<u64>)> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let limit = limit.clamp(1, FETCH_BEFORE_MAX as usize) as i64;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {MAIL_COLS} FROM mailbox
              WHERE owner_type = $1 AND owner_id = $2 AND ($3 = 0 OR seq < $3)
              ORDER BY seq DESC LIMIT $4"
        )))
        .bind(ot)
        .bind(oid)
        .bind(i64::try_from(before_seq).unwrap_or(i64::MAX))
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        let mut mails = Vec::with_capacity(rows.len());
        for row in &rows {
            mails.push(row_to_mail(row)?);
        }
        if mails.is_empty() {
            return Ok((Vec::new(), None));
        }
        let next_before = mails.last().map(|m| m.seq);
        let exhausted = mails.len() < limit as usize;
        mails.reverse();
        Ok((mails, if exhausted { None } else { next_before }))
    }

    /// 属主当前最大 seq（无消息返回 0）。
    pub async fn head_seq(&self, owner: (OwnerType, &str)) -> PgResult<u64> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let head: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(seq), 0) FROM mailbox WHERE owner_type = $1 AND owner_id = $2",
        )
        .bind(ot)
        .bind(oid)
        .fetch_one(&self.pool)
        .await?;
        Ok(head.max(0) as u64)
    }

    /// 某条消息在属主内的 seq（不存在返回 `None`）。
    pub async fn seq_of(&self, owner: (OwnerType, &str), msg_id: &str) -> PgResult<Option<u64>> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let seq: Option<i64> = sqlx::query_scalar(
            "SELECT seq FROM mailbox WHERE owner_type = $1 AND owner_id = $2 AND msg_id = $3",
        )
        .bind(ot)
        .bind(oid)
        .bind(msg_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(seq.map(|v| v.max(0) as u64))
    }

    /// 断线重连缺口提示（对齐 SQLite [`MessageStore::sync_hint`]）。
    ///
    /// 属主解析顺序与 SQLite 事务内 `owner_type_of` 一致：先查
    /// `conversation_projection.owner_type`（会话投影在消息写入时即建立），
    /// 缺失再回退 `mailbox.owner_type`；两者都无则返回 `None`（未知会话）。
    /// 属主头序 `head <= cursor`（设备已在头部）同样返回 `None`；否则返回
    /// `(cursor + 1, head, head - cursor > ResumePolicy::default().batch)`，
    /// 第三项为“缺口超过一页”的 HTTP 全量拉取提示。
    ///
    /// 注意：这是**范围提示而非授权判定**，与 SQLite 语义一致；设备实际可读范围
    /// 仍由 `resume` 投递任务与 HTTP 成员校验决定。`user`/`device_id` 与 SQLite
    /// 入口一样不参与计算（提示只由会话头序与游标决定）。
    pub async fn sync_hint(
        &self,
        conv_id: &str,
        _user: &str,
        _device_id: &str,
        cursor: u64,
    ) -> PgResult<Option<(u64, u64, bool)>> {
        let Some(owner_type) = self.owner_kind_of(conv_id).await? else {
            return Ok(None);
        };
        let head = self.head_seq((owner_type, conv_id)).await?;
        if head <= cursor {
            return Ok(None);
        }
        // ResumePolicy 在 crate 根导出（见 lib.rs `pub use delivery::ResumePolicy`），
        // 默认 batch = 100；直接引用常量，避免在 PG 侧另写魔法数字。
        let batch = crate::ResumePolicy::default().batch as u64;
        Ok(Some((
            cursor + 1,
            head,
            head.saturating_sub(cursor) > batch,
        )))
    }

    /// 会话 id 对应的信箱属主类型：先会话投影、后信箱行（对齐 SQLite
    /// `owner_type_of` 的优先级）；从未见过该会话返回 `None`。
    async fn owner_kind_of(&self, conv_id: &str) -> PgResult<Option<OwnerType>> {
        let from_projection: Option<String> =
            sqlx::query_scalar("SELECT owner_type FROM conversation_projection WHERE conv_id = $1")
                .bind(conv_id)
                .fetch_optional(&self.pool)
                .await?;
        if let Some(raw) = from_projection {
            return Ok(OwnerType::parse(&raw));
        }
        let from_mailbox: Option<String> =
            sqlx::query_scalar("SELECT owner_type FROM mailbox WHERE owner_id = $1 LIMIT 1")
                .bind(conv_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(from_mailbox.as_deref().and_then(OwnerType::parse))
    }

    /// 已读确认：游标只前进不后退。前进或首次写入返回 `true`，已有更高游标返回 `false`。
    ///
    /// 单条 UPSERT 原子覆盖三种情况：无行→插入（首次 ack 允许任意值）；冲突且新值更大→
    /// 更新前进；冲突但新值不更大→`WHERE` 不成立、`RETURNING` 无行（陈旧 no-op）。
    /// 并发 ack 同一游标时由主键行锁串行化，避免「首次插入被低游标抢占、高游标被
    /// DO NOTHING 吞掉」的丢更新竞态；`WHERE EXCLUDED.last_ack_seq > read_cursor.last_ack_seq`
    /// 保证单调不回退，语义对齐 SQLite `ack` 的条件 UPDATE + 无行插入。
    pub async fn ack(&self, owner: (OwnerType, &str), user: &str, seq: u64) -> PgResult<bool> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let now = wxlike_core::types::now_ms() as i64;

        // 1 行 = 首次插入或单调前进；0 行 = 已有更高游标（陈旧拒绝）。
        let advanced = sqlx::query(
            "INSERT INTO read_cursor(owner_type, owner_id, user_id, last_ack_seq, updated_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (owner_type, owner_id, user_id) DO UPDATE
               SET last_ack_seq = EXCLUDED.last_ack_seq,
                   updated_at = EXCLUDED.updated_at
             WHERE EXCLUDED.last_ack_seq > read_cursor.last_ack_seq
             RETURNING 1",
        )
        .bind(ot)
        .bind(oid)
        .bind(user)
        .bind(i64::try_from(seq).unwrap_or(i64::MAX))
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(advanced == 1)
    }

    /// 未读数 = 属主最新 seq − 个人已读游标，饱和减法（游标超过 head 时为 0）。
    pub async fn unread(&self, owner: (OwnerType, &str), user: &str) -> PgResult<u64> {
        let (ot, oid) = (owner.0.as_str(), owner.1);
        let head: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(seq), 0) FROM mailbox WHERE owner_type = $1 AND owner_id = $2",
        )
        .bind(ot)
        .bind(oid)
        .fetch_one(&self.pool)
        .await?;
        let cursor: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(last_ack_seq), 0) FROM read_cursor
              WHERE owner_type = $1 AND owner_id = $2 AND user_id = $3",
        )
        .bind(ot)
        .bind(oid)
        .bind(user)
        .fetch_one(&self.pool)
        .await?;
        Ok(head.saturating_sub(cursor).max(0) as u64)
    }

    /// 读取用户在某会话的偏好；无行时返回全 false、version=0。
    pub async fn conversation_prefs(&self, user: &str, conv_id: &str) -> PgResult<ConvPrefs> {
        let row = sqlx::query(
            "SELECT pinned, muted, archived, hidden, version FROM conversation_pref
              WHERE user_id = $1 AND conv_id = $2",
        )
        .bind(user)
        .bind(conv_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(ConvPrefs::default());
        };
        Ok(ConvPrefs {
            pinned: row.try_get::<i64, _>(0)? != 0,
            muted: row.try_get::<i64, _>(1)? != 0,
            archived: row.try_get::<i64, _>(2)? != 0,
            hidden: row.try_get::<i64, _>(3)? != 0,
            version: row.try_get::<i64, _>(4)?.max(0) as u64,
        })
    }

    /// 设置会话归档（对齐 SQLite `PrefField::Archived`）。
    ///
    /// 投影缺失时返回 [`PgMessageError::BadOwner`]；重复写同值不 bump version，
    /// 值变化时 version +1。返回写入后的最新偏好。
    pub async fn set_archived(
        &self,
        user: &str,
        conv_id: &str,
        archived: bool,
    ) -> PgResult<ConvPrefs> {
        // 投影存在性校验 + 偏好 UPSERT + 回读收敛进同一事务（#635 P1-5）：
        // 避免"校验后、写入前投影被删"的孤儿偏好，以及写后回读被并发更新污染。
        let mut tx = self.pool.begin().await?;

        let exists: Option<String> =
            sqlx::query_scalar("SELECT conv_id FROM conversation_projection WHERE conv_id = $1")
                .bind(conv_id)
                .fetch_optional(&mut *tx)
                .await?;
        if exists.is_none() {
            // 无写操作；tx 离开作用域自动回滚。
            return Err(PgMessageError::BadOwner(conv_id.to_string()));
        }

        let now = wxlike_core::types::now_ms() as i64;
        let value = archived as i64;
        sqlx::query(
            "INSERT INTO conversation_pref(user_id, conv_id, pinned, muted, archived, hidden, version, updated_at)
             VALUES ($1, $2, 0, 0, $3, 0, CASE WHEN $3 = 1 THEN 1 ELSE 0 END, $4)
             ON CONFLICT (user_id, conv_id) DO UPDATE SET
               archived = EXCLUDED.archived,
               version = conversation_pref.version
                         + CASE WHEN conversation_pref.archived IS DISTINCT FROM EXCLUDED.archived
                               THEN 1 ELSE 0 END,
               updated_at = EXCLUDED.updated_at",
        )
        .bind(user)
        .bind(conv_id)
        .bind(value)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        // 同一事务内回读写入后的偏好，保证返回值即本次提交状态。
        let row = sqlx::query(
            "SELECT pinned, muted, archived, hidden, version FROM conversation_pref
              WHERE user_id = $1 AND conv_id = $2",
        )
        .bind(user)
        .bind(conv_id)
        .fetch_optional(&mut *tx)
        .await?;
        let prefs = match row {
            Some(row) => ConvPrefs {
                pinned: row.try_get::<i64, _>(0)? != 0,
                muted: row.try_get::<i64, _>(1)? != 0,
                archived: row.try_get::<i64, _>(2)? != 0,
                hidden: row.try_get::<i64, _>(3)? != 0,
                version: row.try_get::<i64, _>(4)?.max(0) as u64,
            },
            None => ConvPrefs::default(),
        };
        tx.commit().await?;
        Ok(prefs)
    }

    /// 会话列表（keyset 分页 + 过滤 + 成员范围），PG 账号级 + 设备本地语义。
    ///
    /// 与 SQLite [`MessageStore::conversations`] 逐字段对齐：在
    /// `conversation_projection` + `conversation_pref` + `conversation_clear` +
    /// `read_cursor` 四表 LEFT JOIN 基础上，再 LEFT JOIN `session_unread_flag uf`
    /// 与 `session_local_delete sd`（按 conv_id + user_id）：
    /// * `manual_unread` 由 `last_seq - uf.manual_unread_seq` 饱和减法得到，
    ///   列表 `unread` 用 `GREATEST(派生未读, 手动基线差值)` 叠加；
    /// * 默认列表（`include_deleted=false`）隐藏恢复窗口内的本机删除墓碑
    ///   （`sd.status='deleted' AND recover_until_ms > now`），过期墓碑与
    ///   `restored` 行照常返回；`local_delete_status` / `recover_until_ms` 透传。
    ///
    /// 本方法固定走默认主列表（隐藏窗口内本机删除）；回收站视图用
    /// [`Self::conversations_managed`]。PG 全栈启动仍被 `ensure_stack_message_backend`
    /// 拦截（W1d net 写路径 / W1c platform 投影未完成），本方法目前由 env-gated
    /// 集成测试覆盖；两表由 M030（G03/0003）迁移建立。
    pub async fn conversations(
        &self,
        user: &str,
        scope: ConversationScope<'_>,
        filter: ConversationFilter,
        after: Option<&ConversationCursor>,
        limit: usize,
    ) -> PgResult<ConversationPage> {
        self.conversations_inner(user, scope, filter, after, limit, false)
            .await
    }

    /// 桌面会话管理列表：`include_deleted=true` 时返回恢复窗口内的本机删除会话
    /// （回收站）；默认列表隐藏它们。其余排序 / 未读 / 分页与 [`Self::conversations`]
    /// 一致，对齐 SQLite [`MessageStore::conversations_managed`]。
    pub async fn conversations_managed(
        &self,
        user: &str,
        scope: ConversationScope<'_>,
        filter: ConversationFilter,
        after: Option<&ConversationCursor>,
        limit: usize,
        include_deleted: bool,
    ) -> PgResult<ConversationPage> {
        self.conversations_inner(user, scope, filter, after, limit, include_deleted)
            .await
    }

    async fn conversations_inner(
        &self,
        user: &str,
        scope: ConversationScope<'_>,
        filter: ConversationFilter,
        after: Option<&ConversationCursor>,
        limit: usize,
        include_deleted: bool,
    ) -> PgResult<ConversationPage> {
        let limit = limit.clamp(1, CONVERSATIONS_PAGE_MAX) as i64;

        let scope_ids = conversations_scope_ids(scope)?;
        let sql = build_conversations_sql(&scope_ids);

        let cur_pin = after.map(|c| c.pinned as i64);
        let cur_at = after.map(|c| c.last_at_ms as i64);
        let cur_conv = after.map(|c| c.conv_id.clone());
        let now = wxlike_core::types::now_ms() as i64;

        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(user)
            .bind(filter.archived.map(i64::from))
            .bind(filter.pinned.map(i64::from))
            .bind(filter.muted.map(i64::from))
            .bind(i64::from(filter.include_hidden))
            .bind(cur_pin)
            .bind(cur_at)
            .bind(cur_conv);
        if let Some(ids) = &scope_ids {
            for id in ids {
                query = query.bind(id.clone());
            }
        }
        // 作用域占位符之后依次绑定 include_deleted、now，最后是 limit+1（多取一条判 has_more）。
        query = query
            .bind(i64::from(include_deleted))
            .bind(now)
            .bind(limit + 1);

        let rows = query.fetch_all(&self.pool).await?;
        conversation_page_from_rows(rows, limit)
    }

    // ---- 会话设备本地语义（#571 方向 2，M030 两表；对齐 SQLite session_manage.rs）----
    //
    // 这些方法目前是 PgMessageStore 原生方法，尚未挂到 MessageStorePort（避免与并行
    // 消息仓储代理的 port.rs 改动冲突）；下一批接入端口时在 port.rs 做最小追加。
    // 写路径只落在 session_unread_flag / session_local_delete / conversation_event，
    // 不改 server handler。

    /// 标记未读：把本机手动基线压到 `head-1`，保证未读至少 +1；不触碰共享 read_cursor。
    /// 重复调用以最新 head 为准（UPSERT 覆盖）。投影缺失报 [`PgMessageError::BadOwner`]，
    /// 会话无消息（head<=0）报 [`PgMessageError::Channel`] 包裹的 `InvalidInput`。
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

    /// 作者本人撤回（对齐 SQLite [`MessageStore::withdraw`]，无时间窗 legacy 入口）。
    ///
    /// 等价于 [`PgMessageStore::withdraw_within`] 传 `None`（不设服务端时间窗）；
    /// 作者校验、条件 UPDATE、`mailbox_change` 事件与最新消息投影刷新均由
    /// [`PgMessageStore::withdraw_inner`] 统一完成，语义与 SQLite 完全一致。
    pub async fn withdraw(
        &self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> PgResult<()> {
        self.withdraw_inner(owner, msg_id, actor, None, true).await
    }

    /// 作者撤回 + 可选服务端时间窗（对齐 SQLite [`MessageStore::withdraw_within`]）。
    ///
    /// `window_ms = None` 保持 legacy 无限窗行为；`Some(window)` 时消息年龄
    /// （`now - sent_at_ms`，饱和减法）超过窗口返回
    /// [`MailError::RecallWindowElapsed`]（携带实际年龄，与 SQLite 逐字等价）。
    /// 超窗判定在作者 / 未撤回前置校验通过之后、条件 UPDATE 之前，因此非作者或
    /// 已撤回仍优先返回 [`MailError::WithdrawRefused`]。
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

    /// 管理员代撤（对齐 SQLite [`MessageStore::withdraw_as`]）：**不要求 actor 是
    /// 作者**，权限判断归调用方（平台层 `delete-any-message` 权限点）；变更事件
    /// 的 actor 仍记录实际动手者，谁撤的可查。
    ///
    /// 与作者路径的唯一差别是 UPDATE 不带 `sender = $actor` 条件；消息不存在或
    /// 已撤回（`withdrawn = 0` 条件不满足）统一返回 [`MailError::WithdrawRefused`]。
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

    /// 属主全部成员（对齐 SQLite [`MessageStore::members`]）：读 `member_snapshot`，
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

    /// 设备持久化确认（对齐 SQLite [`MessageStore::stored_ack`]）。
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

    /// 信箱变更事件流（对齐 SQLite [`MessageStore::changes`]）：`since_version`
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

    /// 成员变更入账（对齐 SQLite [`MessageStore::append_member_change`]）。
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

    /// 成员日志头版本（对齐 SQLite [`MessageStore::member_head_version`]）；无记录返回 0。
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

    /// 成员变更增量（对齐 SQLite [`MessageStore::member_changes_since`]）：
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

    /// 清空本人在某会话的本地历史水位（对齐 SQLite [`MessageStore::clear_local_history`]）。
    ///
    /// 仅影响该用户视图：消息仍在 `mailbox`，其他成员与搜索不受影响。事务内：
    /// 1. 投影必须存在且未删除（`deleted = 0`），否则 [`PgMessageError::BadOwner`]；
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

/// 校验并归一化会话成员范围：`All` → `None`；`Only(ids)` → 克隆的 `Some(ids)`，
/// 超 `MAX_SCOPE_CONVERSATIONS` 报通道参数错误（对齐 SQLite）。
fn conversations_scope_ids(scope: ConversationScope<'_>) -> PgResult<Option<Vec<String>>> {
    match scope {
        ConversationScope::All => Ok(None),
        ConversationScope::Only(ids) => {
            if ids.len() > MAX_SCOPE_CONVERSATIONS {
                return Err(PgMessageError::Channel(MailError::InvalidInput(
                    "conversation scope is too large",
                )));
            }
            Ok(Some(ids.to_vec()))
        }
    }
}

/// 构造会话列表查询 SQL：固定 `$1..$8`（user + 过滤 + keyset 游标），
/// 按成员范围追加 `IN` 占位符，随后追加 `include_deleted` / `now` 两个绑定参数，
/// 末尾 `LIMIT` 取 limit+1 判 has_more。
///
/// 列序与 SQLite `LIST_COLUMNS` + `LIST_UNREAD` 对齐：0-14 基础列，
/// 15 `uf.manual_unread_seq`，16 `sd.status`，17 `sd.recover_until_ms`，18 `unread`。
fn build_conversations_sql(scope_ids: &Option<Vec<String>>) -> String {
    let mut sql = String::from(
        "SELECT c.conv_id, c.owner_type, c.last_seq, c.last_at_ms, c.last_sender, \
         c.last_type, c.preview, c.member_count, c.last_withdrawn, \
         COALESCE(p.pinned,0), COALESCE(p.muted,0), COALESCE(p.archived,0), \
         COALESCE(p.hidden,0), COALESCE(p.version,0), COALESCE(cl.cleared_before_seq,0), \
         uf.manual_unread_seq, sd.status, sd.recover_until_ms, \
         GREATEST( \
           CASE WHEN c.last_seq > GREATEST(COALESCE(rc.last_ack_seq,0), \
               COALESCE(cl.cleared_before_seq,0)) \
                THEN c.last_seq - GREATEST(COALESCE(rc.last_ack_seq,0), \
               COALESCE(cl.cleared_before_seq,0)) ELSE 0::bigint END, \
           CASE WHEN uf.manual_unread_seq IS NOT NULL \
                THEN GREATEST(0::bigint, c.last_seq - uf.manual_unread_seq) \
                ELSE 0::bigint END \
         ) AS unread \
         FROM conversation_projection c \
         LEFT JOIN conversation_pref p ON p.conv_id = c.conv_id AND p.user_id = $1 \
         LEFT JOIN conversation_clear cl ON cl.conv_id = c.conv_id AND cl.user_id = $1 \
         LEFT JOIN read_cursor rc ON rc.owner_type = c.owner_type AND rc.owner_id = c.conv_id \
             AND rc.user_id = $1 \
         LEFT JOIN session_unread_flag uf ON uf.conv_id = c.conv_id AND uf.user_id = $1 \
         LEFT JOIN session_local_delete sd ON sd.conv_id = c.conv_id AND sd.user_id = $1 \
         WHERE c.deleted = 0 \
           AND ($2 IS NULL OR COALESCE(p.archived,0) = $2) \
           AND ($3 IS NULL OR COALESCE(p.pinned,0) = $3) \
           AND ($4 IS NULL OR COALESCE(p.muted,0) = $4) \
           AND ($5 = 1 OR COALESCE(p.hidden,0) = 0) \
           AND ($6 IS NULL OR (COALESCE(p.pinned,0), c.last_at_ms, c.conv_id) < ($6,$7,$8))",
    );

    let mut next_param = 9;
    if let Some(ids) = scope_ids {
        if !ids.is_empty() {
            let placeholders: Vec<String> = (0..ids.len())
                .map(|i| format!("${}", next_param + i))
                .collect();
            sql.push_str(" AND c.conv_id IN (");
            sql.push_str(&placeholders.join(","));
            sql.push(')');
            next_param += ids.len();
        } else {
            // 空成员范围：显式空集，避免 IN () 语法错误。
            sql.push_str(" AND FALSE");
        }
    }
    // 本机删除过滤（与 SQLite list_page_query 逐字等价）：include_deleted=1（回收站）
    // 放行全部；否则仅当无墓碑 / 非 deleted / 已过恢复窗口时返回。
    sql.push_str(&format!(
        " AND (${} = 1 OR sd.status IS NULL OR sd.status <> 'deleted' \
         OR sd.recover_until_ms <= ${})",
        next_param,
        next_param + 1
    ));
    next_param += 2;

    sql.push_str(" ORDER BY COALESCE(p.pinned,0) DESC, c.last_at_ms DESC, c.conv_id DESC");
    sql.push_str(&format!(" LIMIT ${next_param}"));
    sql
}

/// 解码一行会话投影（列序与 [`build_conversations_sql`] 的 SELECT 一致）。
/// 15=手动未读基线 seq，16=本机删除状态，17=恢复截止时间，18=叠加后的未读。
fn decode_conversation_row(row: &sqlx::postgres::PgRow) -> PgResult<ConversationRow> {
    let last_seq = row.try_get::<i64, _>(2)?.max(0) as u64;
    let manual_seq = row.try_get::<Option<i64>, _>(15)?;
    // 与 SQLite row_to_conversation 一致：manual_unread = last_seq - 基线（饱和减法）。
    let manual_unread = manual_seq
        .map(|seq| last_seq.saturating_sub(seq.max(0) as u64))
        .unwrap_or(0);
    let unread = row.try_get::<i64, _>(18)?.max(0) as u64;
    Ok(ConversationRow {
        conv_id: row.try_get::<String, _>(0)?,
        owner_type: row.try_get::<String, _>(1)?,
        last_seq,
        last_at_ms: row.try_get::<i64, _>(3)?.max(0) as u64,
        last_sender: row.try_get::<String, _>(4)?,
        last_type: row.try_get::<String, _>(5)?,
        preview: row.try_get::<String, _>(6)?,
        member_count: row.try_get::<i64, _>(7)?.max(0) as u64,
        last_withdrawn: row.try_get::<i64, _>(8)? != 0,
        pinned: row.try_get::<i64, _>(9)? != 0,
        muted: row.try_get::<i64, _>(10)? != 0,
        archived: row.try_get::<i64, _>(11)? != 0,
        hidden: row.try_get::<i64, _>(12)? != 0,
        pref_version: row.try_get::<i64, _>(13)?.max(0) as u64,
        cleared_before_seq: row.try_get::<i64, _>(14)?.max(0) as u64,
        unread,
        manual_unread,
        local_delete_status: row.try_get::<Option<String>, _>(16)?,
        recover_until_ms: row.try_get::<Option<i64>, _>(17)?.map(|v| v.max(0) as u64),
    })
}

/// 把查询行转成分页结果：多取一条判 has_more，截断后生成 keyset 下一页游标。
fn conversation_page_from_rows(
    rows: Vec<sqlx::postgres::PgRow>,
    limit: i64,
) -> PgResult<ConversationPage> {
    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        items.push(decode_conversation_row(row)?);
    }
    let has_more = items.len() > limit as usize;
    if has_more {
        items.truncate(limit as usize);
    }
    let next = if has_more {
        items.last().map(|r| ConversationCursor {
            pinned: r.pinned,
            last_at_ms: r.last_at_ms,
            conv_id: r.conv_id.clone(),
        })
    } else {
        None
    };
    Ok(ConversationPage { items, next })
}

/// PG 唯一约束冲突（SQLSTATE 23505）判定，用于 msg_id 去重。
fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"))
}

/// 把一行 mailbox 解码为 [`MailMessage`]，下标顺序与 [`MAIL_COLS`] 对应。
fn row_to_mail(row: &sqlx::postgres::PgRow) -> PgResult<MailMessage> {
    let body_kind: String = row.try_get(8)?;
    Ok(MailMessage {
        seq: row.try_get::<i64, _>(0)?.max(0) as u64,
        msg_id: row.try_get(1)?,
        sender: row.try_get(2)?,
        type_id: row.try_get(3)?,
        payload: row.try_get(4)?,
        sent_at_ms: row.try_get::<i64, _>(5)?.max(0) as u64,
        withdrawn: row.try_get::<i64, _>(6)? != 0,
        sender_device: row.try_get(7)?,
        body_kind: BodyKind::parse(&body_kind).unwrap_or(BodyKind::Plain),
        edit_version: row.try_get::<i64, _>(9)?.max(0) as u32,
        recalled_at_ms: row
            .try_get::<Option<i64>, _>(C_MAIL_RECALLED)?
            .map(|v| v.max(0) as u64),
        forward_of: row.try_get::<Option<String>, _>(C_MAIL_FORWARD_OF)?,
    })
}

/// 会话列表预览：plain 取前 [`PREVIEW_MAX_CHARS`] 字符（与 SQLite 一致）。
fn preview_of(payload: &str) -> String {
    payload.chars().take(PREVIEW_MAX_CHARS).collect()
}

/// 投影写入所需字段（对齐 SQLite `ProjectionRowInput`）。
struct ProjectionWrite<'a> {
    ot: &'a str,
    oid: &'a str,
    seq: i64,
    sender: &'a str,
    type_id: &'a str,
    payload: &'a str,
    now: i64,
}

/// 写入/刷新会话投影（对齐 SQLite `touch_projection_tx`）。
///
/// `WHERE excluded.last_seq >= conversation_projection.last_seq` 防止乱序回填
/// 把列表头回退；同 seq 的刷新（撤回路径）允许覆盖。
async fn touch_projection(conn: &mut PgConnection, p: &ProjectionWrite<'_>) -> PgResult<()> {
    let preview = preview_of(p.payload);
    sqlx::query(
        "INSERT INTO conversation_projection(
             conv_id, owner_type, last_seq, last_at_ms, last_sender, last_type, preview,
             deleted, last_withdrawn, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 0, 0, $4)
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
    .bind(p.oid)
    .bind(p.ot)
    .bind(p.seq)
    .bind(p.now)
    .bind(p.sender)
    .bind(p.type_id)
    .bind(preview)
    .execute(conn)
    .await?;
    Ok(())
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

/// 解码一行 `mailbox_change` 为 [`MailChange`]（列序与 [`PgMessageStore::changes`] SELECT 一致）。
fn mail_change_from_row(row: &sqlx::postgres::PgRow) -> PgResult<MailChange> {
    Ok(MailChange {
        version: row.try_get::<i64, _>(0)?.max(0) as u64,
        msg_id: row.try_get(1)?,
        kind: row.try_get(2)?,
        actor: row.try_get(3)?,
        at_ms: row.try_get::<i64, _>(4)?.max(0) as u64,
    })
}

/// 解码一行 `member_log` 为 [`MemberChange`]（列序与 [`PgMessageStore::member_changes_since`] SELECT 一致）。
fn member_change_from_row(row: &sqlx::postgres::PgRow) -> PgResult<MemberChange> {
    Ok(MemberChange {
        version: row.try_get::<i64, _>(0)?.max(0) as u64,
        kind: row.try_get(1)?,
        user_id: row.try_get(2)?,
        payload: row.try_get(3)?,
    })
}
