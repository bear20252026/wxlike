//! PG 视频评论仓储方法（#682 PR2.5 §9.3⑤）：复合 keyset 列表 + 软删。
//!
//! 从 `pg_store.rs` 拆出以满足单文件 ≤1200 行硬巨石红线；本文件以跨模块
//! `impl PgContentStore` 扩展，经 [`PgContentStore::pool`] 访问连接池，不访问私有字段。

use sqlx::Row;

use crate::pg_store::{PgContentError, PgContentStore, PgResult};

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

impl PgContentStore {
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
        .fetch_all(self.pool())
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
        let mut tx = self.pool().begin().await?;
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
}

pub(crate) fn decode_video_comment(row: &sqlx::postgres::PgRow) -> PgResult<PgVideoComment> {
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
