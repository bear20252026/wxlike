//! PG 内容仓储补充原语（#682 PR2.5 切片 D）：朋友圈草稿 + 朋友圈评论软删。
//!
//! 仅做数据访问；可见性/权限/JSON 形状由 `crate::pg_dispatch` 编排层负责。
//! 所有 SQL 落在既有 `content.moment_drafts` / `content.moment_comments` 表，
//! 不新增迁移、不新增 `pg_sql`/`pg_upsert` 调用点。

use sqlx::Row;

use crate::pg_store::{PgContentError, PgContentStore, PgResult};

/// 朋友圈草稿行（`media_ids` 为 JSON 数组字符串）。
#[derive(Clone, Debug)]
pub struct PgMomentDraft {
    pub id: String,
    pub author_id: String,
    pub text: String,
    pub visibility: String,
    pub audience_group: String,
    pub media_ids_json: String,
    pub created_at: i64,
    pub updated_at: i64,
}

impl PgContentStore {
    /// 保存草稿：`draft_id` 非空且属于本人则更新，否则新建（客户端幂等 id 也可传入）。
    pub async fn save_moment_draft(
        &self,
        author_id: &str,
        draft_id: Option<&str>,
        text: &str,
        visibility: &str,
        audience_group: &str,
        media_ids: &[String],
    ) -> PgResult<PgMomentDraft> {
        let now = crate::now_ms_global();
        let media_json = serde_json::to_string(media_ids).unwrap_or_else(|_| "[]".to_string());
        if let Some(id) = draft_id.filter(|s| !s.trim().is_empty()) {
            let updated = sqlx::query(
                "UPDATE content.moment_drafts SET text=$1, visibility=$2, audience_group=$3, \
                 media_ids=$4, updated_at=$5 WHERE id=$6 AND author_id=$7 RETURNING *",
            )
            .bind(text)
            .bind(visibility)
            .bind(audience_group)
            .bind(&media_json)
            .bind(now)
            .bind(id)
            .bind(author_id)
            .fetch_optional(&self.pool)
            .await?;
            if let Some(row) = updated {
                return decode_draft(&row);
            }
            // id 已存在但不属于本人：越权，明确 Forbidden（不做 TOCTOU 先查后写之外的静默覆盖）。
            let owner: Option<String> =
                sqlx::query_scalar("SELECT author_id FROM content.moment_drafts WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await?;
            if owner.is_some() {
                return Err(PgContentError::Forbidden(format!(
                    "draft {id} 不属于当前用户"
                )));
            }
            sqlx::query(
                "INSERT INTO content.moment_drafts \
                 (id, author_id, text, visibility, audience_group, media_ids, created_at, updated_at) \
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$7)",
            )
            .bind(id)
            .bind(author_id)
            .bind(text)
            .bind(visibility)
            .bind(audience_group)
            .bind(&media_json)
            .bind(now)
            .execute(&self.pool)
            .await?;
            return self
                .get_moment_draft(id)
                .await?
                .ok_or_else(|| PgContentError::NotFound("inserted draft missing".into()));
        }

        let id = crate::new_id("drf");
        sqlx::query(
            "INSERT INTO content.moment_drafts \
             (id, author_id, text, visibility, audience_group, media_ids, created_at, updated_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$7)",
        )
        .bind(&id)
        .bind(author_id)
        .bind(text)
        .bind(visibility)
        .bind(audience_group)
        .bind(&media_json)
        .bind(now)
        .execute(&self.pool)
        .await?;
        self.get_moment_draft(&id)
            .await?
            .ok_or_else(|| PgContentError::NotFound("inserted draft missing".into()))
    }

    /// 取单条草稿（不做归属判定；编排层按 viewer 校验）。
    pub async fn get_moment_draft(&self, draft_id: &str) -> PgResult<Option<PgMomentDraft>> {
        let row = sqlx::query("SELECT * FROM content.moment_drafts WHERE id=$1")
            .bind(draft_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| decode_draft(&r)).transpose()
    }

    /// 列出本人草稿（更新时间倒序）。
    pub async fn list_moment_drafts(
        &self,
        author_id: &str,
        limit: i64,
    ) -> PgResult<Vec<PgMomentDraft>> {
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT * FROM content.moment_drafts WHERE author_id=$1 ORDER BY updated_at DESC LIMIT $2",
        )
        .bind(author_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_draft).collect()
    }

    /// 删除本人草稿；返回是否实际删除（跨用户/不存在均 false）。
    pub async fn delete_moment_draft(&self, author_id: &str, draft_id: &str) -> PgResult<bool> {
        let affected =
            sqlx::query("DELETE FROM content.moment_drafts WHERE id=$1 AND author_id=$2")
                .bind(draft_id)
                .bind(author_id)
                .execute(&self.pool)
                .await?
                .rows_affected();
        Ok(affected > 0)
    }

    /// 软删朋友圈评论（仅作者）：`state='deleted'` + 同事务评论计数饱和 -1。
    /// 不存在/越权返回 `NotFound`（fail-closed，不确认存在性）。
    pub async fn delete_moment_comment(
        &self,
        author_id: &str,
        moment_id: &str,
        comment_id: &str,
    ) -> PgResult<bool> {
        let mut tx = self.pool.begin().await?;
        // 对齐 SQLite moment_comment_delete：评论作者本人 **或** 朋友圈作者均可删除。
        let locked = sqlx::query(
            "SELECT c.id FROM content.moment_comments c \
             JOIN content.moments m ON m.id = c.moment_id \
             WHERE c.id=$1 AND c.moment_id=$2 AND c.state='active' \
               AND (c.author_id=$3 OR m.author_id=$3) FOR UPDATE",
        )
        .bind(comment_id)
        .bind(moment_id)
        .bind(author_id)
        .fetch_optional(&mut *tx)
        .await?;
        if locked.is_none() {
            return Err(PgContentError::NotFound(format!(
                "active comment {comment_id} for moment {moment_id} by user {author_id}"
            )));
        }
        let now = crate::now_ms_global();
        sqlx::query(
            "UPDATE content.moment_comments SET state='deleted' WHERE id=$1 AND moment_id=$2",
        )
        .bind(comment_id)
        .bind(moment_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE content.moments SET comment_count=GREATEST(comment_count-1,0), updated_at=$1 \
             WHERE id=$2",
        )
        .bind(now)
        .bind(moment_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }
}

fn decode_draft(row: &sqlx::postgres::PgRow) -> PgResult<PgMomentDraft> {
    Ok(PgMomentDraft {
        id: row.try_get("id")?,
        author_id: row.try_get("author_id")?,
        text: row.try_get("text")?,
        visibility: row.try_get("visibility")?,
        audience_group: row.try_get("audience_group")?,
        media_ids_json: row.try_get("media_ids")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}
