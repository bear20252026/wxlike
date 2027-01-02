use std::sync::Arc;

use wxlike_sqlstore::params;

use crate::audit::{AuditLog, Draft, Outcome};
use crate::auth::Role;
use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::identity::PlatformPort;
use crate::read::{kind_state_clause, now_ms, paging, Paged};
use crate::store::Store;

use super::model::{row_to_job, JOB_COLS, JOB_KINDS};
use super::*;

/// 批量任务逐条审计 + 回执写库所需的全部字段。
struct AuditBatchItemInput<'a> {
    actor: &'a str,
    role: Role,
    trace: &'a str,
    reason: &'a str,
    target: &'a str,
    id: &'a str,
    ok: bool,
    receipt: &'a Receipt,
}

impl JobService {
    pub fn new(store: Store, audit: AuditLog, port: Arc<dyn PlatformPort>) -> Self {
        Self { store, audit, port }
    }

    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    pub async fn enqueue(&self, kind: &str, ref_id: &str) -> Result<Job> {
        if !JOB_KINDS.contains(&kind) {
            return Err(AdminError::bad_input(format!(
                "未知作业类型 {kind:?}（只收 {}）",
                JOB_KINDS.join("/")
            )));
        }
        let now = now_ms();
        let id = format!("job_{}", wxlike_platform::random_hex(8));
        self.store.conn().execute(
            "INSERT INTO g14_job (id, kind, ref_id, state, attempts, retry_of, payload, last_error, \
             created_at, updated_at, finished_at) VALUES (?1,?2,?3,'queued',0,NULL,'{}','',?4,?4,NULL)",
            params![id, kind, ref_id, now],
        ).await?;
        self.job(&id).await?.ok_or(AdminError::NotFound)
    }

    pub async fn list(&self, filter: &JobFilter) -> Result<Paged<Job>> {
        let (limit, offset) = paging(filter.limit, filter.offset);
        let mut clause =
            kind_state_clause(filter.kind.as_deref(), filter.state.map(|s| s.as_str()));
        let conn = self.store.conn();
        Paged::query(
            &conn,
            &mut clause,
            "g14_job",
            JOB_COLS,
            " ORDER BY created_at DESC",
            limit,
            offset,
            row_to_job,
        )
        .await
    }

    pub async fn job(&self, id: &str) -> Result<Option<Job>> {
        let conn = self.store.conn();
        Ok(conn
            .query_row(
                &format!("SELECT {JOB_COLS} FROM g14_job WHERE id = ?1"),
                [id],
                row_to_job,
            )
            .await
            .ok())
    }

    /// 重试：只把原作业拉回 queued，不新建行。已排队/运行中的重试是空操作
    /// （幂等），避免连点两次产生两次执行。
    pub async fn retry(&self, actor: &str, role: Role, trace: &str, id: &str) -> Result<Job> {
        auth::require(role, Resource::Job, Action::Write)?;
        let job = self.job(id).await?.ok_or(AdminError::NotFound)?;
        let state = JobState::parse(&job.state)
            .ok_or_else(|| AdminError::bad_input("库里的作业状态认不出"))?;
        if !state.retryable() {
            if state == JobState::Queued || state == JobState::Running {
                return Ok(job);
            }
            return Err(AdminError::bad_input(format!(
                "作业 {id} 当前是 {}：只有 failed/cancelled 能重试",
                state.as_str()
            )));
        }
        let now = now_ms();
        self.store
            .conn()
            .execute(
                "UPDATE g14_job SET state = 'queued', attempts = attempts + 1, last_error = '', \
             updated_at = ?2, finished_at = NULL WHERE id = ?1",
                params![id, now],
            )
            .await?;
        let updated = self.job(id).await?.ok_or(AdminError::NotFound)?;
        self.audit
            .append(
                Draft::new(actor, role.as_str(), "job.retry", "job", id)
                    .reason("重试作业")
                    .trace(trace)
                    .before(serde_json::json!({"state": state.as_str(), "attempts": job.attempts}))
                    .after(serde_json::json!({
                        "state": "queued",
                        "attempts": updated.attempts,
                        "same_job": true,
                    })),
            )
            .await?;
        Ok(updated)
    }

    pub async fn cancel(&self, actor: &str, role: Role, trace: &str, id: &str) -> Result<Job> {
        auth::require(role, Resource::Job, Action::Write)?;
        let job = self.job(id).await?.ok_or(AdminError::NotFound)?;
        let state = JobState::parse(&job.state)
            .ok_or_else(|| AdminError::bad_input("库里的作业状态认不出"))?;
        if state == JobState::Cancelled {
            return Ok(job); // 幂等
        }
        if !state.cancellable() {
            return Err(AdminError::bad_input(format!(
                "作业 {id} 已经是终态 {}，不能取消",
                state.as_str()
            )));
        }
        let now = now_ms();
        self.store.conn().execute(
            "UPDATE g14_job SET state = 'cancelled', updated_at = ?2, finished_at = ?2 WHERE id = ?1",
            params![id, now],
        ).await?;
        let updated = self.job(id).await?.ok_or(AdminError::NotFound)?;
        self.audit
            .append(
                Draft::new(actor, role.as_str(), "job.cancel", "job", id)
                    .reason("取消作业")
                    .trace(trace)
                    .before(serde_json::json!({"state": state.as_str()}))
                    .after(serde_json::json!({"state": "cancelled"})),
            )
            .await?;
        Ok(updated)
    }

    /// 批量处罚作业：逐条执行、逐条回执、可中途取消。
    ///
    /// 取消判定放在**每一项之前**读库：这样另一个请求（`cancel`）写下的标记
    /// 会在下一项生效，而不是等整批跑完才看。取消标记仍在每一项之前读库判定。
    pub async fn run_batch(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        reason: &str,
        targets: &[String],
    ) -> Result<Job> {
        let (id, mut receipt) = self.run_batch_start(role, reason, targets).await?;

        self.run_batch_items(actor, role, trace, reason, targets, &id, &mut receipt)
            .await?;
        self.finish_batch(actor, role, trace, reason, &id, &receipt)
            .await
    }

    async fn run_batch_start(
        &self,
        role: Role,
        reason: &str,
        targets: &[String],
    ) -> Result<(String, Receipt)> {
        auth::require(role, Resource::Identity, Action::Destructive)?;
        if reason.trim().is_empty() {
            return Err(AdminError::bad_input("批量处罚必须给统一理由"));
        }
        if targets.is_empty() {
            return Err(AdminError::bad_input("批量处罚的目标列表为空"));
        }
        let now = now_ms();
        let id = format!("job_{}", wxlike_platform::random_hex(8));
        let target_hash = crate::identity::batch_target_hash(targets);
        let receipt = Receipt {
            target_hash,
            total: targets.len(),
            ..Default::default()
        };
        self.store.conn().execute(
            "INSERT INTO g14_job (id, kind, ref_id, state, attempts, retry_of, payload, last_error, \
             created_at, updated_at, finished_at) VALUES (?1,'batch_identity','', 'running',1,NULL,?2,'',?3,?3,NULL)",
            params![id, serde_json::json!({"receipt": receipt}).to_string(), now],
        ).await?;
        Ok((id, receipt))
    }

    async fn run_batch_items(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        reason: &str,
        targets: &[String],
        id: &str,
        receipt: &mut Receipt,
    ) -> Result<()> {
        for target in targets {
            if self.batch_cancelled(id).await? {
                receipt.cancelled = true;
                receipt.skipped = receipt.total - receipt.processed;
                break;
            }
            let cmd = crate::identity::Command {
                target: target.clone(),
                reason: reason.trim().to_string(),
                until_ms: None,
                actor: actor.to_string(),
                trace: trace.to_string(),
                verb: None,
            };
            let outcome = self.port.suspend_user(&cmd).await;
            receipt.record(target, &outcome);
            // **逐条**审计：批量不等于一条"批量"记录。每个目标都要能单独追责。
            let ok = outcome.is_ok();
            self.audit_batch_item(&AuditBatchItemInput {
                actor,
                role,
                trace,
                reason,
                target,
                id,
                ok,
                receipt,
            })
            .await?;
        }

        Ok(())
    }

    /// 取消判定读库。
    async fn batch_cancelled(&self, id: &str) -> Result<bool> {
        Ok(self
            .job(id)
            .await?
            .map(|j| j.state == "cancelled")
            .unwrap_or(true))
    }

    /// 留痕 + 回执写库。
    async fn audit_batch_item(&self, input: &AuditBatchItemInput<'_>) -> Result<()> {
        let AuditBatchItemInput {
            actor,
            role,
            trace,
            reason,
            target,
            id,
            ok,
            receipt,
        } = *input;
        let snapshot = receipt.clone();
        self.audit
            .append(
                Draft::new(actor, role.as_str(), "identity.suspend", "user", target)
                    .reason(reason)
                    .trace(trace)
                    .outcome(if ok { Outcome::Ok } else { Outcome::Failed })
                    .detail(serde_json::json!({"batch_job": id})),
            )
            .await?;
        self.write_receipt(id, &snapshot).await
    }

    async fn finish_batch(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        reason: &str,
        id: &str,
        receipt: &Receipt,
    ) -> Result<Job> {
        let final_state = if receipt.cancelled {
            JobState::Cancelled.as_str()
        } else if receipt.failed > 0 {
            // 部分失败不假装成功：整批标 failed，回执里能看到哪几条失败
            JobState::Failed.as_str()
        } else {
            JobState::Succeeded.as_str()
        };
        self.write_receipt(id, receipt).await?;
        let now = now_ms();
        self.store
            .conn()
            .execute(
                "UPDATE g14_job SET state = ?2, updated_at = ?3, finished_at = ?3 WHERE id = ?1",
                params![id, final_state, now],
            )
            .await?;
        self.audit
            .append(
                Draft::new(actor, role.as_str(), "job.batch_identity", "job", id)
                    .reason(reason)
                    .trace(trace)
                    .outcome(if receipt.failed > 0 {
                        Outcome::Failed
                    } else {
                        Outcome::Ok
                    })
                    .after(serde_json::json!({
                        "state": final_state,
                        "total": receipt.total,
                        "processed": receipt.processed,
                        "failed": receipt.failed,
                        "cancelled": receipt.cancelled,
                    })),
            )
            .await?;
        self.job(id).await?.ok_or(AdminError::NotFound)
    }

    async fn write_receipt(&self, id: &str, receipt: &Receipt) -> Result<()> {
        let payload = serde_json::json!({"receipt": receipt});
        self.store
            .conn()
            .execute(
                "UPDATE g14_job SET payload = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, payload.to_string(), now_ms()],
            )
            .await?;
        Ok(())
    }

    /// 作业完成回执（域侧任务结束时调用；不在 adminx 里执行真实工作）。
    pub async fn finish(&self, id: &str, ok: bool, error: &str) -> Result<()> {
        let state = if ok {
            JobState::Succeeded.as_str()
        } else {
            JobState::Failed.as_str()
        };
        let now = now_ms();
        self.store.conn().execute(
            "UPDATE g14_job SET state = ?2, last_error = ?3, updated_at = ?4, finished_at = ?4 \
             WHERE id = ?1 AND state IN ('queued','running')",
            params![id, state, error, now],
        ).await?;
        Ok(())
    }
}
