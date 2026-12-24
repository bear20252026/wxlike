//! 历史归档正文的原生 PostgreSQL 仓储（#684 Stage 3B-3a）。
//!
//! 与 SQLite 侧 [`wxlike_core::Store`] 的 `conversations` / `messages` 表逐列
//! 对齐（同一套 bincode `MsgBody` 布局、同一套 keyset 分页/撤回/按 id 取正文语义），
//! 供 server 的 `HistoryArchivePort` 在 PG 后端分派使用。所有 SQL 都是 sqlx 原生
//! 异步查询、`$1/$2` 占位符，**不**包 `spawn_blocking`、不建独立 runtime、不 `block_on`。
//!
//! # 为什么独立于 mailbox（M019/M020）
//!
//! `mailbox` 是排序/未读/投递真相，其 `payload` 只镜像 Text/Notice/注册 Custom
//! （见 [`crate::model::mirror_of`]），丢失图片字节、`quote_of`、`recipients`、
//! Recall 占位等归档渲染字段；归档正文必须无损，故由 M037 的
//! `history_archive_conversations` / `history_archive_messages` 两表承载，与
//! SQLite 侧 core::Store 的归档职责一一对应。
//!
//! # 多实例一致性
//!
//! 仓储持有共享 `PgPool`，多个 server 实例连同一 PG 库时，任一实例 `append` 的
//! 归档行对其它实例的 `bodies_by_msg_ids` / `page_messages` / `message_at` 立即可见
//! （READ COMMITTED 下语句级可见），不再依赖节点本地 SQLite 文件。

use std::collections::HashMap;

use sqlx::postgres::{PgPool, PgPoolOptions, PgRow};
use sqlx::Row;

use wxlike_core::store::{Conversation, StoredMessage};
use wxlike_core::types::{Envelope, MsgBody, MsgId, MsgKind, NO_MSG_ID, PROTOCOL_VERSION};

use crate::pg_store::{now_i64, saturating_i64};

/// 连接池上限：归档读多写少，池容量兜底避免无限建连。
const MAX_POOL_CONNECTIONS: u32 = 8;

/// `page_messages` 单次拉取上限（对齐 SQLite `Store::page_messages` 的 clamp 1..=200）。
const PAGE_LIMIT_MAX: i64 = 200;

/// `search_messages` 候选上限（对齐 SQLite `Store::search_messages` 的 clamp 1..=100）。
const SEARCH_LIMIT_MAX: i64 = 100;

/// PG 原生消息搜索候选（M039）：只携带定位与渲染所需的最小字段；权威正文、撤回、
/// TTL 与可见性复核仍由 server handler 经 `message_at` / `is_withdrawn_by_seq` 等端口完成，
/// 搜索投影永远不是真相。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgMessageSearchHit {
    /// 会话 id（handler 会再次校验该会话在授权集合内）。
    pub conv_id: String,
    /// 会话内 seq（用于 `message_at` 权威取正文）。
    pub seq: i64,
    /// 发送者 id（与 Tantivy `SearchHit.sender` 同形，便于上层统一映射）。
    pub sender: String,
}

/// PG 历史归档仓储错误。
#[derive(Debug, thiserror::Error)]
pub enum PgHistoryArchiveError {
    /// 数据库访问失败（连接、约束、SQL 等）。
    #[error("PostgreSQL history archive failure: {0}")]
    Sql(#[from] sqlx::Error),
    /// 归档正文 bincode 编解码失败（存储损坏或版本不兼容）。
    #[error("history archive body codec failure: {0}")]
    Codec(#[from] bincode::Error),
    /// recipients JSON 序列化失败。
    #[error("history archive recipients JSON failure: {0}")]
    Json(#[from] serde_json::Error),
    /// 未知的消息大类标签（与 core::Store kind_tag/kind_from_tag 对齐）。
    #[error("invalid history archive kind tag: {0}")]
    KindTag(i16),
}

/// PG 历史归档仓储结果别名。
pub type PgHistoryArchiveResult<T> = Result<T, PgHistoryArchiveError>;

/// 原生 PostgreSQL 历史归档仓储。内部持有连接池，可廉价 `clone` 给并发任务共享。
#[derive(Clone)]
pub struct PgHistoryArchive {
    pool: PgPool,
}

impl PgHistoryArchive {
    /// 建立连接池并执行 `SELECT 1` 探活。`url` 为 sqlx 风格 DSN。
    pub async fn open(url: &str) -> PgHistoryArchiveResult<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(MAX_POOL_CONNECTIONS)
            .connect(url)
            .await?;
        sqlx::query("SELECT 1").execute(&pool).await?;
        Ok(Self { pool })
    }

    /// 从已有连接池构造（测试共享池 / 服务端注入，避免重复建池）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 暴露底层池，供测试做断言与清理。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 显式 upsert 一个归档会话（对齐 `Store::upsert_conversation`）。
    pub async fn upsert_conversation(&self, id: &str, title: &str) -> PgHistoryArchiveResult<()> {
        sqlx::query(
            "INSERT INTO history_archive_conversations(id, title, updated_at_ms)
             VALUES ($1, $2, $3)
             ON CONFLICT (id) DO UPDATE SET title = EXCLUDED.title",
        )
        .bind(id)
        .bind(title)
        .bind(now_i64())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 存入一个信封。`Ok(None)` 表示其 `msg_id` 已存在、被幂等丢弃（重复投递）。
    ///
    /// 与 SQLite `Store::append` 一致：先在同一事务内补建会话（首条 DM 可能没有
    /// 显式会话行），再插入消息；`msg_id` 部分唯一索引冲突时 `ON CONFLICT DO NOTHING`
    /// 且 `RETURNING seq` 无行，返回 `None`。
    pub async fn append(
        &self,
        env: &Envelope,
        sealed: bool,
    ) -> PgHistoryArchiveResult<Option<i64>> {
        let body = bincode::serialize(&env.body)?;
        let msg_id: Option<&[u8]> = if env.msg_id == NO_MSG_ID {
            None
        } else {
            Some(env.msg_id.as_slice())
        };
        let quote_of: Option<&[u8]> = env.quote_of.as_ref().map(|q| q.as_slice());
        let recipients = serde_json::to_string(&env.to)?;

        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO history_archive_conversations(id, title, updated_at_ms)
             VALUES ($1, '', $2)
             ON CONFLICT (id) DO UPDATE SET updated_at_ms = EXCLUDED.updated_at_ms",
        )
        .bind(&env.conv_id)
        .bind(saturating_i64(env.sent_at_ms))
        .execute(&mut *tx)
        .await?;

        let row = sqlx::query(
            "INSERT INTO history_archive_messages(
                 conv_id, sender, kind, body, sent_at_ms, sealed,
                 msg_id, quote_of, recipients, withdrawn, search_text)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, FALSE, $10)
             ON CONFLICT DO NOTHING
             RETURNING seq",
        )
        .bind(&env.conv_id)
        .bind(&env.sender)
        .bind(kind_tag(env.kind))
        .bind(body)
        .bind(saturating_i64(env.sent_at_ms))
        .bind(sealed)
        .bind(msg_id)
        .bind(quote_of)
        .bind(recipients)
        .bind(env.body.preview_text())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;

        Ok(row.map(|r| r.get::<i64, _>("seq")))
    }

    /// 按 `msg_id` 批量取归档正文（对齐 `Store::by_msg_ids`）。
    ///
    /// 键为原始 16 字节 `msg_id`；NULL `msg_id` 的旧行不会被命中。
    pub async fn bodies_by_msg_ids(
        &self,
        ids: &[Vec<u8>],
    ) -> PgHistoryArchiveResult<HashMap<Vec<u8>, StoredMessage>> {
        let mut out = HashMap::with_capacity(ids.len());
        if ids.is_empty() {
            return Ok(out);
        }
        // `ids.to_vec()` 绑定为 bytea[]，必须用 `= ANY($1)`；若复用单值的
        // ARCHIVE_SELECT（`msg_id = $1`），PG 会报 `bytea = bytea[]` 类型错误。
        let rows = sqlx::query(ARCHIVE_SELECT_BY_IDS)
            .bind(ids.to_vec())
            .fetch_all(&self.pool)
            .await?;
        for row in &rows {
            let msg_id: Option<Vec<u8>> = row.try_get("msg_id")?;
            if let Some(id) = msg_id {
                out.insert(id, row_to_stored(row)?);
            }
        }
        Ok(out)
    }

    /// 会话内 keyset 分页（对齐 `Store::page_messages`）：`seq < before_seq`
    /// （`before_seq = 0` 表示无界），DESC 取页后反转为升序；`next_before` 为本页
    /// 最老一行的 seq，页未满时为 `None`（已到会话起点）。
    pub async fn page_messages(
        &self,
        conv_id: &str,
        before_seq: i64,
        limit: usize,
    ) -> PgHistoryArchiveResult<(Vec<StoredMessage>, Option<i64>)> {
        let limit = (limit as i64).clamp(1, PAGE_LIMIT_MAX);
        let rows = sqlx::query(
            "SELECT seq, conv_id, sender, kind, body, sent_at_ms, sealed,
                    msg_id, quote_of, recipients, withdrawn
               FROM history_archive_messages
              WHERE conv_id = $1 AND ($2 = 0 OR seq < $2)
              ORDER BY seq DESC
              LIMIT $3",
        )
        .bind(conv_id)
        .bind(before_seq)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        if rows.is_empty() {
            return Ok((Vec::new(), None));
        }
        let next_before = rows.last().map(|r| r.get::<i64, _>("seq"));
        let exhausted = (rows.len() as i64) < limit;
        let mut messages = Vec::with_capacity(rows.len());
        for row in &rows {
            messages.push(row_to_stored(row)?);
        }
        messages.reverse();
        Ok((messages, if exhausted { None } else { next_before }))
    }

    /// 按 `msg_id` 取单条归档消息（对齐 `Store::message_by_id`）。
    pub async fn message_by_id(
        &self,
        msg_id: &[u8],
    ) -> PgHistoryArchiveResult<Option<StoredMessage>> {
        let row = sqlx::query(ARCHIVE_SELECT)
            .bind(msg_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| row_to_stored(&row)).transpose()
    }

    /// 按 `(conv_id, seq)` 取单条消息（对齐 `Store::message_at`）。
    pub async fn message_at(
        &self,
        conv_id: &str,
        seq: i64,
    ) -> PgHistoryArchiveResult<Option<StoredMessage>> {
        let row = sqlx::query(
            "SELECT seq, conv_id, sender, kind, body, sent_at_ms, sealed,
                    msg_id, quote_of, recipients, withdrawn
               FROM history_archive_messages
              WHERE conv_id = $1 AND seq = $2",
        )
        .bind(conv_id)
        .bind(seq)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| row_to_stored(&row)).transpose()
    }

    /// 撤回状态查询（对齐 `Store::is_withdrawn_by_seq`）：行不存在视为未撤回。
    pub async fn is_withdrawn_by_seq(
        &self,
        conv_id: &str,
        seq: i64,
    ) -> PgHistoryArchiveResult<bool> {
        let withdrawn: Option<bool> = sqlx::query_scalar(
            "SELECT withdrawn FROM history_archive_messages
              WHERE conv_id = $1 AND seq = $2",
        )
        .bind(conv_id)
        .bind(seq)
        .fetch_optional(&self.pool)
        .await?;
        Ok(withdrawn.unwrap_or(false))
    }

    /// 列出全部归档会话（对齐 `Store::list_conversations`，按更新时间倒序）。
    pub async fn list_conversations(&self) -> PgHistoryArchiveResult<Vec<Conversation>> {
        let rows = sqlx::query(
            "SELECT id, title, updated_at_ms
               FROM history_archive_conversations
              ORDER BY updated_at_ms DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(Conversation {
                id: row.try_get("id")?,
                title: row.try_get("title")?,
                updated_at_ms: row.try_get::<i64, _>("updated_at_ms")? as u64,
            });
        }
        Ok(out)
    }

    /// 撤回 `target`，仅当 `by_sender` 在 `conv_id` 内是作者且尚未撤回
    /// （对齐 `Store::withdraw` 的 WHERE 绑定，防跨会话/伪造撤回）。
    ///
    /// 命中时把 `withdrawn` 置真并把正文覆盖为撤回占位符（原始正文不可再读）；
    /// 未知 id / 跨会话 / 非作者 / 已撤回均返回 `false`，不改动任何行。
    pub async fn withdraw(
        &self,
        target: &[u8],
        conv_id: &str,
        by_sender: &str,
    ) -> PgHistoryArchiveResult<bool> {
        let placeholder = bincode::serialize(&MsgBody::recalled())?;
        let result = sqlx::query(
            "UPDATE history_archive_messages
                SET withdrawn = TRUE, body = $2, search_text = ''
              WHERE msg_id = $1 AND conv_id = $3 AND sender = $4 AND withdrawn = FALSE",
        )
        .bind(target)
        .bind(placeholder)
        .bind(conv_id)
        .bind(by_sender)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }

    /// 全局消息搜索（#684 Stage 3B-3g，M039）：直接在 M037 归档表的 `search_text`
    /// 投影列上做大小写不敏感子串匹配（`ILIKE` + pg_trgm GIN），跨实例共享，不依赖
    /// 节点本地 `wxlike_core::Store` 或本地 Tantivy 索引。
    ///
    /// 契约与旧 Tantivy 候选路径 / SQLite `Store::search_messages` 对齐：
    /// * `conv_ids` 为空或 `needle` 为空 → 空结果（fail-closed，不做全库扫描）；
    /// * 仅返回 `withdrawn = FALSE` 的行（撤回在 SQL 层排除，撤回占位正文不可搜）；
    /// * `conv_id = ANY(conv_ids)` 把可见会话过滤下推到 SQL（handler 仍逐候选复核）；
    /// * 用户输入中的 `%` / `_` / `\` 经 `escape_like_pattern` 转义为字面量，
    ///   不被当作 ILIKE 模式元字符；
    /// * 结果按 `sent_at_ms DESC, seq DESC`（最新优先）排序，`limit` clamp 到 1..=100。
    ///
    /// 本方法只产出候选 `(conv_id, seq, sender)`；权威正文、TTL、授权复核与最终
    /// limit 截断由 server `search_messages` handler 完成（搜索投影不是真相）。
    pub async fn search_messages(
        &self,
        needle: &str,
        conv_ids: &[String],
        limit: usize,
    ) -> PgHistoryArchiveResult<Vec<PgMessageSearchHit>> {
        if needle.is_empty() || conv_ids.is_empty() {
            return Ok(Vec::new());
        }
        let limit = (limit as i64).clamp(1, SEARCH_LIMIT_MAX);
        let pattern = format!("%{}%", escape_like_pattern(needle));
        let rows = sqlx::query(
            "SELECT conv_id, seq, sender
               FROM history_archive_messages
              WHERE conv_id = ANY($1)
                AND withdrawn = FALSE
                AND search_text ILIKE $2 ESCAPE '\\'
              ORDER BY sent_at_ms DESC, seq DESC
              LIMIT $3",
        )
        .bind(conv_ids.to_vec())
        .bind(pattern)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let mut hits = Vec::with_capacity(rows.len());
        for row in &rows {
            hits.push(PgMessageSearchHit {
                conv_id: row.try_get("conv_id")?,
                seq: row.try_get::<i64, _>("seq")?,
                sender: row.try_get("sender")?,
            });
        }
        Ok(hits)
    }
}

/// 转义 ILIKE/LIKE 模式元字符（`\`、`%`、`_`），使它们按字面量匹配。
/// 转义符固定为反斜杠，与 SQL 中的 `ESCAPE '\\'` 对应。
fn escape_like_pattern(needle: &str) -> String {
    let mut out = String::with_capacity(needle.len());
    for ch in needle.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

/// 按单个 `msg_id` 查归档行的 SELECT 列（与 [`row_to_stored`] 下标/列名一致）。
/// 用于 [`PgHistoryArchive::message_by_id`]，`$1` 绑定单个 `&[u8]`（bytea）。
const ARCHIVE_SELECT: &str = "SELECT seq, conv_id, sender, kind, body, sent_at_ms, sealed, \
     msg_id, quote_of, recipients, withdrawn \
     FROM history_archive_messages WHERE msg_id = $1";

/// 按 `msg_id` 批量查归档行的 SELECT 列。`$1` 绑定 `Vec<Vec<u8>>`（bytea[]），
/// 必须用 `= ANY($1)`；不能复用 [`ARCHIVE_SELECT`] 的 `msg_id = $1`（bytea 与
/// bytea[] 比较会在 PG 运行期报类型错误）。用于 [`PgHistoryArchive::bodies_by_msg_ids`]。
const ARCHIVE_SELECT_BY_IDS: &str = "SELECT seq, conv_id, sender, kind, body, sent_at_ms, sealed, \
     msg_id, quote_of, recipients, withdrawn \
     FROM history_archive_messages WHERE msg_id = ANY($1)";

/// 把一行 PG 归档记录映射回 [`StoredMessage`]，字段语义与 core::Store::row_to_message 一致。
fn row_to_stored(row: &PgRow) -> PgHistoryArchiveResult<StoredMessage> {
    let body_bytes: Vec<u8> = row.try_get("body")?;
    let recipients: String = row.try_get("recipients")?;
    let msg_id: Option<Vec<u8>> = row.try_get("msg_id")?;
    let quote_of: Option<Vec<u8>> = row.try_get("quote_of")?;
    let kind_tag: i16 = row.try_get("kind")?;
    let seq: i64 = row.try_get("seq")?;
    let body: MsgBody = bincode::deserialize(&body_bytes)?;
    let kind = kind_from_tag(kind_tag)?;
    let envelope = Envelope {
        version: PROTOCOL_VERSION,
        conv_id: row.try_get("conv_id")?,
        sender: row.try_get("sender")?,
        to: serde_json::from_str(&recipients).unwrap_or_default(),
        seq: seq as u64,
        kind,
        body,
        sent_at_ms: row.try_get::<i64, _>("sent_at_ms")? as u64,
        msg_id: msg_id.as_deref().map(to_id).unwrap_or(NO_MSG_ID),
        quote_of: quote_of.as_deref().map(to_id),
        receipt: None,
    };
    Ok(StoredMessage {
        seq,
        envelope,
        sealed: row.try_get::<bool, _>("sealed")?,
        withdrawn: row.try_get::<bool, _>("withdrawn")?,
    })
}

/// 16 字节 msg_id 还原；长度异常的脏数据回退为零 id（与 core::Store::to_id 一致）。
fn to_id(bytes: &[u8]) -> MsgId {
    <[u8; 16]>::try_from(bytes).unwrap_or(NO_MSG_ID)
}

/// 消息大类 → PG SMALLINT 标签（对齐 core::Store::kind_tag）。
fn kind_tag(kind: MsgKind) -> i16 {
    match kind {
        MsgKind::Text => 0,
        MsgKind::Blob => 1,
        MsgKind::System => 2,
    }
}

/// PG SMALLINT 标签 → 消息大类（对齐 core::Store::kind_from_tag）。
fn kind_from_tag(tag: i16) -> PgHistoryArchiveResult<MsgKind> {
    match tag {
        0 => Ok(MsgKind::Text),
        1 => Ok(MsgKind::Blob),
        2 => Ok(MsgKind::System),
        other => Err(PgHistoryArchiveError::KindTag(other)),
    }
}
