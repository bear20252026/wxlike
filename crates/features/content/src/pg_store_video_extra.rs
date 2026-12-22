//! PG 内容仓储补充原语（#682 PR2.5 切片 D）：视频详情/播放、视频评论创建、
//! 关注创作者集合、管理员审核状态机。
//!
//! 落在既有 `content.video_posts` / `content.video_comments` / `content.video_follows`
//! 表；`video_posts.state` 为无 CHECK 的 TEXT，审核可写 `published`/`rejected`。

use sqlx::Row;

use crate::pg_store::{decode_video, PgContentError, PgContentStore, PgResult, PgVideoPost};
use crate::pg_store_comments::{decode_video_comment, PgVideoComment};

impl PgContentStore {
    /// 取单个视频（任意状态；编排层按可见性/审核态裁决）。
    pub async fn get_video(&self, video_id: &str) -> PgResult<Option<PgVideoPost>> {
        let row = sqlx::query("SELECT * FROM content.video_posts WHERE id=$1")
            .bind(video_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| decode_video(&r)).transpose()
    }

    /// 播放：PG 表无独立 play_count 列，这里做一次真实读并返回视频（不伪造计数）。
    pub async fn play_video(&self, video_id: &str) -> PgResult<PgVideoPost> {
        self.get_video(video_id)
            .await?
            .ok_or_else(|| PgContentError::NotFound(format!("video {video_id}")))
    }

    /// 视频评论创建（同事务插入 + 评论计数 +1）；视频不存在/非 published → NotFound。
    pub async fn create_video_comment(
        &self,
        video_id: &str,
        author_id: &str,
        parent_id: Option<&str>,
        depth: i64,
        text: &str,
    ) -> PgResult<PgVideoComment> {
        let video = self
            .get_video(video_id)
            .await?
            .ok_or_else(|| PgContentError::NotFound(format!("video {video_id}")))?;
        if video.state != "published" {
            return Err(PgContentError::NotFound(format!(
                "video {video_id} not published"
            )));
        }
        let now = crate::now_ms_global();
        let id = crate::new_id("vc");
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO content.video_comments \
             (id, video_id, author_id, parent_id, depth, text, state, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6,'active',$7)",
        )
        .bind(&id)
        .bind(video_id)
        .bind(author_id)
        .bind(parent_id)
        .bind(depth)
        .bind(text)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE content.video_posts SET comment_count=comment_count+1, updated_at=$1 WHERE id=$2",
        )
        .bind(now)
        .bind(video_id)
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query("SELECT * FROM content.video_comments WHERE id=$1")
            .bind(&id)
            .fetch_one(&mut *tx)
            .await?;
        let comment = decode_video_comment(&row)?;
        tx.commit().await?;
        Ok(comment)
    }

    /// 创作者是否存在（`video_posts.author_id` 维度；对齐 SQLite video_follow 的存在性校验）。
    pub async fn video_creator_exists(&self, creator_id: &str) -> PgResult<bool> {
        let row = sqlx::query("SELECT 1 FROM content.video_posts WHERE author_id=$1 LIMIT 1")
            .bind(creator_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some())
    }

    /// detail  viewer 标记：是否已赞该视频、是否已关注其创作者（对齐 SQLite video_detail）。
    pub async fn video_viewer_flags(
        &self,
        viewer: &str,
        video_id: &str,
        creator_id: &str,
    ) -> PgResult<(bool, bool)> {
        let liked = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM content.video_likes WHERE video_id=$1 AND user_id=$2)",
        )
        .bind(video_id)
        .bind(viewer)
        .fetch_one(&self.pool)
        .await?;
        let following = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM content.video_follows WHERE creator_id=$1 AND user_id=$2)",
        )
        .bind(creator_id)
        .bind(viewer)
        .fetch_one(&self.pool)
        .await?;
        Ok((liked, following))
    }

    /// 当前用户关注的视频创作者 id 集合（follow 信息流过滤用）。
    pub async fn list_followed_video_creators(&self, user_id: &str) -> PgResult<Vec<String>> {
        let rows = sqlx::query(
            "SELECT creator_id FROM content.video_follows WHERE user_id=$1 ORDER BY created_at DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| r.try_get::<String, _>("creator_id"))
            .collect::<Result<_, _>>()?)
    }

    /// 管理员审核：`decision` 仅接受 `published`/`rejected`；返回更新后的视频。
    pub async fn review_video(
        &self,
        video_id: &str,
        decision: &str,
        _reviewer: &str,
    ) -> PgResult<PgVideoPost> {
        if !matches!(decision, "published" | "rejected") {
            return Err(PgContentError::BadInput(format!(
                "invalid review decision {decision:?}"
            )));
        }
        let now = crate::now_ms_global();
        let row = sqlx::query(
            "UPDATE content.video_posts SET state=$1, updated_at=$2 WHERE id=$3 RETURNING *",
        )
        .bind(decision)
        .bind(now)
        .bind(video_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Err(PgContentError::NotFound(format!("video {video_id}")));
        };
        decode_video(&row)
    }
}
