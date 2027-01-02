//! 作业提交与入库：幂等提交、回调地址白名单、已可播内容补账、源文件落 pending。
//!
//! 元数据写入只走原生 async PG 仓储 [`crate::pg::PgVideo`]；本地文件操作
//! （哈希/rename/落 pending）保持同步，纯 IO。

use super::*;

impl VideoStore {
    /// 回调地址：客户端给的过白名单，服务端默认地址只做 trim。
    fn resolve_callback(&self, callback_url: Option<&str>) -> anyhow::Result<Option<String>> {
        let explicit = callback_url.is_some();
        let url = match callback_url
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var("WXLIKE_VIDEO_CALLBACK_URL")
                    .ok()
                    .map(|u| u.trim().to_string())
                    .filter(|u| !u.is_empty())
            }) {
            // 客户端给的地址要过白名单（issue #8）；服务端默认地址是运维自己
            // 配的，不再套一遍白名单，否则环境变量与 allowlist 要写两遍。
            Some(url) if explicit => {
                let checked = self
                    .policy()
                    .callbacks
                    .check(&url)
                    .map_err(|message| Rejected {
                        kind: RejectKind::BadCallback,
                        message,
                    })?;
                Some(checked)
            }
            other => other,
        };
        Ok(url)
    }

    /// 源文件直接移动到 pending 目录：同一视频根目录内 rename，不复制。
    fn write_pending_source_from_file(&self, job_id: &str, source: &Path) -> anyhow::Result<()> {
        let pending = self.pending_dir(job_id);
        std::fs::create_dir_all(&pending)?;
        let target = pending.join("source");
        std::fs::rename(source, &target).with_context(|| {
            format!(
                "move staged upload {} to {}",
                source.display(),
                target.display()
            )
        })?;
        Ok(())
    }

    async fn submit_reply(
        &self,
        job_id: &str,
        caller: &str,
        newly_queued: bool,
    ) -> anyhow::Result<JobSubmit> {
        let job = self.job(job_id).await?.context("job row vanished")?;
        // 同一份内容可能先被别人提交；作业行只有一个。对非 owner 只回公共
        // 字段，不把对方的 callback/错误/owner 随 submit 响应带出去。
        let job = if job.owner == caller {
            job
        } else {
            job.public_view_for(caller)
        };
        Ok(JobSubmit { job, newly_queued })
    }

    /// 提交一个转码作业：入库 + 落盘源字节就返回，转码在后台。
    ///
    /// 已经可播的内容直接回现成结果（`newly_queued = false`），同时保证作业行
    /// 存在——否则"提交返回 200 但查作业 404"这种不一致会让客户端没法轮询。
    ///
    /// `owner` 是提交者（issue #7）：作业归属于他，别人查不到也重试不了。
    /// 配额与回调地址在**这里**就判掉，别等 worker 转完才发现不该收。
    pub async fn submit_job(
        &self,
        bytes: &[u8],
        owner: &str,
        callback_url: Option<&str>,
    ) -> anyhow::Result<JobSubmit> {
        anyhow::ensure!(!bytes.is_empty(), "empty upload");
        // 兼容字节调用方：先落临时文件再走文件版；HTTP 面已直接流式落盘，
        // 不会经过这次写。这里没有 `to_vec`，也不在内存里复制源字节。
        let source = UploadTemp::new(self.root(), "job")?;
        source.write_bytes(bytes)?;
        self.submit_job_file(source.path(), owner, callback_url)
            .await
    }

    /// 文件版提交：哈希流式读文件，源文件直接 rename 到 pending，不读成 Vec。
    /// `source` 的生命周期由调用方持有；提交成功后这里只做移动。
    pub async fn submit_job_file(
        &self,
        source: &Path,
        owner: &str,
        callback_url: Option<&str>,
    ) -> anyhow::Result<JobSubmit> {
        anyhow::ensure!(source.is_file(), "staged upload is missing");
        let (job_id, size) = self.hash_file(source)?;
        anyhow::ensure!(size > 0, "empty upload");
        let url = self.resolve_callback(callback_url)?;
        let pg = self.require_pg()?;
        self.check_quota(owner, size).await?;
        let now = wxlike_core::types::now_ms() as i64;

        if self.contains(&job_id) {
            let result = self.ingested_from_meta(&job_id)?;
            let result_json = serde_json::to_string(&result)?;
            pg.record_ready_job(
                &job_id,
                owner,
                size,
                &result_json,
                CallbackState::for_url(&url).as_str(),
                url.as_deref(),
                now,
            )
            .await?;
            return self.submit_reply(&job_id, owner, false).await;
        }

        self.write_pending_source_from_file(&job_id, source)?;
        let inserted = pg
            .enqueue_job(
                &job_id,
                owner,
                size,
                CallbackState::for_url(&url).as_str(),
                url.as_deref(),
                now,
            )
            .await?;
        self.submit_reply(&job_id, owner, inserted).await
    }
}
