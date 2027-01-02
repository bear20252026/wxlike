//! 作业提交与入库：幂等提交、回调地址白名单、已可播内容补账、源文件落 pending。
//!
//! DB 写入走统一 async SQL 端口：PG 分支由 `PgVideo` 承接，SQLite 分支由
//! sqlstore 端口承接；本地文件操作（哈希/rename/落 pending）保持同步，纯 IO。

use super::*;
use wxlike_sqlstore::{params, Connection};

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

    /// 已可播的内容：补一条 succeeded 作业行，回调状态只升不降。
    async fn record_ready_job(
        &self,
        conn: &Connection,
        job_id: &str,
        owner: &str,
        size: u64,
        url: &Option<String>,
        now: i64,
    ) -> anyhow::Result<()> {
        let result = self.ingested_from_meta(job_id)?;
        conn.execute(
            "INSERT INTO video_jobs(job_id, owner, state, attempts, next_retry_at, created_at,
                                    updated_at, source_size, result, callback_state,
                                    callback_url, callback_next_retry_at)
             VALUES(?1, ?7, 'succeeded', 0, ?2, ?2, ?2, ?3, ?4, ?5, ?6, ?2)
             ON CONFLICT(job_id) DO UPDATE SET
                state = 'succeeded',
                result = excluded.result,
                updated_at = excluded.updated_at,
                -- 已有行的 owner/callback_url 不能被后来者改写；回调状态只升不降，
                -- 否则 B 重提同一份内容会把 A 还没发的 terminal callback 压掉。
                callback_state = CASE WHEN video_jobs.callback_state = 'delivered'
                                      THEN 'delivered' ELSE video_jobs.callback_state END,
                callback_next_retry_at = CASE WHEN video_jobs.callback_state = 'pending'
                                              THEN video_jobs.callback_next_retry_at
                                              ELSE excluded.callback_next_retry_at END",
            params![
                job_id,
                now,
                size as i64,
                serde_json::to_string(&result)?,
                CallbackState::for_url(url).as_str(),
                url,
                owner
            ],
        )
        .await?;
        Ok(())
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
        if let Some(pg) = self.pg() {
            self.submit_job_file_pg(pg, source, &job_id, owner, size, &url)
                .await
        } else {
            self.submit_job_file_sqlite(source, &job_id, owner, size, &url)
                .await
        }
    }

    /// SQLite 分支：配额闸门与 `video_jobs` 写入走本地 sqlstore 端口。
    async fn submit_job_file_sqlite(
        &self,
        source: &Path,
        job_id: &str,
        owner: &str,
        size: u64,
        url: &Option<String>,
    ) -> anyhow::Result<JobSubmit> {
        self.check_quota(owner, size).await?;
        let now = wxlike_core::types::now_ms() as i64;
        let db = self.db().await?;

        if self.contains(job_id) {
            self.record_ready_job(&db.conn(), job_id, owner, size, url, now)
                .await?;
            return self.submit_reply(job_id, owner, false).await;
        }

        self.write_pending_source_from_file(job_id, source)?;
        let inserted = db
            .conn()
            .execute(
                "INSERT INTO video_jobs(job_id, owner, state, attempts, next_retry_at, created_at,
                                        updated_at, source_size, callback_state, callback_url)
                 VALUES(?1, ?6, 'pending', 0, ?2, ?2, ?2, ?3, ?4, ?5)
                 ON CONFLICT(job_id) DO NOTHING",
                params![
                    job_id,
                    now,
                    size as i64,
                    CallbackState::for_url(url).as_str(),
                    url,
                    owner
                ],
            )
            .await?;
        self.submit_reply(job_id, owner, inserted == 1).await
    }

    /// PG 分支：哈希/rename 等本地文件操作与 SQLite 路径一致，
    /// 只有配额闸门与 `video_jobs` 写入走 `PgVideo`。源字节仍落本地 pending 目录，
    /// 转码产物也仍在本地对象目录——本切片只迁三表元数据，不迁二进制对象。
    async fn submit_job_file_pg(
        &self,
        pg: &crate::PgVideo,
        source: &Path,
        job_id: &str,
        owner: &str,
        size: u64,
        url: &Option<String>,
    ) -> anyhow::Result<JobSubmit> {
        self.check_quota_pg(owner, size).await?;
        let now = wxlike_core::types::now_ms() as i64;

        if self.contains(job_id) {
            let result = self.ingested_from_meta(job_id)?;
            let result_json = serde_json::to_string(&result)?;
            pg.record_ready_job(
                job_id,
                owner,
                size,
                &result_json,
                CallbackState::for_url(url).as_str(),
                url.as_deref(),
                now,
            )
            .await?;
            return self.submit_reply(job_id, owner, false).await;
        }

        self.write_pending_source_from_file(job_id, source)?;
        let inserted = pg
            .enqueue_job(
                job_id,
                owner,
                size,
                CallbackState::for_url(url).as_str(),
                url.as_deref(),
                now,
            )
            .await?;
        self.submit_reply(job_id, owner, inserted).await
    }
}
