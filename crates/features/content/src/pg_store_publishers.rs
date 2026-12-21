//! PG 内容仓储补充原语（#682 PR2.5 切片 D）：公众号主体/关注/未读 + 文章更新/已读/反应。
//!
//! 全部落在既有 `content.publishers` / `content.publisher_follows` /
//! `content.article_reads` / `content.article_reactions` / `content.publisher_read_cursors`
//! / `content.articles` / `content.article_versions` 表，不新增迁移。

use sqlx::Row;

use crate::pg_store::{decode_article, PgArticle, PgContentError, PgContentStore, PgResult};

/// 公众号主体行。
#[derive(Clone, Debug)]
pub struct PgPublisher {
    pub id: String,
    pub owner_id: String,
    pub name: String,
    pub bio: String,
    pub created_at: i64,
}

impl PgContentStore {
    /// 创建公众号（同一 owner 唯一；重复创建幂等返回既有主体）。
    pub async fn create_publisher(
        &self,
        owner_id: &str,
        name: &str,
        bio: &str,
    ) -> PgResult<PgPublisher> {
        let now = crate::now_ms_global();
        let id = crate::new_id("pub");
        sqlx::query(
            "INSERT INTO content.publishers (id, owner_id, name, bio, created_at) \
             VALUES ($1,$2,$3,$4,$5) ON CONFLICT (owner_id) DO NOTHING",
        )
        .bind(&id)
        .bind(owner_id)
        .bind(name)
        .bind(bio)
        .bind(now)
        .execute(&self.pool)
        .await?;
        let row = sqlx::query("SELECT * FROM content.publishers WHERE owner_id=$1")
            .bind(owner_id)
            .fetch_one(&self.pool)
            .await?;
        decode_publisher(&row)
    }

    /// 创建文章（`publish=true` 直接 published，否则 draft）；seq 取该公众号当前最大值 +1。
    pub async fn create_article(
        &self,
        publisher_id: &str,
        author_id: &str,
        title: &str,
        doc_json: &str,
        body_html: &str,
        publish: bool,
    ) -> PgResult<PgArticle> {
        let now = crate::now_ms_global();
        let id = crate::new_id("art");
        let state = if publish { "published" } else { "draft" };
        sqlx::query(
            "INSERT INTO content.articles \
             (id, publisher_id, author_id, title, doc_json, body_html, state, version, seq, \
              like_count, read_count, created_at, updated_at, published_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,1, \
                     (SELECT COALESCE(MAX(seq),0)+1 FROM content.articles WHERE publisher_id=$2), \
                     0,0,$8,$8,CASE WHEN $7='published' THEN $8 ELSE NULL END)",
        )
        .bind(&id)
        .bind(publisher_id)
        .bind(author_id)
        .bind(title)
        .bind(doc_json)
        .bind(body_html)
        .bind(state)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_article(&id)
            .await?
            .ok_or_else(|| PgContentError::NotFound("inserted article missing".into()))
    }

    /// 列出公众号（名称 ILIKE 可选过滤，创建时间倒序）。
    pub async fn list_publishers(&self, q: &str, limit: i64) -> PgResult<Vec<PgPublisher>> {
        let limit = limit.clamp(1, 200);
        let rows = if q.trim().is_empty() {
            sqlx::query("SELECT * FROM content.publishers ORDER BY created_at DESC LIMIT $1")
                .bind(limit)
                .fetch_all(&self.pool)
                .await?
        } else {
            let escaped = q
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let like = format!("%{escaped}%");
            sqlx::query(
                "SELECT * FROM content.publishers WHERE name ILIKE $1 ESCAPE '\\' \
                 ORDER BY created_at DESC LIMIT $2",
            )
            .bind(like)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?
        };
        rows.iter().map(decode_publisher).collect()
    }

    /// 取公众号。
    pub async fn get_publisher(&self, publisher_id: &str) -> PgResult<Option<PgPublisher>> {
        let row = sqlx::query("SELECT * FROM content.publishers WHERE id=$1")
            .bind(publisher_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| decode_publisher(&r)).transpose()
    }

    /// 关注公众号（幂等；公众号不存在 → NotFound）。
    pub async fn follow_publisher(&self, user_id: &str, publisher_id: &str) -> PgResult<()> {
        if self.get_publisher(publisher_id).await?.is_none() {
            return Err(PgContentError::NotFound(format!(
                "publisher {publisher_id}"
            )));
        }
        let now = crate::now_ms_global();
        sqlx::query(
            "INSERT INTO content.publisher_follows (publisher_id, user_id, created_at) \
             VALUES ($1,$2,$3) ON CONFLICT DO NOTHING",
        )
        .bind(publisher_id)
        .bind(user_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 取关公众号；返回是否实际取消。
    pub async fn unfollow_publisher(&self, user_id: &str, publisher_id: &str) -> PgResult<bool> {
        let affected = sqlx::query(
            "DELETE FROM content.publisher_follows WHERE publisher_id=$1 AND user_id=$2",
        )
        .bind(publisher_id)
        .bind(user_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected > 0)
    }

    /// 公众号未读文章数（已发布且当前用户无阅读记录）。
    pub async fn publisher_unread_count(&self, user_id: &str, publisher_id: &str) -> PgResult<i64> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM content.articles a \
             WHERE a.publisher_id=$1 AND a.state='published' \
             AND NOT EXISTS (SELECT 1 FROM content.article_reads r \
                              WHERE r.article_id=a.id AND r.user_id=$2)",
        )
        .bind(publisher_id)
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(n)
    }

    /// 标记文章已读（upsert 阅读记录 + 推进公众号读游标到文章 seq）。
    pub async fn mark_article_read(&self, user_id: &str, article_id: &str) -> PgResult<()> {
        let now = crate::now_ms_global();
        let article = self
            .get_article(article_id)
            .await?
            .ok_or_else(|| PgContentError::NotFound(format!("article {article_id}")))?;
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO content.article_reads (article_id, user_id, read_at) \
             VALUES ($1,$2,$3) ON CONFLICT (article_id, user_id) DO UPDATE SET read_at=EXCLUDED.read_at",
        )
        .bind(article_id)
        .bind(user_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO content.publisher_read_cursors (publisher_id, user_id, last_seq, updated_at) \
             VALUES ($1,$2,$3,$4) ON CONFLICT (publisher_id, user_id) \
             DO UPDATE SET last_seq=GREATEST(content.publisher_read_cursors.last_seq, EXCLUDED.last_seq), \
                           updated_at=EXCLUDED.updated_at",
        )
        .bind(&article.publisher_id)
        .bind(user_id)
        .bind(article.seq)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// 文章反应（幂等，主键 (article_id,user_id,kind)）。
    pub async fn react_article(&self, user_id: &str, article_id: &str, kind: &str) -> PgResult<()> {
        let now = crate::now_ms_global();
        sqlx::query(
            "INSERT INTO content.article_reactions (article_id, user_id, kind, created_at) \
             VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
        )
        .bind(article_id)
        .bind(user_id)
        .bind(kind)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 更新文章（乐观锁 `expected_version`）；`publish=true` 时 draft→published。
    /// 版本不匹配返回 `Conflict`；不存在/越权返回 `NotFound`。成功后写一条历史版本。
    pub async fn update_article(
        &self,
        article_id: &str,
        author_id: &str,
        title: &str,
        doc_json: &str,
        expected_version: i64,
        publish: bool,
    ) -> PgResult<PgArticle> {
        let now = crate::now_ms_global();
        let updated = sqlx::query(
            "UPDATE content.articles SET title=$1, doc_json=$2, version=version+1, updated_at=$3, \
             state=CASE WHEN $4 THEN 'published' ELSE state END, \
             published_at=CASE WHEN $4 AND published_at IS NULL THEN $3 ELSE published_at END \
             WHERE id=$5 AND author_id=$6 AND version=$7 RETURNING *",
        )
        .bind(title)
        .bind(doc_json)
        .bind(now)
        .bind(publish)
        .bind(article_id)
        .bind(author_id)
        .bind(expected_version)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = updated else {
            let existing = self.get_article(article_id).await?;
            return match existing {
                Some(a) if a.author_id == author_id => Err(PgContentError::Conflict(format!(
                    "article {article_id} version conflict: expected {expected_version}, current {}",
                    a.version
                ))),
                _ => Err(PgContentError::NotFound(format!(
                    "article {article_id} for author {author_id}"
                ))),
            };
        };
        let article = decode_article(&row)?;
        sqlx::query(
            "INSERT INTO content.article_versions (article_id, version, title, doc_json, body_html, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (article_id, version) DO NOTHING",
        )
        .bind(article_id)
        .bind(article.version)
        .bind(title)
        .bind(doc_json)
        .bind(&article.body_html)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(article)
    }
}

fn decode_publisher(row: &sqlx::postgres::PgRow) -> PgResult<PgPublisher> {
    Ok(PgPublisher {
        id: row.try_get("id")?,
        owner_id: row.try_get("owner_id")?,
        name: row.try_get("name")?,
        bio: row.try_get("bio")?,
        created_at: row.try_get("created_at")?,
    })
}
