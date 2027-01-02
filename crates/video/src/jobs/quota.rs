//! 归属与配额：上传归属、个人/全站字节与作业数配额闸门。
//!
//! 元数据路径只走原生 async PG 仓储 [`crate::pg::PgVideo`]；没有第二套本地 SQL
//! 后端或回退。

use super::*;

impl VideoStore {
    // ---- 归属与配额（issue #7）------------------------------------------

    /// 记一条同步上传的归属（`POST /api/video` 不建作业，但同样要知道是谁传的）。
    pub async fn set_owner(&self, video_id: &str, owner: &str, size: u64) -> anyhow::Result<()> {
        let now = wxlike_core::types::now_ms() as i64;
        self.require_pg()?
            .set_owner(video_id, owner, size, now)
            .await
    }

    /// 这个人已经上传占用的源字节总量。
    pub async fn user_upload_bytes(&self, owner: &str) -> anyhow::Result<u64> {
        self.require_pg()?.user_upload_bytes(owner).await
    }

    /// 同步上传的磁盘配额（`POST /api/video` 不建作业，但同样落盘）。
    pub async fn check_upload_quota(&self, owner: &str, incoming: u64) -> anyhow::Result<()> {
        let policy = self.policy();
        let used = self.user_upload_bytes(owner).await?;
        if used.saturating_add(incoming) > policy.max_user_bytes {
            return Err(Rejected {
                kind: RejectKind::Quota,
                message: format!(
                    "上传总量超出个人额度（{} MiB）",
                    policy.max_user_bytes / (1024 * 1024)
                ),
            }
            .into());
        }
        Ok(())
    }

    /// 这条内容是不是这个人传的（含"同一份字节的另一次上传"）。
    pub async fn owns_video(&self, video_id: &str, owner: &str) -> anyhow::Result<bool> {
        self.require_pg()?.owns_video(video_id, owner).await
    }

    /// 作业归属：**不泄露存在性**——不存在与"是别人的"都是 `false`。
    pub async fn job_owned_by(&self, job_id: &str, owner: &str) -> anyhow::Result<bool> {
        self.require_pg()?.job_owned_by(job_id, owner).await
    }

    /// 这个用户当前排队/在飞的作业数与被占字节数。
    pub async fn user_usage(&self, owner: &str) -> anyhow::Result<(u32, u64)> {
        self.require_pg()?.user_usage(owner).await
    }

    /// 全站排队中的源字节（磁盘预算）。
    pub async fn total_pending_bytes(&self) -> anyhow::Result<u64> {
        self.require_pg()?.total_pending_bytes().await
    }

    /// 作业提交配额闸门。超了就返回 [`Rejected`]，让 HTTP 层回 429 而不是 500。
    pub(super) async fn check_quota(&self, owner: &str, incoming: u64) -> anyhow::Result<()> {
        let pg = self.require_pg()?;
        let policy = self.policy();
        let (jobs, bytes) = pg.user_usage(owner).await?;
        if jobs >= policy.max_user_jobs {
            return Err(Rejected {
                kind: RejectKind::Quota,
                message: format!(
                    "排队中的转码作业过多（{jobs}/{}），等前面的转完再传",
                    policy.max_user_jobs
                ),
            }
            .into());
        }
        if bytes.saturating_add(incoming) > policy.max_user_bytes {
            return Err(Rejected {
                kind: RejectKind::Quota,
                message: format!(
                    "排队中的源文件超出个人额度（{} MiB），等前面的转完再传",
                    policy.max_user_bytes / (1024 * 1024)
                ),
            }
            .into());
        }
        let total = pg.total_pending_bytes().await?;
        if total.saturating_add(incoming) > policy.max_total_bytes {
            return Err(Rejected {
                kind: RejectKind::Quota,
                message: "转码队列已满，稍后再试".to_string(),
            }
            .into());
        }
        Ok(())
    }
}
