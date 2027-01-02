//! 媒体作业调度与执行：提交/状态/取消、worker 轮询、认领、执行与产物落库。

use super::*;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use wxlike_sqlstore::params;

use crate::access::{add_ref_conn, RefSpec};
use crate::db::now_ms;
use crate::error::{MediaError, Result};
use crate::ids;
use crate::model::{Artifact, Audience, JobState, ObjectRecord, Preset, Purpose, RefType};
use crate::store::stream_digest_file;
use crate::MediaService;

impl MediaService {
    /// Submit is idempotent per `(object, preset)`: the second call returns the
    /// first job. The caller must be allowed to read the source object.
    pub async fn submit_job(
        &self,
        user_id: &str,
        object_id: &str,
        preset: Preset,
    ) -> Result<JobView> {
        self.authorize_read(user_id, object_id).await?;
        let existing = self.find_job(object_id, preset).await?;
        if let Some(row) = existing {
            if row.owner == user_id {
                return Ok(view_of(row));
            }
            return Err(MediaError::Forbidden);
        }
        let now = now_ms();
        let job_id = ids::opaque_id("job");
        let budget = serde_json::to_string(&Budget::default())?;
        self.db
            .conn()
            .execute(
                "INSERT OR IGNORE INTO media_job
                    (job_id, owner, object_id, preset, state, attempts, next_retry_at,
                     budget, outputs, error, created_at, updated_at)
                 VALUES(?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6, '[]', NULL, ?7, ?7)",
                params![
                    job_id,
                    user_id,
                    object_id,
                    preset.as_str(),
                    now,
                    budget,
                    now
                ],
            )
            .await?;
        let row = self
            .find_job(object_id, preset)
            .await?
            .ok_or_else(|| MediaError::internal("job insert vanished"))?;
        Ok(view_of(row))
    }

    pub async fn job_status(&self, user_id: &str, job_id: &str) -> Result<JobView> {
        Ok(view_of(self.owned_job(user_id, job_id).await?))
    }

    pub async fn cancel_job(&self, user_id: &str, job_id: &str) -> Result<JobView> {
        let row = self.owned_job(user_id, job_id).await?;
        if row.state.terminal() {
            return Ok(view_of(row));
        }
        self.flag_cancel(job_id);
        let now = now_ms();
        self.db
            .conn()
            .execute(
                "UPDATE media_job SET state = 'canceled', updated_at = ?1
                 WHERE job_id = ?2 AND owner = ?3 AND state IN ('pending', 'running')",
                params![now, job_id, user_id],
            )
            .await?;
        self.remove_work_dir(job_id);
        self.owned_job(user_id, job_id).await.map(view_of)
    }

    fn flag_cancel(&self, job_id: &str) {
        if let Some(flag) = self
            .cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(job_id)
        {
            flag.store(true, Ordering::SeqCst);
        }
    }

    fn remove_work_dir(&self, job_id: &str) {
        std::fs::remove_dir_all(self.store.work_path(job_id)).ok();
    }

    async fn find_job(&self, object_id: &str, preset: Preset) -> Result<Option<JobRow>> {
        Ok(self
            .db
            .conn()
            .query_row(
                "SELECT job_id, owner, object_id, preset, state, attempts, budget, outputs, error
                 FROM media_job WHERE object_id = ?1 AND preset = ?2",
                params![object_id, preset.as_str()],
                row_from_sql,
            )
            .await
            .optional()?)
    }

    async fn owned_job(&self, user_id: &str, job_id: &str) -> Result<JobRow> {
        let row = self
            .db
            .conn()
            .query_row(
                "SELECT job_id, owner, object_id, preset, state, attempts, budget, outputs, error
                 FROM media_job WHERE job_id = ?1",
                params![job_id],
                row_from_sql,
            )
            .await
            .optional()?;
        match row {
            Some(row) if row.owner == user_id => Ok(row),
            _ => Err(MediaError::NotFound),
        }
    }

    async fn due_job_ids(&self, now: i64, limit: u32) -> Result<Vec<String>> {
        let mut stmt = self.db.conn().prepare(
            "SELECT job_id FROM media_job
             WHERE (state = 'pending' AND next_retry_at <= ?1)
                OR (state = 'running' AND updated_at < ?2)
             ORDER BY created_at LIMIT ?3",
        )?;
        let stale_before = now - self.config.job_stale_ms;
        let rows = stmt
            .query_map(params![now, stale_before, i64::from(limit)], |r| r.get(0))
            .await?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Process due jobs. Each job owns a private work directory and never holds
    /// the database lock while a child process runs.
    pub async fn run_due_jobs(&self, limit: u32) -> Result<usize> {
        let now = now_ms();
        let ids = self.due_job_ids(now, limit).await?;
        let mut done = 0;
        for job_id in ids {
            if self.claim_job(&job_id, now).await? {
                self.execute_job(&job_id).await;
                done += 1;
            }
        }
        Ok(done)
    }

    /// 起一条作业循环，让**运行中的进程**真的去执行 `media_job`。
    ///
    /// 为什么需要它：`POST /api/v1/jobs` 只把作业写进表，此前全仓
    /// `run_due_jobs` 的调用方**只有测试**（`processing.rs` 的单测与
    /// `tests/g04.rs`）——也就是说线上"提交转码"之后没有任何东西会去执行它，
    /// 客户端只能轮询到一个永远不动的状态。挂载路由（#295）没有暴露这一点，
    /// 因为测试是直接调用 `run_due_jobs` 才绿的。
    ///
    /// ffmpeg 子进程等待在 [`Self::run_job`] 内部用 `spawn_blocking` 隔离到
    /// 阻塞池；这里的 async 循环只做调度与 DB 编排。
    pub fn spawn_job_worker(
        self: Arc<Self>,
        every: Duration,
        batch: u32,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                Self::worker_round(&self, batch).await;
            }
        })
    }

    /// 一轮：跑完到点的作业，结果只记日志。
    async fn worker_round(self: &Arc<Self>, batch: u32) {
        match self.run_due_jobs(batch).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(jobs = n, "media 作业循环：一轮做完"),
            Err(err) => tracing::warn!(error = %err, "media 作业循环：一轮失败"),
        }
    }

    async fn claim_job(&self, job_id: &str, now: i64) -> Result<bool> {
        let changed = self
            .db
            .conn()
            .execute(
                "UPDATE media_job SET state = 'running', attempts = attempts + 1, updated_at = ?1
                 WHERE job_id = ?2 AND (state = 'pending' OR state = 'running')",
                params![now, job_id],
            )
            .await?;
        Ok(changed > 0)
    }

    async fn execute_job(&self, job_id: &str) {
        let outcome = self.run_job(job_id).await;
        self.remove_work_dir(job_id);
        if let Err(err) = outcome {
            self.settle_failure(job_id, err).await;
        }
    }

    async fn run_job(&self, job_id: &str) -> Result<()> {
        let row = self.job_row_any(job_id).await?;
        if row.state == JobState::Canceled {
            return Ok(());
        }
        let source = self.object(&row.object_id).await?;
        let work = self.store.work_path(job_id);
        std::fs::create_dir_all(&work)?;
        let input = work.join("input.bin");
        self.copy_source(&source, &input).await?;
        self.sniff_input(&input)?;
        // 子进程等待是真正的阻塞 IO，隔离到阻塞池，不占 tokio worker。
        let probe = {
            let runner = self.runner.clone();
            let input = input.clone();
            let budget = row.budget.clone();
            match tokio::task::spawn_blocking(move || runner.probe(&input, &budget)).await {
                Ok(inner) => inner?,
                Err(e) => {
                    return Err(MediaError::internal(format!("job task join: {e}")))
                }
            }
        };
        validate_probe(&probe, row.preset, &row.budget)?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(job_id.to_string(), cancel.clone());
        let output_dir = work.join("out");
        std::fs::create_dir_all(&output_dir)?;
        let request = TransformRequest {
            input: input.clone(),
            preset: row.preset,
            output_dir,
            budget: row.budget.clone(),
            deadline_ms: now_ms() + row.budget.timeout_ms as i64,
            cancel,
        };
        let outputs = {
            let runner = self.runner.clone();
            match tokio::task::spawn_blocking(move || runner.transform(&request)).await {
                Ok(inner) => inner?,
                Err(e) => {
                    return Err(MediaError::internal(format!("job task join: {e}")))
                }
            }
        };
        self.cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(job_id);
        self.publish_artifacts(&row, &outputs).await
    }

    async fn job_row_any(&self, job_id: &str) -> Result<JobRow> {
        let row = self
            .db
            .conn()
            .query_row(
                "SELECT job_id, owner, object_id, preset, state, attempts, budget, outputs, error
                 FROM media_job WHERE job_id = ?1",
                params![job_id],
                row_from_sql,
            )
            .await
            .optional()?;
        row.ok_or(MediaError::NotFound)
    }

    async fn copy_source(&self, source: &ObjectRecord, input: &Path) -> Result<()> {
        let Some(mut file) = self.store.open(&source.object_id).await? else {
            return Err(MediaError::NotFound);
        };
        let mut out = std::fs::File::create(input)?;
        std::io::copy(&mut file, &mut out)?;
        Ok(())
    }

    fn sniff_input(&self, input: &Path) -> Result<()> {
        let mut file = std::fs::File::open(input)?;
        let mut head = vec![0u8; PROBE_HEAD_BYTES];
        let read = file.read(&mut head)?;
        head.truncate(read);
        sniff_container(&head).map(|_| ())
    }

    /// Derived artifacts live exactly as long as their source. Called from
    /// [`crate::files::MediaService::gc_object`] before the source blob is
    /// removed, so a cleanup never leaves an orphan rendition behind.
    pub(crate) async fn purge_derived_for_source(&self, source_id: &str) -> Result<usize> {
        let jobs: Vec<(String, String)> = {
            let mut stmt = self
                .db
                .conn()
                .prepare("SELECT job_id, outputs FROM media_job WHERE object_id = ?1")?;
            let rows = stmt
                .query_map(params![source_id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .await?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let mut removed = 0;
        for (job_id, raw) in jobs {
            let outputs: Vec<Artifact> = serde_json::from_str(&raw).unwrap_or_default();
            for artifact in outputs {
                crate::access::remove_ref_conn(
                    &self.db.conn(),
                    &artifact.object_id,
                    RefType::Derived,
                    &job_id,
                    now_ms(),
                )
                .await?;
                if self.gc_object(&artifact.object_id).await? {
                    removed += 1;
                }
            }
            self.db
                .conn()
                .execute(
                    "UPDATE media_job SET outputs = '[]' WHERE job_id = ?1",
                    params![job_id],
                )
                .await?;
        }
        Ok(removed)
    }

    async fn publish_artifacts(&self, row: &JobRow, outputs: &[TransformOutput]) -> Result<()> {
        if outputs.is_empty() {
            return Err(MediaError::Unsupported("runner produced no outputs".into()));
        }
        let mut artifacts = Vec::new();
        for output in outputs {
            let size = std::fs::metadata(&output.path)?.len();
            if size == 0 || size > row.budget.max_output_bytes {
                return Err(MediaError::BudgetExceeded(format!(
                    "{} output size",
                    output.kind
                )));
            }
            let digest = stream_digest_file(&output.path)?;
            self.store.put_file(&digest, &output.path).await?;
            artifacts.push(Artifact {
                kind: output.kind.clone(),
                object_id: digest.clone(),
                size,
                digest,
                mime: output.mime.clone(),
            });
        }
        self.finish_success(row, artifacts).await
    }

    async fn finish_success(&self, row: &JobRow, artifacts: Vec<Artifact>) -> Result<()> {
        let now = now_ms();
        let outputs = serde_json::to_string(&artifacts)?;
        self.db
            .with_tx(|tx| async move {
                for artifact in &artifacts {
                    tx.execute(
                        "INSERT INTO media_object
                            (object_id, owner, size, digest, mime, status, access_epoch, created_at)
                         VALUES(?1, ?2, ?3, ?1, ?4, 'ready', 0, ?5)
                         ON CONFLICT(object_id) DO NOTHING",
                        params![
                            artifact.object_id,
                            row.owner,
                            artifact.size as i64,
                            artifact.mime,
                            now
                        ],
                    )
                    .await?;
                    let audience = Audience::User {
                        id: row.owner.clone(),
                    };
                    let spec = RefSpec {
                        ref_type: RefType::Derived,
                        ext_id: &row.job_id,
                        owner: &row.owner,
                        audience: &audience,
                        purpose: Purpose::Derived,
                    };
                    add_ref_conn(&tx, &artifact.object_id, &spec, now).await?;
                }
                tx.execute(
                    "UPDATE media_job SET state = 'succeeded', outputs = ?1, error = NULL,
                            updated_at = ?2 WHERE job_id = ?3",
                    params![outputs, now, row.job_id],
                )
                .await?;
                Ok(())
            })
            .await
    }

    async fn settle_failure(&self, job_id: &str, err: MediaError) {
        let Ok(row) = self.job_row_any(job_id).await else {
            return;
        };
        if row.state == JobState::Canceled {
            return;
        }
        let terminal = row.state.terminal() || row.attempts >= self.config.max_job_attempts;
        let retryable = !matches!(
            err,
            MediaError::Canceled | MediaError::Unsupported(_) | MediaError::BudgetExceeded(_)
        );
        let now = now_ms();
        let (state, next_retry) = if retryable && !terminal {
            (JobState::Pending, now + RETRY_BACKOFF_MS)
        } else {
            (JobState::Failed, now)
        };
        self.db
            .conn()
            .execute(
                "UPDATE media_job SET state = ?1, error = ?2, next_retry_at = ?3, updated_at = ?4
                 WHERE job_id = ?5 AND state <> 'canceled'",
                params![state.as_str(), err.to_string(), next_retry, now, job_id],
            )
            .await
            .ok();
        tracing::warn!(job_id, error = %err, "media job failed");
    }
}
