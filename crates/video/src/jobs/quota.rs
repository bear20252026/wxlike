//! 归属与配额：上传归属、个人/全站字节与作业数配额闸门。

use super::*;

impl VideoStore {
    // ---- 归属与配额（issue #7）------------------------------------------

    /// 记一条同步上传的归属（`POST /api/video` 不建作业，但同样要知道是谁传的）。
    pub fn set_owner(&self, video_id: &str, owner: &str, size: u64) -> anyhow::Result<()> {
        let db = self.db()?;
        db.c().execute(
            "INSERT INTO video_owners(video_id, owner, size, created_at) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(video_id, owner) DO NOTHING",
            params![
                video_id,
                owner,
                size as i64,
                wxlike_core::types::now_ms() as i64
            ],
        )?;
        Ok(())
    }

    /// 这个人已经上传占用的源字节总量。
    pub fn user_upload_bytes(&self, owner: &str) -> anyhow::Result<u64> {
        let db = self.db()?;
        let bytes: i64 = db.c().query_row(
            "SELECT COALESCE(SUM(size), 0) FROM video_owners WHERE owner = ?1",
            params![owner],
            |row| row.get(0),
        )?;
        Ok(bytes.max(0) as u64)
    }

    /// 同步上传的磁盘配额（`POST /api/video` 不建作业，但同样落盘）。
    pub fn check_upload_quota(&self, owner: &str, incoming: u64) -> anyhow::Result<()> {
        let policy = self.policy();
        let used = self.user_upload_bytes(owner)?;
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
    pub fn owns_video(&self, video_id: &str, owner: &str) -> anyhow::Result<bool> {
        let db = self.db()?;
        let found: Option<i64> = db
            .c()
            .query_row(
                "SELECT 1 FROM video_owners WHERE video_id = ?1 AND owner = ?2",
                params![video_id, owner],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// 作业归属：**不泄露存在性**——不存在与"是别人的"都是 `false`。
    pub fn job_owned_by(&self, job_id: &str, owner: &str) -> anyhow::Result<bool> {
        let db = self.db()?;
        let found: Option<i64> = db
            .c()
            .query_row(
                "SELECT 1 FROM video_jobs WHERE job_id = ?1 AND owner = ?2",
                params![job_id, owner],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// 这个用户当前排队/在飞的作业数与被占字节数。
    pub fn user_usage(&self, owner: &str) -> anyhow::Result<(u32, u64)> {
        let db = self.db()?;
        let (count, bytes): (i64, i64) = db.c().query_row(
            "SELECT COUNT(*), COALESCE(SUM(source_size), 0) FROM video_jobs
             WHERE owner = ?1 AND state IN ('pending', 'running')",
            params![owner],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((count.max(0) as u32, bytes.max(0) as u64))
    }

    /// 全站排队中的源字节（磁盘预算）。
    pub fn total_pending_bytes(&self) -> anyhow::Result<u64> {
        let db = self.db()?;
        let bytes: i64 = db.c().query_row(
            "SELECT COALESCE(SUM(source_size), 0) FROM video_jobs
             WHERE state IN ('pending', 'running')",
            [],
            |row| row.get(0),
        )?;
        Ok(bytes.max(0) as u64)
    }

    /// 配额闸门。超了就返回 [`Rejected`]，让 HTTP 层回 429 而不是 500。
    pub(super) fn check_quota(&self, owner: &str, incoming: u64) -> anyhow::Result<()> {
        let policy = self.policy();
        let (jobs, bytes) = self.user_usage(owner)?;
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
        let total = self.total_pending_bytes()?;
        if total.saturating_add(incoming) > policy.max_total_bytes {
            return Err(Rejected {
                kind: RejectKind::Quota,
                message: "转码队列已满，稍后再试".to_string(),
            }
            .into());
        }
        Ok(())
    }

    // ── 后端切换的 async 入口：PG 走 `PgVideo`，SQLite 逐字委托上面的同步实现 ──

    /// 记录同步上传归属（PG 后端）。
    pub async fn set_owner_async(
        &self,
        video_id: &str,
        owner: &str,
        size: u64,
    ) -> anyhow::Result<()> {
        let Some(pg) = self.pg() else {
            return self.set_owner(video_id, owner, size);
        };
        let now = wxlike_core::types::now_ms() as i64;
        pg.set_owner(video_id, owner, size, now).await
    }

    /// 个人已上传源字节总量（PG 后端）。
    pub async fn user_upload_bytes_async(&self, owner: &str) -> anyhow::Result<u64> {
        let Some(pg) = self.pg() else {
            return self.user_upload_bytes(owner);
        };
        pg.user_upload_bytes(owner).await
    }

    /// 同步上传磁盘配额（PG 后端）：只查 `video_owners` 汇总，不建作业。
    pub async fn check_upload_quota_async(&self, owner: &str, incoming: u64) -> anyhow::Result<()> {
        let Some(pg) = self.pg() else {
            return self.check_upload_quota(owner, incoming);
        };
        let policy = self.policy();
        let used = pg.user_upload_bytes(owner).await?;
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

    /// 内容归属校验（PG 后端）。
    pub async fn owns_video_async(&self, video_id: &str, owner: &str) -> anyhow::Result<bool> {
        let Some(pg) = self.pg() else {
            return self.owns_video(video_id, owner);
        };
        pg.owns_video(video_id, owner).await
    }

    /// 作业归属校验（PG 后端），不泄露存在性。
    pub async fn job_owned_by_async(&self, job_id: &str, owner: &str) -> anyhow::Result<bool> {
        let Some(pg) = self.pg() else {
            return self.job_owned_by(job_id, owner);
        };
        pg.job_owned_by(job_id, owner).await
    }

    /// 个人排队/在飞作业数与字节（PG 后端）。
    pub async fn user_usage_async(&self, owner: &str) -> anyhow::Result<(u32, u64)> {
        let Some(pg) = self.pg() else {
            return self.user_usage(owner);
        };
        pg.user_usage(owner).await
    }

    /// 全站排队源字节（PG 后端）。
    pub async fn total_pending_bytes_async(&self) -> anyhow::Result<u64> {
        let Some(pg) = self.pg() else {
            return self.total_pending_bytes();
        };
        pg.total_pending_bytes().await
    }

    /// 作业提交配额闸门（PG 后端），判定口径与 [`Self::check_quota`] 完全一致，
    /// 只是三项汇总改走 PG 仓储。
    pub(super) async fn check_quota_pg(&self, owner: &str, incoming: u64) -> anyhow::Result<()> {
        let pg = self
            .pg()
            .ok_or_else(|| anyhow::anyhow!("PG 仓储未注入，无法走 PG 配额闸门"))?;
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
