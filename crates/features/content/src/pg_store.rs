//! 原生 PostgreSQL 内容仓储（issue #682 PR 2.1）。
//!
//! 与 SQLite 版 [`crate::store`] / 同步 [`crate::Content`] 并存：SQLite 实现继续服务
//! 本地单测与桌面端，本模块只在服务端运行期由 `sqlx::PgPool` 驱动，复用 server 主
//! tokio runtime（零独立 runtime），全部 `$1/$2` 原生异步查询，不做方言改写、不包
//! `spawn_blocking`。
//!
//! # 关键不变式（#682 / #657）
//!
//! * **删内容→撤收藏同一事务**：moment/video/article 的 `delete_*_and_revoke_favorites_in_tx`
//!   先 `SELECT ... FOR UPDATE` 校验作者与 active 状态（不存在/越权返回 NotFound，不做
//!   TOCTOU 先查后写），再软删内容、同事务清 `content_index`/`content_media_refs`，随后在
//!   **同一 `PgConnection` 事务**内调用
//!   [`crate::favorites::PgFavoritesStore::revoke_object_favorites_in_tx`] 撤销所有收藏者的
//!   对象收藏；任一步失败整体回滚（回滚后收藏、索引、媒体引用均恢复）。
//! * 点赞/评论计数在事务内随唯一约束增删（`moment_likes`/`moment_comments` 主键去重），
//!   不依赖前端本地 +1；并发重复点赞由主键冲突兜底。
//! * 通知 dedupe 部分唯一索引 `(user_id, dedupe_key) WHERE dedupe_key<>''`，冲突静默
//!   跳过（返回 `None`），不重复插入。
//! * 公开内容索引 `content_index` 写同步删同步，`(kind, doc_id)` 唯一 upsert。
//! * 所有读方法强制 `user_id`/`author_id` 归属或显式可见性过滤；可见性关系/媒体闸端口
//!   由 PR 2.2 挂载层注入服务层，本仓储只做数据访问与事务原语。
//!
//! 本模块**不接 server mount**（PR 2.2 边界）；PR 2.2 可 `PgContentStore::from_pool`
//! 注入 `server/src/content_mount.rs`，并与 `PgFavoritesStore` 共享同一 `PgPool`。

use sqlx::postgres::{PgConnection, PgPool, PgPoolOptions};
use sqlx::Row;

use crate::favorites::PgFavoritesStore;

/// PG 内容仓储错误：sqlx 错误透传，未找到/冲突/入参非法显式区分（fail-closed）。
#[derive(Debug, thiserror::Error)]
pub enum PgContentError {
    #[error("PostgreSQL content storage failure: {0}")]
    Sql(#[from] sqlx::Error),
    #[error("not_found: {0}")]
    NotFound(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("bad_input: {0}")]
    BadInput(String),
    #[error("internal: {0}")]
    Internal(String),
}

/// PG 内容仓储结果别名。
pub type PgResult<T> = std::result::Result<T, PgContentError>;

/// 收藏仓储错误并入内容仓储错误：按变体一一映射，不丢错、不把存储错误伪装成成功
/// （fail-closed）。`Sql` 透传同一个 `sqlx::Error`，业务变体保留原始消息与语义。
impl From<crate::favorites::PgFavoritesError> for PgContentError {
    fn from(err: crate::favorites::PgFavoritesError) -> Self {
        match err {
            crate::favorites::PgFavoritesError::Sql(e) => PgContentError::Sql(e),
            crate::favorites::PgFavoritesError::NotFound(m) => PgContentError::NotFound(m),
            crate::favorites::PgFavoritesError::Conflict(m) => PgContentError::Conflict(m),
            crate::favorites::PgFavoritesError::BadInput(m) => PgContentError::BadInput(m),
            crate::favorites::PgFavoritesError::Internal(m) => PgContentError::Internal(m),
            crate::favorites::PgFavoritesError::Forbidden(m) => PgContentError::Forbidden(m),
        }
    }
}

/// 朋友圈行（media_ids 为 JSON 字符串，与 SQLite `media_ids TEXT DEFAULT '[]'` 对齐）。
#[derive(Clone, Debug)]
pub struct PgMoment {
    pub id: String,
    pub author_id: String,
    pub text: String,
    pub visibility: String,
    pub audience_group: String,
    pub media_ids_json: String,
    pub state: String,
    pub like_count: i64,
    pub comment_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct PgMomentComment {
    pub id: String,
    pub moment_id: String,
    pub author_id: String,
    pub parent_id: String,
    pub depth: i64,
    pub text: String,
    pub state: String,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct PgNotification {
    pub id: String,
    pub user_id: String,
    pub seq: i64,
    pub kind: String,
    pub actor_id: String,
    pub target_kind: String,
    pub target_id: String,
    pub text: String,
    pub dedupe_key: String,
    pub read_at: Option<i64>,
    pub created_at: i64,
}

/// 插入通知的输入参数（聚合为单一结构体，避免 `insert_notification` 参数过多触发
/// clippy `too_many_arguments`；字段与 `content.notifications` 写入列一一对应）。
#[derive(Clone, Debug)]
pub struct PgNotificationInput<'a> {
    pub user_id: &'a str,
    pub seq: i64,
    pub kind: &'a str,
    pub actor_id: &'a str,
    pub target_kind: &'a str,
    pub target_id: &'a str,
    pub text: &'a str,
    pub created_at: i64,
    pub dedupe_key: &'a str,
}

#[derive(Clone, Debug)]
pub struct PgContentIndexRow {
    pub id: String,
    pub kind: String,
    pub doc_id: String,
    pub author_id: String,
    pub audience: String,
    pub text: String,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct PgArticle {
    pub id: String,
    pub publisher_id: String,
    pub author_id: String,
    pub title: String,
    pub doc_json: String,
    pub body_html: String,
    pub state: String,
    pub version: i64,
    pub seq: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub published_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct PgVideoPost {
    pub id: String,
    pub author_id: String,
    pub media_id: String,
    pub caption: String,
    pub state: String,
    pub play_url: String,
    pub duration_ms: i64,
    pub like_count: i64,
    pub comment_count: i64,
    pub created_at: i64,
    pub published_at: i64,
}

/// 视频评论行（`author_name` 由调用方经 [`crate::AuthorNamePort`] 投影，仓储不跨 schema join）。
#[derive(Clone, Debug)]
pub struct PgVideoComment {
    pub id: String,
    pub video_id: String,
    pub author_id: String,
    pub author_name: String,
    pub parent_id: String,
    pub depth: i64,
    pub text: String,
    pub state: String,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct PgStatus {
    pub id: String,
    pub owner_id: String,
    pub kind: String,
    pub text: String,
    pub media_id: String,
    pub audience: String,
    pub background_media_id: String,
    pub version: i64,
    pub state: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub cleared_at: Option<i64>,
}

/// 原生 PostgreSQL 内容仓储。内部持有连接池，可廉价 `clone` 共享。
#[derive(Clone)]
pub struct PgContentStore {
    pool: PgPool,
}

impl PgContentStore {
    /// 建立连接池并 `SELECT 1` 探活。
    pub async fn open(url: &str) -> PgResult<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(10)
            .connect(url)
            .await?;
        sqlx::query("SELECT 1").execute(&pool).await?;
        Ok(Self { pool })
    }

    /// 从已有连接池构造（测试共享池 / 服务端注入）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 暴露底层池，供测试断言与清理。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    // ------------------------------------------------------------------ moments

    /// 发布朋友圈（media_ids 序列化为 JSON 数组字符串）。
    pub async fn publish_moment(
        &self,
        author_id: &str,
        text: &str,
        visibility: &str,
        audience_group: &str,
        media_ids: &[String],
    ) -> PgResult<PgMoment> {
        let now = crate::now_ms_global();
        let id = crate::new_id("mom");
        let media_json = serde_json::to_string(media_ids).unwrap_or_else(|_| "[]".to_string());
        sqlx::query(
            "INSERT INTO content.moments \
             (id, author_id, text, visibility, audience_group, media_ids, state, like_count, comment_count, created_at, updated_at, deleted_at) \
             VALUES ($1,$2,$3,$4,$5,$6,'active',0,0,$7,$7,NULL)",
        )
        .bind(&id)
        .bind(author_id)
        .bind(text)
        .bind(visibility)
        .bind(audience_group)
        .bind(media_json)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_moment(&id)
            .await?
            .ok_or_else(|| PgContentError::NotFound("inserted moment missing".into()))
    }

    /// 取单条朋友圈（不做可见性判定；可见性由服务层结合关系端口处理）。
    pub async fn get_moment(&self, moment_id: &str) -> PgResult<Option<PgMoment>> {
        let row = sqlx::query("SELECT * FROM content.moments WHERE id=$1")
            .bind(moment_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| decode_moment(&r)).transpose()
    }

    /// 公开活跃朋友圈 feed（基础查询；好友/分组可见性由服务层过滤）。
    pub async fn list_active_moments(&self, limit: i64, offset: i64) -> PgResult<Vec<PgMoment>> {
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT * FROM content.moments WHERE state='active' \
             ORDER BY created_at DESC LIMIT $1 OFFSET $2",
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_moment).collect()
    }

    /// 某作者的活跃朋友圈。
    pub async fn list_author_moments(
        &self,
        author_id: &str,
        limit: i64,
        offset: i64,
    ) -> PgResult<Vec<PgMoment>> {
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT * FROM content.moments WHERE author_id=$1 AND state='active' \
             ORDER BY created_at DESC LIMIT $2 OFFSET $3",
        )
        .bind(author_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_moment).collect()
    }

    /// 点赞（事务内唯一约束 + 计数 +1）；返回是否为新点赞（重复点赞 false）。
    pub async fn like_moment(&self, user_id: &str, moment_id: &str) -> PgResult<bool> {
        let now = crate::now_ms_global();
        let mut tx = self.pool.begin().await?;
        let inserted = sqlx::query(
            "INSERT INTO content.moment_likes (moment_id, user_id, created_at) \
             VALUES ($1,$2,$3) ON CONFLICT DO NOTHING RETURNING moment_id",
        )
        .bind(moment_id)
        .bind(user_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        if inserted.is_some() {
            sqlx::query(
                "UPDATE content.moments SET like_count=like_count+1, updated_at=$1 \
                 WHERE id=$2 AND state='active'",
            )
            .bind(now)
            .bind(moment_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(inserted.is_some())
    }

    /// 取消点赞（事务内删除 + 计数饱和 -1）；返回是否实际取消。
    pub async fn unlike_moment(&self, user_id: &str, moment_id: &str) -> PgResult<bool> {
        let now = crate::now_ms_global();
        let mut tx = self.pool.begin().await?;
        let deleted =
            sqlx::query("DELETE FROM content.moment_likes WHERE moment_id=$1 AND user_id=$2")
                .bind(moment_id)
                .bind(user_id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        if deleted > 0 {
            sqlx::query(
                "UPDATE content.moments SET like_count=GREATEST(like_count-1,0), updated_at=$1 \
                 WHERE id=$2 AND state='active'",
            )
            .bind(now)
            .bind(moment_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(deleted > 0)
    }

    /// 评论朋友圈（事务内插入 + 评论计数 +1）。
    pub async fn comment_moment(
        &self,
        author_id: &str,
        moment_id: &str,
        parent_id: &str,
        depth: i64,
        text: &str,
    ) -> PgResult<PgMomentComment> {
        let now = crate::now_ms_global();
        let id = crate::new_id("cmt");
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO content.moment_comments \
             (id, moment_id, author_id, parent_id, depth, text, state, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,'active',$7)",
        )
        .bind(&id)
        .bind(moment_id)
        .bind(author_id)
        .bind(parent_id)
        .bind(depth)
        .bind(text)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE content.moments SET comment_count=comment_count+1, updated_at=$1 \
             WHERE id=$2 AND state='active'",
        )
        .bind(now)
        .bind(moment_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(PgMomentComment {
            id,
            moment_id: moment_id.to_string(),
            author_id: author_id.to_string(),
            parent_id: parent_id.to_string(),
            depth,
            text: text.to_string(),
            state: "active".to_string(),
            created_at: now,
        })
    }

    /// 删帖并在同一事务撤销全部对象收藏（自动提交包装）。返回撤销的收藏行数。
    pub async fn delete_moment_and_revoke_favorites(
        &self,
        author_id: &str,
        moment_id: &str,
    ) -> PgResult<u64> {
        let mut tx = self.pool.begin().await?;
        let revoked =
            Self::delete_moment_and_revoke_favorites_in_tx(&mut tx, author_id, moment_id).await?;
        tx.commit().await?;
        Ok(revoked)
    }

    /// 删帖 + 撤收藏事务原语（调用方持有事务，便于测试回滚）。
    ///
    /// 流程：`SELECT ... FOR UPDATE` 锁定并校验作者/active → 软删 moments →
    /// 同一连接调用 favorites 撤权原语（kind='moment'，user_id='' 撤销所有收藏者）。
    /// 任一步返回 Err，调用方回滚事务，收藏随事务恢复。
    pub async fn delete_moment_and_revoke_favorites_in_tx(
        conn: &mut PgConnection,
        author_id: &str,
        moment_id: &str,
    ) -> PgResult<u64> {
        let locked = sqlx::query(
            "SELECT id FROM content.moments WHERE id=$1 AND author_id=$2 AND state='active' FOR UPDATE",
        )
        .bind(moment_id)
        .bind(author_id)
        .fetch_optional(&mut *conn)
        .await?;
        if locked.is_none() {
            return Err(PgContentError::NotFound(format!(
                "active moment {moment_id} for author {author_id}"
            )));
        }

        let now = crate::now_ms_global();
        sqlx::query(
            "UPDATE content.moments SET state='deleted', deleted_at=$1, updated_at=$1 \
             WHERE id=$2 AND author_id=$3",
        )
        .bind(now)
        .bind(moment_id)
        .bind(author_id)
        .execute(&mut *conn)
        .await?;

        // 同事务清公开内容索引与媒体引用（对齐 SQLite moments.rs:238-243）。
        Self::delete_content_index_in_tx(&mut *conn, "moment", moment_id).await?;
        Self::delete_media_refs_by_ref_in_tx(&mut *conn, "moment", moment_id).await?;

        // 同一事务撤销对象收藏（跨 schema：favorites.favorites）。
        let revoked = PgFavoritesStore::revoke_object_favorites_in_tx(
            &mut *conn, "", "object", "moment", moment_id,
        )
        .await?;
        Ok(revoked)
    }

    // ------------------------------------------------------------- notifications

    /// 插入通知（dedupe_key 部分唯一冲突时返回 None，不重复插入）。
    pub async fn insert_notification(
        &self,
        input: PgNotificationInput<'_>,
    ) -> PgResult<Option<PgNotification>> {
        let id = crate::new_id("ntf");
        let inserted = sqlx::query(
            "INSERT INTO content.notifications \
             (id, user_id, seq, kind, actor_id, target_kind, target_id, text, dedupe_key, read_at, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,NULL,$10) ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(&id)
        .bind(input.user_id)
        .bind(input.seq)
        .bind(input.kind)
        .bind(input.actor_id)
        .bind(input.target_kind)
        .bind(input.target_id)
        .bind(input.text)
        .bind(input.dedupe_key)
        .bind(input.created_at)
        .fetch_optional(&self.pool)
        .await?;
        if inserted.is_none() {
            return Ok(None);
        }
        let row = sqlx::query("SELECT * FROM content.notifications WHERE id=$1")
            .bind(&id)
            .fetch_one(&self.pool)
            .await?;
        Ok(Some(decode_notification(&row)?))
    }

    /// 列出用户通知（seq 倒序，用户隔离）。
    pub async fn list_notifications(
        &self,
        user_id: &str,
        limit: i64,
        offset: i64,
    ) -> PgResult<Vec<PgNotification>> {
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT * FROM content.notifications WHERE user_id=$1 ORDER BY seq DESC LIMIT $2 OFFSET $3",
        )
        .bind(user_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_notification).collect()
    }

    /// 标记用户通知已读；`ids` 为空时标记全部未读。返回更新行数。
    pub async fn mark_notifications_read(&self, user_id: &str, ids: &[String]) -> PgResult<u64> {
        let now = crate::now_ms_global();
        let affected = if ids.is_empty() {
            sqlx::query(
                "UPDATE content.notifications SET read_at=$1 WHERE user_id=$2 AND read_at IS NULL",
            )
            .bind(now)
            .bind(user_id)
            .execute(&self.pool)
            .await?
            .rows_affected()
        } else {
            sqlx::query(
                "UPDATE content.notifications SET read_at=$1 WHERE user_id=$2 AND id = ANY($3) AND read_at IS NULL",
            )
            .bind(now)
            .bind(user_id)
            .bind(ids)
            .execute(&self.pool)
            .await?
            .rows_affected()
        };
        Ok(affected)
    }

    // ------------------------------------------------------------- content index

    /// 公开内容索引 upsert（`(kind, doc_id)` 唯一）。
    pub async fn upsert_content_index(
        &self,
        kind: &str,
        doc_id: &str,
        author_id: &str,
        audience: &str,
        text: &str,
    ) -> PgResult<()> {
        let now = crate::now_ms_global();
        let id = crate::new_id("idx");
        sqlx::query(
            "INSERT INTO content.content_index (id, kind, doc_id, author_id, audience, text, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7) \
             ON CONFLICT (kind, doc_id) DO UPDATE SET \
               author_id=EXCLUDED.author_id, audience=EXCLUDED.audience, \
               text=EXCLUDED.text, created_at=EXCLUDED.created_at",
        )
        .bind(&id)
        .bind(kind)
        .bind(doc_id)
        .bind(author_id)
        .bind(audience)
        .bind(text)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 搜索公开内容索引（ILIKE，可选 kind 过滤）。
    pub async fn search_content_index(
        &self,
        query: &str,
        kind_filter: Option<&str>,
        limit: i64,
    ) -> PgResult<Vec<PgContentIndexRow>> {
        let limit = limit.clamp(1, 200);
        let escaped = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let like = format!("%{escaped}%");
        let rows = match kind_filter {
            Some(kind) => sqlx::query(
                "SELECT * FROM content.content_index WHERE kind=$1 AND text ILIKE $2 ESCAPE '\\' \
                     ORDER BY created_at DESC LIMIT $3",
            )
            .bind(kind)
            .bind(like)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?,
            None => {
                sqlx::query(
                    "SELECT * FROM content.content_index WHERE text ILIKE $1 ESCAPE '\\' \
                     ORDER BY created_at DESC LIMIT $2",
                )
                .bind(like)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.iter().map(decode_content_index).collect()
    }

    /// 删除公开内容索引（自动提交单语句）。
    pub async fn delete_content_index(&self, kind: &str, doc_id: &str) -> PgResult<()> {
        let mut tx = self.pool.begin().await?;
        Self::delete_content_index_in_tx(&mut tx, kind, doc_id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// 删除公开内容索引（在调用方事务内）：删帖同事务清索引，失败整体回滚。
    pub async fn delete_content_index_in_tx(
        conn: &mut PgConnection,
        kind: &str,
        doc_id: &str,
    ) -> PgResult<()> {
        sqlx::query("DELETE FROM content.content_index WHERE kind=$1 AND doc_id=$2")
            .bind(kind)
            .bind(doc_id)
            .execute(&mut *conn)
            .await?;
        Ok(())
    }

    // -------------------------------------------------------------- media refs

    /// 登记媒体引用（`(kind, ref_id, media_id)` 唯一，重复幂等）。
    pub async fn add_media_ref(
        &self,
        owner_id: &str,
        media_id: &str,
        kind: &str,
        ref_id: &str,
    ) -> PgResult<()> {
        let now = crate::now_ms_global();
        let id = crate::new_id("mref");
        sqlx::query(
            "INSERT INTO content.content_media_refs (id, owner_id, media_id, kind, ref_id, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (kind, ref_id, media_id) DO NOTHING",
        )
        .bind(&id)
        .bind(owner_id)
        .bind(media_id)
        .bind(kind)
        .bind(ref_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 按引用删除媒体引用（自动提交）。返回删除行数。
    pub async fn delete_media_refs_by_ref(&self, kind: &str, ref_id: &str) -> PgResult<u64> {
        let mut tx = self.pool.begin().await?;
        let affected = Self::delete_media_refs_by_ref_in_tx(&mut tx, kind, ref_id).await?;
        tx.commit().await?;
        Ok(affected)
    }

    /// 按引用删除媒体引用（在调用方事务内）：删帖同事务清媒体引用，失败整体回滚。
    pub async fn delete_media_refs_by_ref_in_tx(
        conn: &mut PgConnection,
        kind: &str,
        ref_id: &str,
    ) -> PgResult<u64> {
        let affected =
            sqlx::query("DELETE FROM content.content_media_refs WHERE kind=$1 AND ref_id=$2")
                .bind(kind)
                .bind(ref_id)
                .execute(&mut *conn)
                .await?
                .rows_affected();
        Ok(affected)
    }

    // ----------------------------------------------------------------- articles

    /// 创建文章（draft）。
    pub async fn create_article(
        &self,
        publisher_id: &str,
        author_id: &str,
        title: &str,
        doc_json: &str,
        body_html: &str,
    ) -> PgResult<PgArticle> {
        let now = crate::now_ms_global();
        let id = crate::new_id("art");
        sqlx::query(
            "INSERT INTO content.articles \
             (id, publisher_id, author_id, title, doc_json, body_html, state, version, seq, created_at, updated_at, published_at) \
             VALUES ($1,$2,$3,$4,$5,$6,'draft',1,0,$7,$7,NULL)",
        )
        .bind(&id)
        .bind(publisher_id)
        .bind(author_id)
        .bind(title)
        .bind(doc_json)
        .bind(body_html)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_article(&id)
            .await?
            .ok_or_else(|| PgContentError::NotFound("inserted article missing".into()))
    }

    /// 取文章。
    pub async fn get_article(&self, article_id: &str) -> PgResult<Option<PgArticle>> {
        let row = sqlx::query("SELECT * FROM content.articles WHERE id=$1")
            .bind(article_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| decode_article(&r)).transpose()
    }

    /// 列出公众号文章（state 过滤可选）。
    pub async fn list_articles_by_publisher(
        &self,
        publisher_id: &str,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> PgResult<Vec<PgArticle>> {
        let limit = limit.clamp(1, 200);
        let rows = match state {
            Some(s) => {
                sqlx::query(
                    "SELECT * FROM content.articles WHERE publisher_id=$1 AND state=$2 \
                     ORDER BY seq DESC, created_at DESC LIMIT $3 OFFSET $4",
                )
                .bind(publisher_id)
                .bind(s)
                .bind(limit)
                .bind(offset)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT * FROM content.articles WHERE publisher_id=$1 \
                     ORDER BY seq DESC, created_at DESC LIMIT $2 OFFSET $3",
                )
                .bind(publisher_id)
                .bind(limit)
                .bind(offset)
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.iter().map(decode_article).collect()
    }

    /// 发布文章（draft→published，version+1，写 published_at）；返回是否状态变化。
    pub async fn publish_article(&self, article_id: &str, publisher_id: &str) -> PgResult<bool> {
        let now = crate::now_ms_global();
        let affected = sqlx::query(
            "UPDATE content.articles SET state='published', version=version+1, published_at=$1, updated_at=$1 \
             WHERE id=$2 AND publisher_id=$3 AND state='draft'",
        )
        .bind(now)
        .bind(article_id)
        .bind(publisher_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected > 0)
    }

    /// 删除文章（仅作者，自动提交原子事务）：软删 + 清索引/媒体引用 + 撤对象收藏。
    /// 对齐 SQLite `articles.rs` article_delete；不存在/越权返回 NotFound（fail-closed）。
    pub async fn delete_article(&self, author_id: &str, article_id: &str) -> PgResult<bool> {
        let mut tx = self.pool.begin().await?;
        Self::delete_article_and_revoke_favorites_in_tx(&mut tx, author_id, article_id).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// 删文章 + 撤收藏事务原语（调用方持有事务，便于测试回滚）。
    ///
    /// `SELECT ... FOR UPDATE` 校验作者与未删除状态 → 软删 `articles` →
    /// 同事务清 `content_index`/`content_media_refs` → 撤 `kind='article'` 对象收藏；
    /// 任一步失败整体回滚。
    pub async fn delete_article_and_revoke_favorites_in_tx(
        conn: &mut PgConnection,
        author_id: &str,
        article_id: &str,
    ) -> PgResult<u64> {
        let locked = sqlx::query(
            "SELECT id FROM content.articles \
             WHERE id=$1 AND author_id=$2 AND state <> 'deleted' FOR UPDATE",
        )
        .bind(article_id)
        .bind(author_id)
        .fetch_optional(&mut *conn)
        .await?;
        if locked.is_none() {
            return Err(PgContentError::NotFound(format!(
                "active article {article_id} for author {author_id}"
            )));
        }

        let now = crate::now_ms_global();
        sqlx::query(
            "UPDATE content.articles SET state='deleted', updated_at=$1 \
             WHERE id=$2 AND author_id=$3",
        )
        .bind(now)
        .bind(article_id)
        .bind(author_id)
        .execute(&mut *conn)
        .await?;

        Self::delete_content_index_in_tx(&mut *conn, "article", article_id).await?;
        Self::delete_media_refs_by_ref_in_tx(&mut *conn, "article", article_id).await?;
        let revoked = PgFavoritesStore::revoke_object_favorites_in_tx(
            &mut *conn, "", "object", "article", article_id,
        )
        .await?;
        Ok(revoked)
    }

    // ------------------------------------------------------------------- videos

    /// 发布视频号内容（`(author_id, media_id)` 唯一）。
    pub async fn publish_video(
        &self,
        author_id: &str,
        media_id: &str,
        caption: &str,
        play_url: &str,
        duration_ms: i64,
    ) -> PgResult<PgVideoPost> {
        let now = crate::now_ms_global();
        let id = crate::new_id("vid");
        sqlx::query(
            "INSERT INTO content.video_posts \
             (id, author_id, media_id, caption, state, play_url, duration_ms, like_count, comment_count, created_at, published_at) \
             VALUES ($1,$2,$3,$4,'published',$5,$6,0,0,$7,$7) \
             ON CONFLICT (author_id, media_id) DO NOTHING",
        )
        .bind(&id)
        .bind(author_id)
        .bind(media_id)
        .bind(caption)
        .bind(play_url)
        .bind(duration_ms)
        .bind(now)
        .execute(&self.pool)
        .await?;
        let row =
            sqlx::query("SELECT * FROM content.video_posts WHERE author_id=$1 AND media_id=$2")
                .bind(author_id)
                .bind(media_id)
                .fetch_one(&self.pool)
                .await?;
        decode_video(&row)
    }

    /// 视频 feed（published，按发布时间倒序）。
    pub async fn list_video_feed(&self, limit: i64, offset: i64) -> PgResult<Vec<PgVideoPost>> {
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT * FROM content.video_posts WHERE state='published' \
             ORDER BY published_at DESC LIMIT $1 OFFSET $2",
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_video).collect()
    }

    /// 视频点赞（事务 + 计数）。
    pub async fn like_video(&self, user_id: &str, video_id: &str) -> PgResult<bool> {
        let now = crate::now_ms_global();
        let mut tx = self.pool.begin().await?;
        let inserted = sqlx::query(
            "INSERT INTO content.video_likes (video_id, user_id, created_at) VALUES ($1,$2,$3) \
             ON CONFLICT DO NOTHING RETURNING video_id",
        )
        .bind(video_id)
        .bind(user_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        if inserted.is_some() {
            sqlx::query("UPDATE content.video_posts SET like_count=like_count+1 WHERE id=$1")
                .bind(video_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(inserted.is_some())
    }

    /// 视频取消点赞。
    pub async fn unlike_video(&self, user_id: &str, video_id: &str) -> PgResult<bool> {
        let mut tx = self.pool.begin().await?;
        let deleted =
            sqlx::query("DELETE FROM content.video_likes WHERE video_id=$1 AND user_id=$2")
                .bind(video_id)
                .bind(user_id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
        if deleted > 0 {
            sqlx::query(
                "UPDATE content.video_posts SET like_count=GREATEST(like_count-1,0) WHERE id=$1",
            )
            .bind(video_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(deleted > 0)
    }

    /// 关注创作者（幂等）。
    pub async fn follow_video(&self, user_id: &str, creator_id: &str) -> PgResult<()> {
        let now = crate::now_ms_global();
        sqlx::query(
            "INSERT INTO content.video_follows (creator_id, user_id, created_at) VALUES ($1,$2,$3) \
             ON CONFLICT DO NOTHING",
        )
        .bind(creator_id)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 取消关注。
    pub async fn unfollow_video(&self, user_id: &str, creator_id: &str) -> PgResult<bool> {
        let affected =
            sqlx::query("DELETE FROM content.video_follows WHERE creator_id=$1 AND user_id=$2")
                .bind(creator_id)
                .bind(user_id)
                .execute(&self.pool)
                .await?
                .rows_affected();
        Ok(affected > 0)
    }

    /// 视频评论列表（复合 keyset `(created_at DESC, id DESC)`，同毫秒跨页不丢/不重）。
    ///
    /// `cursor = Some((created_at, id))` 为上一页末条；`None` 取首页。`author_names`
    /// 为可选的作者显示名投影端口（content schema 不冗余用户表，避免跨 schema join）；
    /// 传 `None` 时 `author_name` 为空串。仅返回 `state='active'` 评论。
    pub async fn video_comments_list(
        &self,
        video_id: &str,
        cursor: Option<(i64, String)>,
        limit: i64,
        author_names: Option<&dyn crate::AuthorNamePort>,
    ) -> PgResult<Vec<PgVideoComment>> {
        let limit = limit.clamp(1, 100);
        let (cur_ts, cur_id) = cursor.unzip();
        let rows = sqlx::query(
            "SELECT id,video_id,author_id,parent_id,depth,text,state,created_at \
             FROM content.video_comments \
             WHERE video_id=$1 AND state='active' \
               AND ($2::bigint IS NULL OR created_at < $2 \
                    OR (created_at = $2 AND id < $3)) \
             ORDER BY created_at DESC, id DESC LIMIT $4",
        )
        .bind(video_id)
        .bind(cur_ts)
        .bind(cur_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let mut comment = decode_video_comment(row)?;
            if let Some(names) = author_names {
                comment.author_name = names.author_name(&comment.author_id).unwrap_or_default();
            }
            out.push(comment);
        }
        Ok(out)
    }

    /// 软删视频评论（视频作者或评论作者可删），同事务重算 `comment_count`。
    ///
    /// `SELECT ... FOR UPDATE` 先校验评论与视频归属（不存在 → NotFound，越权 → Forbidden），
    /// 再 `state='deleted'` 并在同一事务内重算 active 评论数；任一步失败整体回滚。
    pub async fn video_comment_delete(
        &self,
        viewer: &str,
        video_id: &str,
        comment_id: &str,
    ) -> PgResult<()> {
        let mut tx = self.pool.begin().await?;
        let locked = sqlx::query(
            "SELECT v.author_id AS video_author, c.author_id AS comment_author \
             FROM content.video_posts v \
             JOIN content.video_comments c ON c.video_id = v.id \
             WHERE v.id=$1 AND c.id=$2 AND c.state='active' FOR UPDATE",
        )
        .bind(video_id)
        .bind(comment_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = locked else {
            return Err(PgContentError::NotFound(format!(
                "active comment {comment_id} on video {video_id}"
            )));
        };
        let video_author: String = row.try_get("video_author")?;
        let comment_author: String = row.try_get("comment_author")?;
        if video_author != viewer && comment_author != viewer {
            return Err(PgContentError::Forbidden(
                "只能删除自己的评论或自己视频下的评论".into(),
            ));
        }
        let affected = sqlx::query(
            "UPDATE content.video_comments SET state='deleted' \
             WHERE id=$1 AND video_id=$2 AND state='active'",
        )
        .bind(comment_id)
        .bind(video_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if affected == 0 {
            return Err(PgContentError::NotFound(format!("comment {comment_id}")));
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM content.video_comments WHERE video_id=$1 AND state='active'",
        )
        .bind(video_id)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("UPDATE content.video_posts SET comment_count=$1 WHERE id=$2")
            .bind(count)
            .bind(video_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// 删除视频（仅作者，自动提交原子事务）：软删 + 清索引/媒体引用 + 撤对象收藏。
    /// 对齐 SQLite `videos.rs` video_delete；不存在/越权返回 NotFound（fail-closed）。
    pub async fn delete_video(&self, author_id: &str, video_id: &str) -> PgResult<bool> {
        let mut tx = self.pool.begin().await?;
        Self::delete_video_and_revoke_favorites_in_tx(&mut tx, author_id, video_id).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// 删视频 + 撤收藏事务原语（调用方持有事务，便于测试回滚）。
    ///
    /// `SELECT ... FOR UPDATE` 校验作者与 published 状态 → 软删 `video_posts`
    /// （该表无 updated_at 列）→ 同事务清 `content_index`/`content_media_refs` →
    /// 撤 `kind='video'` 对象收藏；任一步失败整体回滚。
    pub async fn delete_video_and_revoke_favorites_in_tx(
        conn: &mut PgConnection,
        author_id: &str,
        video_id: &str,
    ) -> PgResult<u64> {
        let locked = sqlx::query(
            "SELECT id FROM content.video_posts \
             WHERE id=$1 AND author_id=$2 AND state='published' FOR UPDATE",
        )
        .bind(video_id)
        .bind(author_id)
        .fetch_optional(&mut *conn)
        .await?;
        if locked.is_none() {
            return Err(PgContentError::NotFound(format!(
                "active published video {video_id} for author {author_id}"
            )));
        }

        sqlx::query("UPDATE content.video_posts SET state='deleted' WHERE id=$1 AND author_id=$2")
            .bind(video_id)
            .bind(author_id)
            .execute(&mut *conn)
            .await?;

        Self::delete_content_index_in_tx(&mut *conn, "video", video_id).await?;
        Self::delete_media_refs_by_ref_in_tx(&mut *conn, "video", video_id).await?;
        let revoked = PgFavoritesStore::revoke_object_favorites_in_tx(
            &mut *conn, "", "object", "video", video_id,
        )
        .await?;
        Ok(revoked)
    }

    // ------------------------------------------------------------------- status

    /// 设置状态（新建 active 行，expires_at = now + ttl_ms）。
    pub async fn set_status(
        &self,
        owner_id: &str,
        kind: &str,
        text: &str,
        media_id: &str,
        audience: &str,
        background_media_id: &str,
        ttl_ms: i64,
    ) -> PgResult<PgStatus> {
        let now = crate::now_ms_global();
        let id = crate::new_id("sts");
        let expires_at = now + ttl_ms.max(0);
        sqlx::query(
            "INSERT INTO content.statuses \
             (id, owner_id, kind, text, media_id, audience, background_media_id, version, state, created_at, expires_at, cleared_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,1,'active',$8,$9,NULL)",
        )
        .bind(&id)
        .bind(owner_id)
        .bind(kind)
        .bind(text)
        .bind(media_id)
        .bind(audience)
        .bind(background_media_id)
        .bind(now)
        .bind(expires_at)
        .execute(&self.pool)
        .await?;
        self.get_status(&id)
            .await?
            .ok_or_else(|| PgContentError::NotFound("inserted status missing".into()))
    }

    /// 列出用户可见状态（owner 本人；audience 过滤由服务层结合关系端口细化）。
    pub async fn list_statuses(&self, owner_id: &str, limit: i64) -> PgResult<Vec<PgStatus>> {
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT * FROM content.statuses WHERE owner_id=$1 AND state='active' \
             ORDER BY created_at DESC LIMIT $2",
        )
        .bind(owner_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_status).collect()
    }

    /// 取状态。
    pub async fn get_status(&self, status_id: &str) -> PgResult<Option<PgStatus>> {
        let row = sqlx::query("SELECT * FROM content.statuses WHERE id=$1")
            .bind(status_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| decode_status(&r)).transpose()
    }

    /// 手动清除状态（仅 owner，state=cleared + cleared_at）。
    ///
    /// §9.3②：与到期 sweep 不同，**手动清除不撤销对象收藏**（保留用户主动收藏的引用，
    /// 仅把状态置 cleared）；但必须在同一事务内补写 `status_audit(action='clear',
    /// reason='manual')` 留痕。无 active 行返回 `Ok(false)`（不写审计）。
    pub async fn clear_status(&self, owner_id: &str, status_id: &str) -> PgResult<bool> {
        let now = crate::now_ms_global();
        let mut tx = self.pool.begin().await?;
        let affected = sqlx::query(
            "UPDATE content.statuses SET state='cleared', cleared_at=$1 \
             WHERE id=$2 AND owner_id=$3 AND state='active'",
        )
        .bind(now)
        .bind(status_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if affected == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO content.status_audit (id,status_id,owner_id,action,reason,at_ms) \
             VALUES ($1,$2,$3,'clear','manual',$4)",
        )
        .bind(crate::new_id("aud"))
        .bind(status_id)
        .bind(owner_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// 到期状态批量 sweep（§9.3①）：自动提交事务版本，返回 swept 数量。
    pub async fn sweep_expired_statuses(&self, now_ms: i64) -> PgResult<u64> {
        let mut tx = self.pool.begin().await?;
        let swept = Self::sweep_expired_statuses_in_tx(&mut tx, now_ms).await?;
        tx.commit().await?;
        Ok(swept)
    }

    /// 到期 sweep 事务原语（调用方持有事务，便于测试回滚）。
    ///
    /// 在**同一 PG 事务**内对每条 `state='active' AND expires_at<=now` 的状态：
    /// 1. `SELECT ... FOR UPDATE` 锁定；2. 置 `state='expired'`；3. 写
    /// `status_audit(action='expire', reason='ttl_24h')`；4. 经
    /// [`PgFavoritesStore::revoke_object_favorites_in_tx`] 撤销 `kind='status'` 对象收藏。
    /// 任一步失败整体回滚（回滚后状态仍 active、审计与收藏均恢复）。
    pub async fn sweep_expired_statuses_in_tx(
        conn: &mut PgConnection,
        now_ms: i64,
    ) -> PgResult<u64> {
        let expired = sqlx::query(
            "SELECT id, owner_id FROM content.statuses \
             WHERE state='active' AND expires_at <= $1 FOR UPDATE",
        )
        .bind(now_ms)
        .fetch_all(&mut *conn)
        .await?;
        let mut swept = 0u64;
        for row in &expired {
            let status_id: String = row.try_get("id")?;
            let owner_id: String = row.try_get("owner_id")?;
            sqlx::query("UPDATE content.statuses SET state='expired' WHERE id=$1")
                .bind(&status_id)
                .execute(&mut *conn)
                .await?;
            sqlx::query(
                "INSERT INTO content.status_audit (id,status_id,owner_id,action,reason,at_ms) \
                 VALUES ($1,$2,$3,'expire','ttl_24h',$4)",
            )
            .bind(crate::new_id("aud"))
            .bind(&status_id)
            .bind(&owner_id)
            .bind(now_ms)
            .execute(&mut *conn)
            .await?;
            // 同事务撤 kind='status' 对象收藏（source_kind='object'）；失败 `?` 回滚整批。
            PgFavoritesStore::revoke_object_favorites_in_tx(
                &mut *conn, "", "object", "status", &status_id,
            )
            .await?;
            swept += 1;
        }
        Ok(swept)
    }

    /// 状态反应（幂等，主键 (status_id,user_id)）。
    pub async fn react_status(&self, user_id: &str, status_id: &str) -> PgResult<()> {
        let now = crate::now_ms_global();
        sqlx::query(
            "INSERT INTO content.status_reactions (status_id, user_id, created_at) VALUES ($1,$2,$3) \
             ON CONFLICT DO NOTHING",
        )
        .bind(status_id)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

// --------------------------------------------------------------------------- decoders

fn decode_moment(row: &sqlx::postgres::PgRow) -> PgResult<PgMoment> {
    Ok(PgMoment {
        id: row.try_get("id")?,
        author_id: row.try_get("author_id")?,
        text: row.try_get("text")?,
        visibility: row.try_get("visibility")?,
        audience_group: row.try_get("audience_group")?,
        media_ids_json: row.try_get("media_ids")?,
        state: row.try_get("state")?,
        like_count: row.try_get("like_count")?,
        comment_count: row.try_get("comment_count")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        deleted_at: row.try_get("deleted_at")?,
    })
}

fn decode_notification(row: &sqlx::postgres::PgRow) -> PgResult<PgNotification> {
    Ok(PgNotification {
        id: row.try_get("id")?,
        user_id: row.try_get("user_id")?,
        seq: row.try_get("seq")?,
        kind: row.try_get("kind")?,
        actor_id: row.try_get("actor_id")?,
        target_kind: row.try_get("target_kind")?,
        target_id: row.try_get("target_id")?,
        text: row.try_get("text")?,
        dedupe_key: row.try_get("dedupe_key")?,
        read_at: row.try_get("read_at")?,
        created_at: row.try_get("created_at")?,
    })
}

fn decode_content_index(row: &sqlx::postgres::PgRow) -> PgResult<PgContentIndexRow> {
    Ok(PgContentIndexRow {
        id: row.try_get("id")?,
        kind: row.try_get("kind")?,
        doc_id: row.try_get("doc_id")?,
        author_id: row.try_get("author_id")?,
        audience: row.try_get("audience")?,
        text: row.try_get("text")?,
        created_at: row.try_get("created_at")?,
    })
}

fn decode_article(row: &sqlx::postgres::PgRow) -> PgResult<PgArticle> {
    Ok(PgArticle {
        id: row.try_get("id")?,
        publisher_id: row.try_get("publisher_id")?,
        author_id: row.try_get("author_id")?,
        title: row.try_get("title")?,
        doc_json: row.try_get("doc_json")?,
        body_html: row.try_get("body_html")?,
        state: row.try_get("state")?,
        version: row.try_get("version")?,
        seq: row.try_get("seq")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
        published_at: row.try_get("published_at")?,
    })
}

fn decode_video(row: &sqlx::postgres::PgRow) -> PgResult<PgVideoPost> {
    Ok(PgVideoPost {
        id: row.try_get("id")?,
        author_id: row.try_get("author_id")?,
        media_id: row.try_get("media_id")?,
        caption: row.try_get("caption")?,
        state: row.try_get("state")?,
        play_url: row.try_get("play_url")?,
        duration_ms: row.try_get("duration_ms")?,
        like_count: row.try_get("like_count")?,
        comment_count: row.try_get("comment_count")?,
        created_at: row.try_get("created_at")?,
        published_at: row.try_get("published_at")?,
    })
}

fn decode_video_comment(row: &sqlx::postgres::PgRow) -> PgResult<PgVideoComment> {
    Ok(PgVideoComment {
        id: row.try_get("id")?,
        video_id: row.try_get("video_id")?,
        author_id: row.try_get("author_id")?,
        author_name: String::new(),
        parent_id: row.try_get("parent_id")?,
        depth: row.try_get("depth")?,
        text: row.try_get("text")?,
        state: row.try_get("state")?,
        created_at: row.try_get("created_at")?,
    })
}

fn decode_status(row: &sqlx::postgres::PgRow) -> PgResult<PgStatus> {
    Ok(PgStatus {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        kind: row.try_get("kind")?,
        text: row.try_get("text")?,
        media_id: row.try_get("media_id")?,
        audience: row.try_get("audience")?,
        background_media_id: row.try_get("background_media_id")?,
        version: row.try_get("version")?,
        state: row.try_get("state")?,
        created_at: row.try_get("created_at")?,
        expires_at: row.try_get("expires_at")?,
        cleared_at: row.try_get("cleared_at")?,
    })
}
