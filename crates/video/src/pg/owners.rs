//! `video_owners` 表的 async PG 仓储：同步上传归属、归属校验与个人字节配额原语。
//!
//! `video_owners` 是内容寻址去重下的多对多归属（同一 `video_id` 可被多个 owner
//! 上传），复合主键 `(video_id, owner)`；语义对齐 `crates/video/src/jobs/quota.rs`。

use super::PgVideo;

impl PgVideo {
    /// 记一条同步上传归属（`POST /api/video` 不建作业，但同样要记是谁传的）。
    ///
    /// `ON CONFLICT (video_id, owner) DO NOTHING`：同一人重复上传同一份字节不重复计数。
    pub async fn set_owner(
        &self,
        video_id: &str,
        owner: &str,
        size: u64,
        now_ms: i64,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO video_owners(video_id, owner, size, created_at) \
             VALUES($1, $2, $3, $4) \
             ON CONFLICT (video_id, owner) DO NOTHING",
        )
        .bind(video_id)
        .bind(owner)
        .bind(size as i64)
        .bind(now_ms)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 这个人已上传占用的源字节总量（`video_owners.size` 求和）。
    pub async fn user_upload_bytes(&self, owner: &str) -> anyhow::Result<u64> {
        let bytes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(size), 0)::BIGINT FROM video_owners WHERE owner = $1",
        )
        .bind(owner)
        .fetch_one(&self.pool)
        .await?;
        Ok(bytes.max(0) as u64)
    }

    /// 这条内容是不是这个人传的（含"同一份字节的另一次上传"）。
    pub async fn owns_video(&self, video_id: &str, owner: &str) -> anyhow::Result<bool> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM video_owners WHERE video_id = $1 AND owner = $2)",
        )
        .bind(video_id)
        .bind(owner)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists)
    }

    /// 作业归属：**不泄露存在性**——不存在与"是别人的"都返回 `false`。
    pub async fn job_owned_by(&self, job_id: &str, owner: &str) -> anyhow::Result<bool> {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM video_jobs WHERE job_id = $1 AND owner = $2)",
        )
        .bind(job_id)
        .bind(owner)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists)
    }
}
