//! 作业状态机：领取 CAS、成功/失败/重试、转码执行、worker 轮次与回调记账。

use super::*;

impl VideoStore {
    /// 查作业。`None` = 没提交过。
    pub fn job(&self, job_id: &str) -> anyhow::Result<Option<Job>> {
        let db = self.db()?;
        let sql = format!("SELECT {JOB_SELECT_COLUMNS} FROM video_jobs WHERE job_id = ?1");
        let c = db.c();
        let mut stmt = c.prepare(&sql)?;
        let mut rows = stmt.query_map(params![job_id], row_to_job)?;
        match rows.next() {
            Some(row) => Ok(Some(row?)),
            None => Ok(None),
        }
    }

    /// 到点该转的作业。
    pub fn due_jobs(&self, now_ms: i64, limit: u32) -> anyhow::Result<Vec<Job>> {
        let db = self.db()?;
        let c = db.c();
        let mut stmt = c.prepare(DUE_JOBS_SQL.as_str())?;
        let rows = stmt.query_map(params![now_ms, limit as i64], row_to_job)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 领取作业（CAS：只有还是 `pending`，或 `running` 已卡过
    /// [`STALE_RUNNING_MS`] 才领得到；两个 worker 不会转同一份）。
    pub fn claim_job(&self, job_id: &str) -> anyhow::Result<bool> {
        self.claim_job_at(job_id, wxlike_core::types::now_ms() as i64)
    }

    /// 带时钟的领取，测试用。`stale_before = now - STALE_RUNNING_MS`。
    pub fn claim_job_at(&self, job_id: &str, now_ms: i64) -> anyhow::Result<bool> {
        let stale_before = now_ms - STALE_RUNNING_MS;
        let db = self.db()?;
        let changed = db.c().execute(
            "UPDATE video_jobs SET state = 'running', updated_at = ?2
             WHERE job_id = ?1
               AND (state = 'pending'
                    OR (state = 'running' AND updated_at <= ?3))",
            params![job_id, now_ms, stale_before],
        )?;
        Ok(changed == 1)
    }

    /// 转码成功：写结果、按需武装回调、删掉暂存源字节。
    pub fn succeed_job(&self, job_id: &str, result: &Ingested) -> anyhow::Result<Job> {
        let now = wxlike_core::types::now_ms() as i64;
        let db = self.db()?;
        let job = self.job(job_id)?.context("no such job")?;
        let callback_state = match job.callback_state {
            CallbackState::Delivered => CallbackState::Delivered,
            _ if job.callback_url.is_some() => CallbackState::Pending,
            _ => CallbackState::NotConfigured,
        };
        db.c().execute(
            "UPDATE video_jobs SET state = 'succeeded', result = ?2, last_error = NULL,
                    updated_at = ?3, callback_state = ?4, callback_next_retry_at = ?3
             WHERE job_id = ?1",
            params![
                job_id,
                serde_json::to_string(result)?,
                now,
                callback_state.as_str()
            ],
        )?;
        // 源字节只在"还要重试"时才需要留
        std::fs::remove_dir_all(self.pending_dir(job_id)).ok();
        self.job(job_id)?.context("job vanished after success")
    }

    /// 转码失败：按 [`JobFailure`] 决定退避重试还是落终态。
    pub fn fail_job(&self, job_id: &str, failure: &JobFailure) -> anyhow::Result<Job> {
        let now = wxlike_core::types::now_ms() as i64;
        let job = self.job(job_id)?.context("no such job")?;
        let attempts = if failure.throttled {
            job.attempts
        } else {
            job.attempts.saturating_add(1)
        };
        let terminal = !failure.retryable || attempts >= MAX_JOB_ATTEMPTS;
        let delay = if terminal {
            0
        } else {
            backoff_ms(attempts.max(1))
        };
        let db = self.db()?;
        db.c().execute(
            "UPDATE video_jobs SET state = ?2, attempts = ?3, next_retry_at = ?4,
                    last_error = ?5, updated_at = ?4
             WHERE job_id = ?1",
            params![
                job_id,
                if terminal { "failed" } else { "pending" },
                attempts,
                now + delay as i64,
                truncate_err(&failure.message)
            ],
        )?;
        if terminal {
            // 终态保留源字节：运营点"重试"时不该要求客户端重新上传一遍
            tracing::warn!(job_id, error = %failure.message, "转码作业彻底失败");
        }
        self.job(job_id)?.context("job vanished after failure")
    }

    /// 人工重试：只有终态作业能重置，清零尝试次数并退回 `pending`。
    pub fn requeue_job(&self, job_id: &str) -> anyhow::Result<Option<Job>> {
        let now = wxlike_core::types::now_ms() as i64;
        let db = self.db()?;
        let changed = db.c().execute(
            "UPDATE video_jobs SET state = 'pending', attempts = 0, next_retry_at = ?2,
                    last_error = NULL, updated_at = ?2,
                    callback_state = CASE WHEN callback_url IS NOT NULL THEN 'pending'
                                          ELSE callback_state END,
                    callback_attempts = 0, callback_error = NULL,
                    callback_next_retry_at = ?2
             WHERE job_id = ?1 AND state = 'failed'",
            params![job_id, now],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        self.job(job_id)
    }

    /// 跑一个作业：读暂存字节 → 走现有阶梯流水线 → 写回结果。
    ///
    /// 复用 [`VideoStore::ingest`]，所以"同步上传"和"作业"是同一条转码路径，
    /// 不存在两套画质。返回的 `Err` 只可能是记账失败（库坏了），业务失败都在
    /// 作业行里。
    pub async fn run_job(&self, job_id: &str) -> anyhow::Result<Job> {
        if !self.claim_job_async(job_id).await? {
            anyhow::bail!("job {job_id} is not claimable (not pending or not stale)");
        }
        self.run_claimed_job(job_id).await
    }

    /// 已经由调用方 CAS 领到的作业：源文件已落盘，直接按路径转码，不再把
    /// 500 MiB 源读成 Vec。源文件保留到 `succeed_job`/失败重试，重试可复用。
    async fn run_claimed_job(&self, job_id: &str) -> anyhow::Result<Job> {
        let job = self.job_async(job_id).await?.context("no such job")?;
        let staged = self.pending_dir(job_id).join("source");
        let size = match std::fs::metadata(&staged) {
            Ok(meta) => meta.len(),
            Err(err) => {
                return self
                    .fail_job_async(
                        job_id,
                        &JobFailure::retryable(format!("stat staged source: {err}")),
                    )
                    .await;
            }
        };
        if size != job.source_size {
            return self
                .fail_job_async(
                    job_id,
                    &JobFailure::permanent(format!(
                        "staged source is {size} bytes, job recorded {}",
                        job.source_size
                    )),
                )
                .await;
        }
        match self.ingest_file(&staged).await {
            Ok(ingested) if ingested.video_id == job_id => {
                self.succeed_job_async(job_id, &ingested).await
            }
            Ok(ingested) => {
                self.fail_job_async(
                    job_id,
                    &JobFailure::permanent(format!(
                        "staged source hashed to {}, expected {job_id}",
                        ingested.video_id
                    )),
                )
                .await
            }
            Err(err) => {
                self.fail_job_async(job_id, &JobFailure::from_err(&err))
                    .await
            }
        }
    }

    /// 作业源字节的暂存目录。
    pub fn pending_dir(&self, job_id: &str) -> std::path::PathBuf {
        self.root().join(PENDING_DIR).join(job_id)
    }

    /// 一轮：领作业转码，再把到点的回调发一遍。
    ///
    /// 顺序是有意的——先转码后回调，回调是调用方等的那个通知。
    pub async fn run_worker_round(&self) -> anyhow::Result<WorkerReport> {
        let mut report = WorkerReport::default();
        let now = wxlike_core::types::now_ms() as i64;
        for job in self.due_jobs_async(now, JOBS_PER_ROUND).await? {
            // due_jobs 里可能是一条 stale running；另一个 worker 刚好先抢到，
            // 这里 CAS 失败就跳过，不能因为一条被别人领走的作业中止整轮。
            if !self.claim_job_async(&job.job_id).await? {
                continue;
            }
            let updated = self.run_claimed_job(&job.job_id).await?;
            match updated.state {
                JobState::Succeeded => report.succeeded += 1,
                JobState::Failed => report.failed += 1,
                JobState::Pending => report.retrying += 1,
                JobState::Running => report.retrying += 1,
            }
        }
        for job in self.due_callbacks_async(now, JOBS_PER_ROUND).await? {
            let Some(url) = job.callback_url.clone() else {
                self.record_callback_async(
                    &job.job_id,
                    &Delivery::Permanent("no callback url".to_string()),
                )
                .await?;
                report.callbacks_failed += 1;
                continue;
            };
            let body = CallbackBody::from_job(&job);
            // 提交时查过一次，发之前**再查一次**：只查一次的话，攻击者让域名
            // 先解析到公网、回调时再指向 169.254.169.254 就绕过去了（issue #8）。
            let delivery = match self.policy().callbacks.resolve(&url).await {
                Err(message) => Delivery::Permanent(message),
                // resolve 已把域名钉成 IP；connector 只能连这些地址，避免
                // 校验与 ureq 自己再解析之间的 DNS rebinding 窗口（H-22）。
                Ok(pinned) => {
                    deliver_callback_signed_to(
                        &url,
                        &body,
                        self.policy().callbacks.token(),
                        &pinned,
                    )
                    .await
                }
            };
            self.record_callback_async(&job.job_id, &delivery).await?;
            match delivery {
                Delivery::Delivered => report.callbacks_delivered += 1,
                Delivery::Permanent(_) => report.callbacks_failed += 1,
                Delivery::Throttled | Delivery::Retryable(_) => report.callbacks_retrying += 1,
            }
        }
        Ok(report)
    }

    /// 到点该发的回调。
    pub fn due_callbacks(&self, now_ms: i64, limit: u32) -> anyhow::Result<Vec<Job>> {
        let db = self.db()?;
        let c = db.c();
        let mut stmt = c.prepare(DUE_CALLBACKS_SQL.as_str())?;
        let rows = stmt.query_map(params![now_ms, limit as i64], row_to_job)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// 记一次回调结论。
    pub fn record_callback(&self, job_id: &str, delivery: &Delivery) -> anyhow::Result<()> {
        let now = wxlike_core::types::now_ms() as i64;
        let job = self.job(job_id)?.context("no such job")?;
        let db = self.db()?;
        match delivery {
            Delivery::Delivered => db.c().execute(
                "UPDATE video_jobs SET callback_state = 'delivered', callback_error = NULL,
                        updated_at = ?2 WHERE job_id = ?1",
                params![job_id, now],
            ),
            // 限流：不烧次数，只把下次时间推后
            Delivery::Throttled => db.c().execute(
                "UPDATE video_jobs SET callback_next_retry_at = ?2
                 WHERE job_id = ?1",
                params![
                    job_id,
                    now + backoff_ms(job.callback_attempts.max(1)) as i64
                ],
            ),
            Delivery::Retryable(message) => {
                let attempts = job.callback_attempts.saturating_add(1);
                let terminal = attempts >= MAX_JOB_ATTEMPTS;
                db.c().execute(
                    "UPDATE video_jobs SET callback_state = ?2, callback_attempts = ?3,
                            callback_next_retry_at = ?4, callback_error = ?5, updated_at = ?4
                     WHERE job_id = ?1",
                    params![
                        job_id,
                        if terminal { "failed" } else { "pending" },
                        attempts,
                        now + backoff_ms(attempts) as i64,
                        truncate_err(message)
                    ],
                )
            }
            Delivery::Permanent(message) => db.c().execute(
                "UPDATE video_jobs SET callback_state = 'failed', callback_error = ?2,
                        updated_at = ?3 WHERE job_id = ?1",
                params![job_id, truncate_err(message), now],
            ),
        }?;
        Ok(())
    }

    // ── 后端切换的 async 入口：PG 走 `PgVideo`，SQLite 逐字委托上面的同步实现 ──
    //
    // worker（`run_worker_round`/`run_claimed_job`）与 HTTP handler 都只调这些
    // async 包装：`state.store.pg()` 为 `Some` 时整条状态机走 PG 仓储，否则零回归
    // 走同步 rusqlite。生产代码不引入 block_on / 独立 runtime / spawn_blocking。

    /// 查作业（PG 后端）。
    pub async fn job_async(&self, job_id: &str) -> anyhow::Result<Option<Job>> {
        let Some(pg) = self.pg() else {
            return self.job(job_id);
        };
        pg.get_job(job_id).await
    }

    /// 到点该转的作业（PG 后端）。
    pub async fn due_jobs_async(&self, now_ms: i64, limit: u32) -> anyhow::Result<Vec<Job>> {
        let Some(pg) = self.pg() else {
            return self.due_jobs(now_ms, limit);
        };
        pg.due_jobs(now_ms, limit).await
    }

    /// 领取作业 CAS（PG 后端）：`FOR UPDATE SKIP LOCKED` 语义由仓储保证，
    /// 这里按 job_id 做条件更新，与 SQLite `claim_job` 同一调用形状。
    pub async fn claim_job_async(&self, job_id: &str) -> anyhow::Result<bool> {
        let Some(pg) = self.pg() else {
            return self.claim_job(job_id);
        };
        let now = wxlike_core::types::now_ms() as i64;
        pg.claim_job_by_id(job_id, now).await
    }

    /// 转码成功（PG 后端）：写结果/武装回调，并清理本地暂存源字节。
    pub async fn succeed_job_async(&self, job_id: &str, result: &Ingested) -> anyhow::Result<Job> {
        let Some(pg) = self.pg() else {
            return self.succeed_job(job_id, result);
        };
        let now = wxlike_core::types::now_ms() as i64;
        let job = pg.succeed_job(job_id, result, now).await?;
        // PG 仓储只迁元数据，不碰本地文件；暂存源字节仍由本层清理，与 SQLite 一致。
        std::fs::remove_dir_all(self.pending_dir(job_id)).ok();
        Ok(job)
    }

    /// 转码失败（PG 后端）：退避重试或落终态，口径与 [`Self::fail_job`] 一致。
    pub async fn fail_job_async(&self, job_id: &str, failure: &JobFailure) -> anyhow::Result<Job> {
        let Some(pg) = self.pg() else {
            return self.fail_job(job_id, failure);
        };
        let now = wxlike_core::types::now_ms() as i64;
        pg.record_job_failure(
            job_id,
            &failure.message,
            failure.retryable,
            failure.throttled,
            now,
        )
        .await
    }

    /// 人工重试（PG 后端）：仅终态作业可重置。
    pub async fn requeue_job_async(&self, job_id: &str) -> anyhow::Result<Option<Job>> {
        let Some(pg) = self.pg() else {
            return self.requeue_job(job_id);
        };
        let now = wxlike_core::types::now_ms() as i64;
        pg.requeue_job(job_id, now).await
    }

    /// 到点该发的回调（PG 后端）。
    pub async fn due_callbacks_async(&self, now_ms: i64, limit: u32) -> anyhow::Result<Vec<Job>> {
        let Some(pg) = self.pg() else {
            return self.due_callbacks(now_ms, limit);
        };
        pg.due_callbacks(now_ms, limit).await
    }

    /// 记一次回调结论（PG 后端）。
    pub async fn record_callback_async(
        &self,
        job_id: &str,
        delivery: &Delivery,
    ) -> anyhow::Result<()> {
        let Some(pg) = self.pg() else {
            return self.record_callback(job_id, delivery);
        };
        let now = wxlike_core::types::now_ms() as i64;
        pg.record_callback(job_id, delivery, now).await
    }

    /// 幂等地起一个 worker（同一个存储根目录只起一个）。
    ///
    /// 谁调：`POST /api/video/jobs` 第一次提交时自起——`server/src/lib.rs` 是
    /// 热点文件，Zone E 不许改。装配分离开独立进程（Q7）后应改成二进制显式
    /// 调用 [`spawn_worker`]。
    pub fn start_worker(&self) {
        use std::collections::HashSet;
        use std::path::PathBuf;
        use std::sync::{Mutex, OnceLock, PoisonError};
        static RUNNING: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
        let set = RUNNING.get_or_init(|| Mutex::new(HashSet::new()));
        let root = self.root().to_path_buf();
        {
            let mut guard = set.lock().unwrap_or_else(PoisonError::into_inner);
            if !guard.insert(root.clone()) {
                return;
            }
        }
        if tokio::runtime::Handle::try_current().is_err() {
            // 不在 tokio 运行时里（单元测试直接调 store）：不该起后台任务
            let mut guard = set.lock().unwrap_or_else(PoisonError::into_inner);
            guard.remove(&root);
            return;
        }
        let store = self.clone();
        let _handle = spawn_worker(store, WORKER_POLL);
    }
}

impl CallbackState {
    pub(super) fn for_url(url: &Option<String>) -> Self {
        if url.is_some() {
            Self::Pending
        } else {
            Self::None
        }
    }
}
