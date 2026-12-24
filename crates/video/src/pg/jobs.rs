//! `video_jobs` 表的 async PG 仓储：入队、并发认领、状态机、指数退避与出站回调。
//!
//! 语义对齐 `crates/video/src/jobs/`（lifecycle/submit/quota）的 SQLite 实现：
//! * 作业状态 `pending/running/succeeded/failed`，回调状态
//!   `none/not_configured/pending/delivered/failed`，两条状态分开（转码成功不重转）；
//! * 认领用 `FOR UPDATE SKIP LOCKED` 的 CTE 原子"挑一条并置 running"，多个 worker
//!   并发不会领到同一条（SQLite 版靠 list + 逐行 CAS，PG 版把它收敛成一条语句）；
//! * 退避公式复用 `crate::jobs::backoff_ms`（与客户端发送队列同一来源），不另写。

use crate::jobs::{
    backoff_ms, truncate_err, CallbackState, Delivery, Job, JobState, MAX_JOB_ATTEMPTS,
    STALE_RUNNING_MS,
};
use crate::Ingested;

use super::PgVideo;

/// `video_jobs` 一行的列顺序（与下方静态 SQL 的列顺序一一对应）。
pub(crate) type PgJobRow = (
    String,         // 0 job_id
    String,         // 1 state
    i32,            // 2 attempts
    i64,            // 3 next_retry_at
    i64,            // 4 created_at
    i64,            // 5 updated_at
    Option<String>, // 6 last_error
    i64,            // 7 source_size
    Option<String>, // 8 result
    String,         // 9 callback_state
    Option<String>, // 10 callback_url
    i32,            // 11 callback_attempts
    i64,            // 12 callback_next_retry_at
    Option<String>, // 13 callback_error
    String,         // 14 owner
);

fn map_job(row: PgJobRow) -> anyhow::Result<Job> {
    let state = JobState::parse(&row.1)?;
    let callback_state = CallbackState::parse(&row.9)?;
    let result = match row.8 {
        Some(text) => Some(serde_json::from_str::<Ingested>(&text)?),
        None => None,
    };
    Ok(Job {
        job_id: row.0,
        owner: row.14,
        state,
        attempts: row.2.max(0) as u32,
        next_retry_at: row.3,
        created_at: row.4,
        updated_at: row.5,
        last_error: row.6,
        source_size: row.7.max(0) as u64,
        result,
        callback_state,
        callback_url: row.10,
        callback_attempts: row.11.max(0) as u32,
        callback_next_retry_at: row.12,
        callback_error: row.13,
    })
}

impl PgVideo {
    /// 入队一个待转作业（`job_id == video_id` 内容哈希幂等）。
    ///
    /// `ON CONFLICT (job_id) DO NOTHING`：同一份字节重复提交不产生第二行；
    /// 返回 `true` 表示本次确实新插入（对应 SQLite 版 `inserted == 1`）。
    pub async fn enqueue_job(
        &self,
        job_id: &str,
        owner: &str,
        source_size: u64,
        callback_state: &str,
        callback_url: Option<&str>,
        now_ms: i64,
    ) -> anyhow::Result<bool> {
        let affected = sqlx::query(
            "INSERT INTO video_jobs(job_id, owner, state, attempts, next_retry_at, created_at, \
             updated_at, source_size, callback_state, callback_url) \
             VALUES($1, $2, 'pending', 0, $3, $3, $3, $4, $5, $6) \
             ON CONFLICT (job_id) DO NOTHING",
        )
        .bind(job_id)
        .bind(owner)
        .bind(now_ms)
        .bind(source_size as i64)
        .bind(callback_state)
        .bind(callback_url)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected == 1)
    }

    /// 已可播内容补一条 `succeeded` 作业行（对齐 SQLite `record_ready_job`）。
    ///
    /// 冲突时只升不降：已有 `delivered` 回调状态保留；`pending` 回调的下次时间
    /// 不被后来者覆盖；owner/callback_url 不被改写。
    pub async fn record_ready_job(
        &self,
        job_id: &str,
        owner: &str,
        source_size: u64,
        result_json: &str,
        callback_state: &str,
        callback_url: Option<&str>,
        now_ms: i64,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO video_jobs(job_id, owner, state, attempts, next_retry_at, created_at, \
             updated_at, source_size, result, callback_state, callback_url, callback_next_retry_at) \
             VALUES($1, $7, 'succeeded', 0, $2, $2, $2, $3, $4, $5, $6, $2) \
             ON CONFLICT (job_id) DO UPDATE SET \
                state = 'succeeded', \
                result = excluded.result, \
                updated_at = excluded.updated_at, \
                callback_state = CASE WHEN video_jobs.callback_state = 'delivered' \
                                      THEN 'delivered' ELSE video_jobs.callback_state END, \
                callback_next_retry_at = CASE WHEN video_jobs.callback_state = 'pending' \
                                              THEN video_jobs.callback_next_retry_at \
                                              ELSE excluded.callback_next_retry_at END",
        )
        .bind(job_id)
        .bind(now_ms)
        .bind(source_size as i64)
        .bind(result_json)
        .bind(callback_state)
        .bind(callback_url)
        .bind(owner)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 按 job_id 查作业；不存在返回 `None`。
    pub async fn get_job(&self, job_id: &str) -> anyhow::Result<Option<Job>> {
        let row = sqlx::query_as::<_, PgJobRow>(
            "SELECT job_id, state, attempts, next_retry_at, created_at, updated_at, \
             last_error, source_size, result, callback_state, callback_url, \
             callback_attempts, callback_next_retry_at, callback_error, owner \
             FROM video_jobs WHERE job_id = $1",
        )
        .bind(job_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_job).transpose()
    }

    /// 到点该转的作业（pending 到期，或 running 卡住超过 `STALE_RUNNING_MS`）。
    pub async fn due_jobs(&self, now_ms: i64, limit: u32) -> anyhow::Result<Vec<Job>> {
        let rows = sqlx::query_as::<_, PgJobRow>(
            "SELECT job_id, state, attempts, next_retry_at, created_at, updated_at, \
             last_error, source_size, result, callback_state, callback_url, \
             callback_attempts, callback_next_retry_at, callback_error, owner \
             FROM video_jobs \
             WHERE (state = 'pending' AND next_retry_at <= $1) \
                OR (state = 'running' AND updated_at <= $1 - $2) \
             ORDER BY next_retry_at, created_at LIMIT $3",
        )
        .bind(now_ms)
        .bind(STALE_RUNNING_MS)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_job).collect()
    }

    /// 按 id  CAS 认领（对齐 SQLite `claim_job_at`）：只有 pending，或 running
    /// 已卡过 stale 阈值才领得到。返回是否认领成功。
    pub async fn claim_job_by_id(&self, job_id: &str, now_ms: i64) -> anyhow::Result<bool> {
        let stale_before = now_ms - STALE_RUNNING_MS;
        let affected = sqlx::query(
            "UPDATE video_jobs SET state = 'running', updated_at = $2 \
             WHERE job_id = $1 \
               AND (state = 'pending' \
                    OR (state = 'running' AND updated_at <= $3))",
        )
        .bind(job_id)
        .bind(now_ms)
        .bind(stale_before)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected == 1)
    }

    /// 原子认领一条到点作业（PG 原生并发安全）。
    ///
    /// CTE 内 `FOR UPDATE SKIP LOCKED` 挑一条并锁行，外层 UPDATE 置 running 后
    /// RETURNING；多个 worker 并发调用时，被锁住的行被跳过，**同一条作业不会被
    /// 两个 worker 同时领到**。无作业可领时返回 `None`。
    pub async fn claim_due_job(&self, now_ms: i64) -> anyhow::Result<Option<Job>> {
        let row = sqlx::query_as::<_, PgJobRow>(
            "WITH picked AS ( \
                SELECT job_id FROM video_jobs \
                WHERE (state = 'pending' AND next_retry_at <= $1) \
                   OR (state = 'running' AND updated_at <= $1 - $2) \
                ORDER BY next_retry_at, created_at LIMIT 1 \
                FOR UPDATE SKIP LOCKED \
             ) \
             UPDATE video_jobs j SET state = 'running', updated_at = $1 \
             FROM picked p WHERE j.job_id = p.job_id \
             RETURNING j.job_id, j.state, j.attempts, j.next_retry_at, j.created_at, \
                      j.updated_at, j.last_error, j.source_size, j.result, j.callback_state, \
                      j.callback_url, j.callback_attempts, j.callback_next_retry_at, \
                      j.callback_error, j.owner",
        )
        .bind(now_ms)
        .bind(STALE_RUNNING_MS)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_job).transpose()
    }

    /// 转码成功：写结果、按需武装回调（delivered 不回退；有 URL → pending；否则
    /// not_configured），返回更新后的作业。
    pub async fn succeed_job(
        &self,
        job_id: &str,
        result: &Ingested,
        now_ms: i64,
    ) -> anyhow::Result<Job> {
        let result_json = serde_json::to_string(result)?;
        let row = sqlx::query_as::<_, PgJobRow>(
            "UPDATE video_jobs SET state = 'succeeded', result = $2, last_error = NULL, \
             updated_at = $3, \
             callback_state = CASE \
                 WHEN callback_state = 'delivered' THEN 'delivered' \
                 WHEN callback_url IS NOT NULL THEN 'pending' \
                 ELSE 'not_configured' END, \
             callback_next_retry_at = $3 \
             WHERE job_id = $1 \
             RETURNING job_id, state, attempts, next_retry_at, created_at, updated_at, \
                       last_error, source_size, result, callback_state, callback_url, \
                       callback_attempts, callback_next_retry_at, callback_error, owner",
        )
        .bind(job_id)
        .bind(result_json)
        .bind(now_ms)
        .fetch_optional(&self.pool)
        .await?;
        let job = row
            .map(map_job)
            .transpose()?
            .ok_or_else(|| anyhow::anyhow!("job {job_id} vanished after success"))?;
        Ok(job)
    }

    /// 转码失败：按 `retryable/throttled` 与尝试次数决定退避重试或落终态。
    ///
    /// 与 SQLite `fail_job` 同一公式：`throttled` 不烧尝试次数；不可重试或次数
    /// 用尽 → `failed`（`next_retry_at=now`），否则回 `pending` 并按
    /// `backoff_ms` 推后 `next_retry_at`。返回更新后的作业。
    pub async fn record_job_failure(
        &self,
        job_id: &str,
        message: &str,
        retryable: bool,
        throttled: bool,
        now_ms: i64,
    ) -> anyhow::Result<Job> {
        let job = self
            .get_job(job_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("no such job {job_id}"))?;
        let attempts = if throttled {
            job.attempts
        } else {
            job.attempts.saturating_add(1)
        };
        let terminal = !retryable || attempts >= MAX_JOB_ATTEMPTS;
        let delay = if terminal {
            0
        } else {
            backoff_ms(attempts.max(1)) as i64
        };
        let next_retry_at = now_ms + delay;
        let state = if terminal { "failed" } else { "pending" };
        let error = truncate_err(message);
        sqlx::query(
            "UPDATE video_jobs SET state = $2, attempts = $3, next_retry_at = $4, \
             last_error = $5, updated_at = $4 WHERE job_id = $1",
        )
        .bind(job_id)
        .bind(state)
        .bind(attempts as i32)
        .bind(next_retry_at)
        .bind(error)
        .execute(&self.pool)
        .await?;
        self.get_job(job_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("job {job_id} vanished after failure"))
    }

    /// 人工重试：仅终态 `failed` 作业可重置，清零尝试次数退回 `pending`。
    /// 返回 `None` 表示作业不存在或不是终态（与 SQLite 版 `changed == 0` 一致）。
    pub async fn requeue_job(&self, job_id: &str, now_ms: i64) -> anyhow::Result<Option<Job>> {
        let affected = sqlx::query(
            "UPDATE video_jobs SET state = 'pending', attempts = 0, next_retry_at = $2, \
             last_error = NULL, updated_at = $2, \
             callback_state = CASE WHEN callback_url IS NOT NULL THEN 'pending' \
                                   ELSE callback_state END, \
             callback_attempts = 0, callback_error = NULL, callback_next_retry_at = $2 \
             WHERE job_id = $1 AND state = 'failed'",
        )
        .bind(job_id)
        .bind(now_ms)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if affected == 0 {
            return Ok(None);
        }
        self.get_job(job_id).await
    }

    /// 到点该发的回调（pending 且作业已终态 succeeded/failed）。
    pub async fn due_callbacks(&self, now_ms: i64, limit: u32) -> anyhow::Result<Vec<Job>> {
        let rows = sqlx::query_as::<_, PgJobRow>(
            "SELECT job_id, state, attempts, next_retry_at, created_at, updated_at, \
             last_error, source_size, result, callback_state, callback_url, \
             callback_attempts, callback_next_retry_at, callback_error, owner \
             FROM video_jobs \
             WHERE callback_state = 'pending' AND callback_next_retry_at <= $1 \
               AND state IN ('succeeded', 'failed') \
             ORDER BY callback_next_retry_at, created_at LIMIT $2",
        )
        .bind(now_ms)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_job).collect()
    }

    /// 记一次回调投递结论（对齐 SQLite `record_callback` 四分支）。
    pub async fn record_callback(
        &self,
        job_id: &str,
        delivery: &Delivery,
        now_ms: i64,
    ) -> anyhow::Result<()> {
        let job = self
            .get_job(job_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("no such job {job_id}"))?;
        match delivery {
            Delivery::Delivered => {
                sqlx::query(
                    "UPDATE video_jobs SET callback_state = 'delivered', callback_error = NULL, \
                     updated_at = $2 WHERE job_id = $1",
                )
                .bind(job_id)
                .bind(now_ms)
                .execute(&self.pool)
                .await?;
            }
            Delivery::Throttled => {
                let next = now_ms + backoff_ms(job.callback_attempts.max(1)) as i64;
                sqlx::query("UPDATE video_jobs SET callback_next_retry_at = $2 WHERE job_id = $1")
                    .bind(job_id)
                    .bind(next)
                    .execute(&self.pool)
                    .await?;
            }
            Delivery::Retryable(message) => {
                let attempts = job.callback_attempts.saturating_add(1);
                let terminal = attempts >= MAX_JOB_ATTEMPTS;
                let next = now_ms + backoff_ms(attempts) as i64;
                let state = if terminal { "failed" } else { "pending" };
                sqlx::query(
                    "UPDATE video_jobs SET callback_state = $2, callback_attempts = $3, \
                     callback_next_retry_at = $4, callback_error = $5, updated_at = $4 \
                     WHERE job_id = $1",
                )
                .bind(job_id)
                .bind(state)
                .bind(attempts as i32)
                .bind(next)
                .bind(truncate_err(message))
                .execute(&self.pool)
                .await?;
            }
            Delivery::Permanent(message) => {
                sqlx::query(
                    "UPDATE video_jobs SET callback_state = 'failed', callback_error = $2, \
                     updated_at = $3 WHERE job_id = $1",
                )
                .bind(job_id)
                .bind(truncate_err(message))
                .bind(now_ms)
                .execute(&self.pool)
                .await?;
            }
        }
        Ok(())
    }

    /// 某用户当前排队/在飞的作业数与被占源字节（配额原语）。
    pub async fn user_usage(&self, owner: &str) -> anyhow::Result<(u32, u64)> {
        let row = sqlx::query_as::<_, (i64, i64)>(
            "SELECT COUNT(*), COALESCE(SUM(source_size), 0)::BIGINT FROM video_jobs \
             WHERE owner = $1 AND state IN ('pending', 'running')",
        )
        .bind(owner)
        .fetch_one(&self.pool)
        .await?;
        Ok((row.0.max(0) as u32, row.1.max(0) as u64))
    }

    /// 全站排队/在飞作业的源字节总量（磁盘预算原语）。
    pub async fn total_pending_bytes(&self) -> anyhow::Result<u64> {
        let bytes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(source_size), 0)::BIGINT FROM video_jobs \
             WHERE state IN ('pending', 'running')",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(bytes.max(0) as u64)
    }
}
