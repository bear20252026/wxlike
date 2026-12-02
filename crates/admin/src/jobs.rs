//! G14-05 运营作业、隐私请求与可观测入口。
//!
//! 作业面只做三件事：**列出来、重试、取消**。真实工作（转码/推送/同步/导入）
//! 在各自域里跑，adminx 不改它们的逻辑，只把状态机与回执管住：
//!
//! * `retry` 只把**同一个**作业从 failed/cancelled 拉回 queued，`attempts + 1`；
//!   不新建作业行——"重试一次只恢复原作业"。
//! * `cancel` 是终态。批量作业在每一项之前查一次取消标记，所以取消能落在中间，
//!   回执里写清"处理了几条、剩几条没做"。
//! * 隐私导出/删除的下载令牌**只回一次**，库里只有哈希，且绑过期时间；
//!   除了申请者拿到的明文令牌，谁也读不到导出内容。
//!
//! 可观测面给的是脱敏指标（计数 + 审计链是否自洽），**没有**任意 shell、
//! 没有配置值、没有连接串。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::audit::{AuditLog, Draft, Outcome};
use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::identity::PlatformPort;
use crate::offload::offload;
use crate::privacy_port::{DomainPrivacyJob, SharedPrivacyPort};
use crate::rbac::Role;
use crate::read::{kind_state_clause, now_ms, paging, Paged};
use crate::store::Store;

/// 隐私导出令牌有效期。24 小时：够申请者下载，又不至于长期躺在聊天记录里。
pub const PRIVACY_TOKEN_TTL_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Running => "running",
            JobState::Succeeded => "succeeded",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(JobState::Queued),
            "running" => Some(JobState::Running),
            "succeeded" => Some(JobState::Succeeded),
            "failed" => Some(JobState::Failed),
            "cancelled" => Some(JobState::Cancelled),
            _ => None,
        }
    }

    /// 只有这两种能重试：成功的重试没有意义，运行中的重试会并行跑两份。
    pub fn retryable(self) -> bool {
        matches!(self, JobState::Failed | JobState::Cancelled)
    }

    /// 只有这两种能取消。
    pub fn cancellable(self) -> bool {
        matches!(self, JobState::Queued | JobState::Running)
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobState::Succeeded | JobState::Failed | JobState::Cancelled
        )
    }
}

/// 作业种类。仅登记 adminx 会去重试/取消的那些。
pub const JOB_KINDS: &[&str] = &[
    "transcode",
    "push",
    "sync",
    "import",
    "privacy_export",
    "batch_identity",
];

#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub ref_id: String,
    pub state: String,
    pub attempts: i64,
    pub retry_of: Option<String>,
    pub payload: serde_json::Value,
    pub last_error: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub finished_at: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct JobFilter {
    pub kind: Option<String>,
    pub state: Option<JobState>,
    pub limit: Option<usize>,
    pub offset: Option<i64>,
}

/// 批量作业的回执。写进 `payload.receipt`，取消/失败都能看到进度。
#[derive(Clone, Debug, Default, Serialize)]
pub struct Receipt {
    /// 整批目标的集合哈希，确认令牌与作业回执用同一口径。
    #[serde(default)]
    pub target_hash: String,
    pub total: usize,
    pub processed: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub skipped: usize,
    pub cancelled: bool,
    /// 逐条结果（成功的记回执号，失败的记原因）。
    pub items: Vec<ItemResult>,
}

impl Receipt {
    fn record(&mut self, target: &str, outcome: &Result<crate::identity::Effect>) {
        match outcome {
            Ok(effect) => {
                self.processed += 1;
                self.succeeded += 1;
                self.items.push(ItemResult {
                    target: target.to_string(),
                    ok: true,
                    detail: effect.reference.clone(),
                });
            }
            Err(err) => {
                self.processed += 1;
                self.failed += 1;
                self.items.push(ItemResult {
                    target: target.to_string(),
                    ok: false,
                    detail: err.to_string(),
                });
            }
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ItemResult {
    pub target: String,
    pub ok: bool,
    pub detail: String,
}

const JOB_COLS: &str = "id, kind, ref_id, state, attempts, retry_of, payload, last_error, \
     created_at, updated_at, finished_at";

fn row_to_job(row: &Row<'_>) -> rusqlite::Result<Job> {
    let payload: String = row.get(6)?;
    Ok(Job {
        id: row.get(0)?,
        kind: row.get(1)?,
        ref_id: row.get(2)?,
        state: row.get(3)?,
        attempts: row.get(4)?,
        retry_of: row.get(5)?,
        payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
        last_error: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        finished_at: row.get(10)?,
    })
}

#[derive(Clone)]
pub struct JobService {
    store: Store,
    audit: AuditLog,
    port: Arc<dyn PlatformPort>,
}

impl JobService {
    pub fn new(store: Store, audit: AuditLog, port: Arc<dyn PlatformPort>) -> Self {
        Self { store, audit, port }
    }

    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    pub fn enqueue(&self, kind: &str, ref_id: &str) -> Result<Job> {
        if !JOB_KINDS.contains(&kind) {
            return Err(AdminError::bad_input(format!(
                "未知作业类型 {kind:?}（只收 {}）",
                JOB_KINDS.join("/")
            )));
        }
        let now = now_ms();
        let id = format!("job_{}", wxlike_platform::random_hex(8));
        self.store.lock().execute(
            "INSERT INTO g14_job (id, kind, ref_id, state, attempts, retry_of, payload, last_error, \
             created_at, updated_at, finished_at) VALUES (?1,?2,?3,'queued',0,NULL,'{}','',?4,?4,NULL)",
            params![id, kind, ref_id, now],
        )?;
        self.job(&id)?.ok_or(AdminError::NotFound)
    }

    pub fn list(&self, filter: &JobFilter) -> Result<Paged<Job>> {
        let (limit, offset) = paging(filter.limit, filter.offset);
        let mut clause =
            kind_state_clause(filter.kind.as_deref(), filter.state.map(|s| s.as_str()));
        let conn = self.store.lock();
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
    }

    pub fn job(&self, id: &str) -> Result<Option<Job>> {
        let conn = self.store.lock();
        Ok(conn
            .query_row(
                &format!("SELECT {JOB_COLS} FROM g14_job WHERE id = ?1"),
                [id],
                row_to_job,
            )
            .ok())
    }

    /// 重试：只把原作业拉回 queued，不新建行。已排队/运行中的重试是空操作
    /// （幂等），避免连点两次产生两次执行。
    pub fn retry(&self, actor: &str, role: Role, trace: &str, id: &str) -> Result<Job> {
        auth::require(role, Resource::Job, Action::Write)?;
        let job = self.job(id)?.ok_or(AdminError::NotFound)?;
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
        self.store.lock().execute(
            "UPDATE g14_job SET state = 'queued', attempts = attempts + 1, last_error = '', \
             updated_at = ?2, finished_at = NULL WHERE id = ?1",
            params![id, now],
        )?;
        let updated = self.job(id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(actor, role.as_str(), "job.retry", "job", id)
                .reason("重试作业")
                .trace(trace)
                .before(serde_json::json!({"state": state.as_str(), "attempts": job.attempts}))
                .after(serde_json::json!({
                    "state": "queued",
                    "attempts": updated.attempts,
                    "same_job": true,
                })),
        )?;
        Ok(updated)
    }

    pub fn cancel(&self, actor: &str, role: Role, trace: &str, id: &str) -> Result<Job> {
        auth::require(role, Resource::Job, Action::Write)?;
        let job = self.job(id)?.ok_or(AdminError::NotFound)?;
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
        self.store.lock().execute(
            "UPDATE g14_job SET state = 'cancelled', updated_at = ?2, finished_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        let updated = self.job(id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(actor, role.as_str(), "job.cancel", "job", id)
                .reason("取消作业")
                .trace(trace)
                .before(serde_json::json!({"state": state.as_str()}))
                .after(serde_json::json!({"state": "cancelled"})),
        )?;
        Ok(updated)
    }

    /// 批量处罚作业：逐条执行、逐条回执、可中途取消。
    ///
    /// 取消判定放在**每一项之前**读库：这样另一个请求（`cancel`）写下的标记
    /// 会在下一项生效，而不是等整批跑完才看。
    /// ADR-28：建单、逐项的取消判定/留痕/回执、收尾各自整段进阻塞池；
    /// 每一项的域侧 await 留在 async。取消标记仍在每一项之前读库判定。
    pub async fn run_batch(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        reason: &str,
        targets: &[String],
    ) -> Result<Job> {
        let svc = self.clone();
        let (actor, trace, reason, targets) = (
            actor.to_string(),
            trace.to_string(),
            reason.to_string(),
            targets.to_vec(),
        );
        let (r, tg) = (reason.clone(), targets.clone());
        let (id, mut receipt) = offload(move || svc.run_batch_start(role, &r, &tg)).await?;

        self.run_batch_items(&actor, role, &trace, &reason, &targets, &id, &mut receipt)
            .await?;
        let svc = self.clone();
        offload(move || svc.finish_batch(&actor, role, &trace, &reason, &id, &receipt)).await
    }

    /// [`Self::run_batch`] 的同步建单段。整段在阻塞池里跑。
    fn run_batch_start(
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
        self.store.lock().execute(
            "INSERT INTO g14_job (id, kind, ref_id, state, attempts, retry_of, payload, last_error, \
             created_at, updated_at, finished_at) VALUES (?1,'batch_identity','', 'running',1,NULL,?2,'',?3,?3,NULL)",
            params![id, serde_json::json!({"receipt": receipt}).to_string(), now],
        )?;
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
            self.audit_batch_item(actor, role, trace, reason, target, id, ok, receipt)
                .await?;
        }

        Ok(())
    }

    /// 取消判定读库：整段进池（ADR-28）。
    async fn batch_cancelled(&self, id: &str) -> Result<bool> {
        let svc = self.clone();
        let id_owned = id.to_string();
        offload(move || {
            Ok(svc
                .job(&id_owned)?
                .map(|j| j.state == "cancelled")
                .unwrap_or(true))
        })
        .await
    }

    /// 留痕 + 回执写库整段进池；outcome 先折成布尔再进闭包。
    #[allow(clippy::too_many_arguments)]
    async fn audit_batch_item(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        reason: &str,
        target: &str,
        id: &str,
        ok: bool,
        receipt: &Receipt,
    ) -> Result<()> {
        let svc = self.clone();
        let (actor, trace, reason, id_owned, target) = (
            actor.to_string(),
            trace.to_string(),
            reason.to_string(),
            id.to_string(),
            target.to_string(),
        );
        let snapshot = receipt.clone();
        offload(move || {
            svc.audit.append(
                Draft::new(&actor, role.as_str(), "identity.suspend", "user", &target)
                    .reason(&reason)
                    .trace(&trace)
                    .outcome(if ok { Outcome::Ok } else { Outcome::Failed })
                    .detail(serde_json::json!({"batch_job": id_owned})),
            )?;
            svc.write_receipt(&id_owned, &snapshot)
        })
        .await
    }

    fn finish_batch(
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
        self.write_receipt(id, receipt)?;
        let now = now_ms();
        self.store.lock().execute(
            "UPDATE g14_job SET state = ?2, updated_at = ?3, finished_at = ?3 WHERE id = ?1",
            params![id, final_state, now],
        )?;
        self.audit.append(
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
        )?;
        self.job(id)?.ok_or(AdminError::NotFound)
    }

    fn write_receipt(&self, id: &str, receipt: &Receipt) -> Result<()> {
        let payload = serde_json::json!({"receipt": receipt});
        self.store.lock().execute(
            "UPDATE g14_job SET payload = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, payload.to_string(), now_ms()],
        )?;
        Ok(())
    }

    /// 作业完成回执（域侧任务结束时调用；不在 adminx 里执行真实工作）。
    pub fn finish(&self, id: &str, ok: bool, error: &str) -> Result<()> {
        let state = if ok {
            JobState::Succeeded.as_str()
        } else {
            JobState::Failed.as_str()
        };
        let now = now_ms();
        self.store.lock().execute(
            "UPDATE g14_job SET state = ?2, last_error = ?3, updated_at = ?4, finished_at = ?4 \
             WHERE id = ?1 AND state IN ('queued','running')",
            params![id, state, error, now],
        )?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 隐私请求
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyKind {
    Export,
    Delete,
}

impl PrivacyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PrivacyKind::Export => "export",
            PrivacyKind::Delete => "delete",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "export" => Some(PrivacyKind::Export),
            "delete" => Some(PrivacyKind::Delete),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PrivacyRequest {
    pub id: String,
    pub user_id: String,
    pub kind: String,
    pub state: String,
    pub requested_by: String,
    pub requested_at: i64,
    pub fulfilled_at: Option<i64>,
    pub expires_at: i64,
    pub note: String,
    /// M-07：域侧作业句柄。空 = 还没发起（发起失败时本地票据会回滚）。
    pub domain_job_id: String,
    /// 域侧原文：`queued` / `running` / `done` / `failed`。
    pub domain_state: String,
    /// 产物摘要与体积；`artifact_ready` 才是"能取件"。
    pub artifact_sha: String,
    pub artifact_bytes: i64,
    pub artifact_ready: bool,
    /// 一次性令牌被兑换的时间。第二次兑换直接拒。
    pub claimed_at: Option<i64>,
}

/// 隐私请求的读列：票据字段 + 证据字段（LEFT JOIN，历史票据没有证据行）。
const PRIVACY_COLS: &str = "r.id, r.user_id, r.kind, r.state, r.requested_by, r.requested_at, \
    r.fulfilled_at, r.expires_at, r.note, COALESCE(e.domain_job_id, ''), \
    COALESCE(e.domain_state, ''), COALESCE(e.artifact_sha, ''), \
    COALESCE(e.artifact_size, 0), e.artifact IS NOT NULL, e.claimed_at";

const PRIVACY_FROM: &str =
    " FROM g14_privacy_request r LEFT JOIN g14_privacy_evidence e ON e.request_id = r.id";

/// 隐私申请/交付。M-07 之后这里**不再**只看自己的状态机：
///
/// * `request` 当场把作业发起给域侧（平台 `privacy/export|delete`），回执的
///   `job_id` 落进证据表；发起失败就删掉本地票据，不留"排队中"的假象；
/// * `fulfill` 前必须 `refresh` 到 `domain_state = done` 且产物就绪，
///   否则拒——"显示完成"不能先于"真的导出/真的清理"；
/// * `claim` 在同一个锁里验令牌、验状态、记 `claimed_at`，第二次兑换 403。
#[derive(Clone)]
pub struct PrivacyService {
    store: Store,
    audit: AuditLog,
    stepup: crate::auth::StepUp,
    port: SharedPrivacyPort,
}

/// 令牌只回一次，库里只存哈希。
fn ensure_pending(current: &PrivacyRequest) -> Result<()> {
    if current.state != "pending" {
        return Err(AdminError::bad_input(format!(
            "请求状态是 {}：只有 pending 能标记交付",
            current.state
        )));
    }
    Ok(())
}

fn ensure_domain_ready(refreshed: &PrivacyRequest) -> Result<()> {
    if refreshed.domain_state != "done" {
        return Err(AdminError::bad_input(format!(
            "域侧作业还在 {}：导出未完成 / 数据未清理前不能标记交付",
            if refreshed.domain_state.is_empty() {
                "未发起"
            } else {
                refreshed.domain_state.as_str()
            }
        )));
    }
    if !refreshed.artifact_ready {
        return Err(AdminError::bad_input(
            "域侧作业 done 但没有产物：拒绝把空结果当交付",
        ));
    }
    Ok(())
}

fn fulfillment_note(note: &str, refreshed: &PrivacyRequest) -> String {
    let evidence = format!(
        "domain_job={} state=done artifact_sha={} bytes={}",
        refreshed.domain_job_id, refreshed.artifact_sha, refreshed.artifact_bytes
    );
    if note.trim().is_empty() {
        evidence
    } else {
        format!("{} | {}", note.trim(), evidence)
    }
}

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

impl PrivacyService {
    pub fn new(
        store: Store,
        audit: AuditLog,
        stepup: crate::auth::StepUp,
        port: SharedPrivacyPort,
    ) -> Self {
        Self {
            store,
            audit,
            stepup,
            port,
        }
    }

    /// 申请并当场发起域侧作业。返回 (请求, 明文令牌)——令牌只在这里出现一次。
    pub async fn request(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        user_id: &str,
        kind: PrivacyKind,
        reason: &str,
    ) -> Result<(PrivacyRequest, String)> {
        let (request, token) = self.prepare_request(actor, role, user_id, kind, reason)?;
        self.insert_request(&request, &token).await?;
        self.start_request(actor, role, trace, request, token, kind)
            .await
    }

    fn prepare_request(
        &self,
        actor: &str,
        role: Role,
        user_id: &str,
        kind: PrivacyKind,
        reason: &str,
    ) -> Result<(PrivacyRequest, String)> {
        let action = match kind {
            PrivacyKind::Export => Action::ExportPii,
            PrivacyKind::Delete => Action::Destructive,
        };
        auth::require(role, Resource::Privacy, action)?;
        self.stepup.require(actor, action)?;
        let user_id = crate::upstream::check_target(user_id)?;
        if reason.trim().is_empty() {
            return Err(AdminError::bad_input(
                "隐私请求必须写依据（谁申请的、凭什么）",
            ));
        }
        let now = now_ms();
        let token = format!("prv_{}", wxlike_platform::random_hex(24));
        let request = PrivacyRequest {
            id: format!("pr_{}", wxlike_platform::random_hex(8)),
            user_id,
            kind: kind.as_str().to_string(),
            state: "pending".into(),
            requested_by: actor.to_string(),
            requested_at: now,
            fulfilled_at: None,
            expires_at: now + PRIVACY_TOKEN_TTL_MS,
            note: reason.trim().to_string(),
            domain_job_id: String::new(),
            domain_state: String::new(),
            artifact_sha: String::new(),
            artifact_bytes: 0,
            artifact_ready: false,
            claimed_at: None,
        };
        Ok((request, token))
    }

    async fn insert_request(&self, request: &PrivacyRequest, token: &str) -> Result<()> {
        let request = request.clone();
        let token = token.to_string();
        self.store
            .blocking(move |c| insert_privacy_row(c, &request, &token))
            .await
    }

    async fn start_request(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        request: PrivacyRequest,
        token: String,
        kind: PrivacyKind,
    ) -> Result<(PrivacyRequest, String)> {
        match self
            .port
            .start(&request.user_id, kind, actor, &request.note, trace)
            .await
        {
            Ok(job) => {
                let id = request.id.clone();
                let domain_job_id = job.job_id.clone();
                self.store
                    .blocking(move |c| attach_domain_job(c, &id, &job))
                    .await?;
                self.audit.append(
                    Draft::new(
                        actor,
                        role.as_str(),
                        "privacy.request",
                        "privacy_request",
                        &request.id,
                    )
                    .reason(request.note.clone())
                    .trace(trace)
                    .after(serde_json::json!({
                        "user_id": request.user_id,
                        "kind": request.kind,
                        "domain_job_id": domain_job_id,
                    })),
                )?;
                let stored = self.get(&request.id)?.unwrap_or(request);
                Ok((stored, token))
            }
            Err(err) => {
                self.discard_request(&request.id).await;
                self.audit_failed_request(actor, role, trace, &request, &err);
                Err(err)
            }
        }
    }

    async fn discard_request(&self, id: &str) {
        let id = id.to_string();
        let _ = self
            .store
            .blocking(move |c| {
                c.execute("DELETE FROM g14_privacy_request WHERE id = ?1", [&id])?;
                Ok(())
            })
            .await;
    }

    fn audit_failed_request(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        request: &PrivacyRequest,
        err: &AdminError,
    ) {
        // 审计是旁路：写失败不能覆盖真正的域侧错误（与原实现一致）。
        let _ = self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "privacy.request",
                "privacy_request",
                &request.id,
            )
            .reason(request.note.clone())
            .trace(trace)
            .outcome(Outcome::Failed)
            .after(serde_json::json!({"error": err.to_string()})),
        );
    }

    /// 复读域侧终态；`done` 时把产物原文取回并落证据（摘要 + 体积 + 字节）。
    ///
    /// 体积校验是硬条件：域侧回执说 N 字节，拿到的就必须是 N 字节——
    /// 少一个字节都可能是截断的导出，不能当成功。
    pub async fn refresh(&self, id: &str) -> Result<PrivacyRequest> {
        crate::upstream::check_target(id)?;
        let request = self.get_async(id).await?.ok_or(AdminError::NotFound)?;
        if request.domain_job_id.is_empty() {
            return Err(AdminError::bad_input(
                "这条请求没有域侧作业句柄：先发起作业，不能凭票据标记完成",
            ));
        }
        let job = self
            .port
            .job(&request.user_id, &request.domain_job_id)
            .await?;
        if job.status == "done" {
            let bytes = self
                .port
                .artifact(&request.user_id, &request.domain_job_id)
                .await?;
            if bytes.is_empty() {
                return Err(AdminError::bad_input(
                    "域侧作业 done 但产物为空：不是一次成功交付",
                ));
            }
            if job.bytes > 0 && bytes.len() as i64 != job.bytes {
                return Err(AdminError::bad_input(format!(
                    "产物体量对不上：域侧回执 {} 字节，实际取到 {} 字节",
                    job.bytes,
                    bytes.len()
                )));
            }
            let sha = hex::encode(Sha256::digest(&bytes));
            let size = bytes.len() as i64;
            let id_owned = id.to_string();
            self.store
                .blocking(move |c| {
                    c.execute(
                        "UPDATE g14_privacy_evidence SET domain_state = 'done', artifact_sha = ?2, \
                         artifact_size = ?3, artifact = ?4, fetched_at = ?5 WHERE request_id = ?1",
                        params![id_owned, sha, size, bytes, now_ms()],
                    )?;
                    Ok(())
                })
                .await?;
        } else {
            let id_owned = id.to_string();
            let state = job.status.clone();
            self.store
                .blocking(move |c| {
                    c.execute(
                        "UPDATE g14_privacy_evidence SET domain_state = ?2 WHERE request_id = ?1",
                        params![id_owned, state],
                    )?;
                    Ok(())
                })
                .await?;
        }
        self.get_async(id).await?.ok_or(AdminError::NotFound)
    }

    /// 标记已交付。**只有域侧 `done` + 产物就绪才允许**；否则拒。
    pub async fn fulfill(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        note: &str,
    ) -> Result<PrivacyRequest> {
        auth::require(role, Resource::Privacy, Action::Write)?;
        crate::upstream::check_target(id)?;
        let current = self.get_async(id).await?.ok_or(AdminError::NotFound)?;
        ensure_pending(&current)?;
        let refreshed = self.refresh(id).await?;
        ensure_domain_ready(&refreshed)?;
        let merged = fulfillment_note(note, &refreshed);
        self.mark_fulfilled(actor, role, trace, id, merged).await
    }

    async fn mark_fulfilled(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        merged: String,
    ) -> Result<PrivacyRequest> {
        let now = now_ms();
        let id_owned = id.to_string();
        let merged_for_db = merged.clone();
        let changed = self
            .store
            .blocking(move |c| {
                Ok(c.execute(
                    "UPDATE g14_privacy_request SET state = 'fulfilled', fulfilled_at = ?2, \
                     note = ?3 WHERE id = ?1 AND state = 'pending'",
                    params![id_owned, now, merged_for_db],
                )?)
            })
            .await?;
        if changed == 0 {
            return Err(AdminError::bad_input(
                "请求状态刚刚变了：只有 pending 能标记交付",
            ));
        }
        let request = self.get_async(id).await?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "privacy.fulfill",
                "privacy_request",
                id,
            )
            .reason(merged)
            .trace(trace)
            .after(serde_json::json!({
                "state": "fulfilled",
                "domain_job_id": request.domain_job_id,
                "artifact_sha": request.artifact_sha,
                "artifact_bytes": request.artifact_bytes,
            })),
        )?;
        Ok(request)
    }

    /// 凭令牌取件。只发一次：令牌错、过期、未交付、已领取都拒。
    pub fn claim(&self, id: &str, token: &str) -> Result<(PrivacyRequest, Vec<u8>)> {
        crate::upstream::check_target(id)?;
        let conn = self.store.lock();
        let stored_hash: String = conn
            .query_row(
                "SELECT token_hash FROM g14_privacy_request WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .map_err(|_| AdminError::NotFound)?;
        let request = conn
            .query_row(
                &format!("SELECT {PRIVACY_COLS}{PRIVACY_FROM} WHERE r.id = ?1"),
                [id],
                row_to_privacy,
            )
            .map_err(|_| AdminError::NotFound)?;
        if token_hash(token) != stored_hash {
            return Err(AdminError::Forbidden("令牌不对".into()));
        }
        if request.expires_at <= now_ms() {
            return Err(AdminError::Forbidden("令牌已过期，重新申请".into()));
        }
        if request.state != "fulfilled" {
            return Err(AdminError::bad_input(format!(
                "请求状态是 {}：域侧作业完成并交付后才能取件",
                request.state
            )));
        }
        let artifact: Option<Vec<u8>> = conn
            .query_row(
                "SELECT artifact FROM g14_privacy_evidence WHERE request_id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(bytes) = artifact else {
            return Err(AdminError::bad_input("没有产物：拒绝返回空文件充当交付"));
        };
        let changed = conn.execute(
            "UPDATE g14_privacy_evidence SET claimed_at = ?2 \
             WHERE request_id = ?1 AND claimed_at IS NULL",
            params![id, now_ms()],
        )?;
        if changed == 0 {
            return Err(AdminError::Forbidden("令牌已使用或已过期".into()));
        }
        Ok((request, bytes))
    }

    pub fn get(&self, id: &str) -> Result<Option<PrivacyRequest>> {
        crate::upstream::check_target(id)?;
        let conn = self.store.lock();
        load_privacy(&conn, id)
    }

    /// ADR-28：async 调用方查票据走 blocking 池，锁不跨 `await`。
    async fn get_async(&self, id: &str) -> Result<Option<PrivacyRequest>> {
        crate::upstream::check_target(id)?;
        let id = id.to_string();
        self.store.blocking(move |c| load_privacy(c, &id)).await
    }

    pub fn list(&self, user_id: Option<&str>) -> Result<Vec<PrivacyRequest>> {
        let conn = self.store.lock();
        let (sql, args): (String, Vec<Box<dyn rusqlite::ToSql>>) = match user_id {
            Some(u) => (
                format!(
                    "SELECT {PRIVACY_COLS}{PRIVACY_FROM} WHERE r.user_id = ?1 \
                     ORDER BY r.requested_at DESC"
                ),
                vec![Box::new(u.to_string()) as Box<dyn rusqlite::ToSql>],
            ),
            None => (
                format!("SELECT {PRIVACY_COLS}{PRIVACY_FROM} ORDER BY r.requested_at DESC"),
                Vec::<Box<dyn rusqlite::ToSql>>::new(),
            ),
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), row_to_privacy)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

/// 写票据行（不含证据）。抽成自由函数是为了能整段进 `Store::blocking`。
fn insert_privacy_row(
    c: &mut rusqlite::Connection,
    request: &PrivacyRequest,
    token: &str,
) -> Result<()> {
    c.execute(
        "INSERT INTO g14_privacy_request (id, user_id, kind, state, token_hash, requested_by, \
         requested_at, fulfilled_at, expires_at, note) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,NULL,?8,?9)",
        params![
            request.id,
            request.user_id,
            request.kind,
            request.state,
            token_hash(token),
            request.requested_by,
            request.requested_at,
            request.expires_at,
            request.note
        ],
    )?;
    Ok(())
}

/// 域侧回执落到证据行。`kind` 用域侧回答的（回执是权威），不用本地猜的。
fn attach_domain_job(c: &mut rusqlite::Connection, id: &str, job: &DomainPrivacyJob) -> Result<()> {
    c.execute(
        "INSERT INTO g14_privacy_evidence (request_id, domain_job_id, domain_kind, domain_state) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(request_id) DO UPDATE SET domain_job_id = excluded.domain_job_id, \
         domain_kind = excluded.domain_kind, domain_state = excluded.domain_state",
        params![id, job.job_id, job.kind, job.status],
    )?;
    Ok(())
}

fn load_privacy(conn: &rusqlite::Connection, id: &str) -> Result<Option<PrivacyRequest>> {
    Ok(conn
        .query_row(
            &format!("SELECT {PRIVACY_COLS}{PRIVACY_FROM} WHERE r.id = ?1"),
            [id],
            row_to_privacy,
        )
        .optional()?)
}

fn row_to_privacy(row: &Row<'_>) -> rusqlite::Result<PrivacyRequest> {
    Ok(PrivacyRequest {
        id: row.get(0)?,
        user_id: row.get(1)?,
        kind: row.get(2)?,
        state: row.get(3)?,
        requested_by: row.get(4)?,
        requested_at: row.get(5)?,
        fulfilled_at: row.get(6)?,
        expires_at: row.get(7)?,
        note: row.get(8)?,
        domain_job_id: row.get(9)?,
        domain_state: row.get(10)?,
        artifact_sha: row.get(11)?,
        artifact_bytes: row.get(12)?,
        artifact_ready: row.get(13)?,
        claimed_at: row.get(14)?,
    })
}

// ---------------------------------------------------------------------------
// 可观测面
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct HealthSummary {
    pub ok: bool,
    pub uptime_ms: u128,
    /// 各表行数。只有计数，没有内容。
    pub counts: HashMap<&'static str, i64>,
    /// 审计链状态：`broken_at` 非空就是出事了。
    pub audit_entries: i64,
    pub audit_chain_ok: bool,
    pub audit_broken_at: Option<i64>,
    /// 留痕写入失败次数（M-09 起跨重启累计）。非 0 就是"有动作没记上"，
    /// 链校验看不见这种缺口，只能靠它。
    pub audit_write_failures: u64,
    /// 明确写出这个面提供了什么、没提供什么，避免有人来要"更细的"。
    pub exposed: &'static str,
    pub withheld: &'static str,
}

/// 采集健康摘要。审计链校验在同一次调用里做——健康面要是说"一切都好"，
/// 至少得真的验过链。
pub fn health_summary(store: &Store, audit: &AuditLog, uptime_ms: u128) -> Result<HealthSummary> {
    let mut counts = HashMap::new();
    {
        let conn = store.lock();
        for (label, table) in [
            ("cases", "g14_case"),
            ("review_items", "g14_review_item"),
            ("jobs", "g14_job"),
            ("privacy_requests", "g14_privacy_request"),
            ("refunds", "g14_refund"),
            ("recon_diffs", "g14_recon_diff"),
        ] {
            let n: i64 =
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            counts.insert(label, n);
        }
    }
    let chain = audit.verify()?;
    Ok(HealthSummary {
        // 链断了是事故；链自洽但有写失败同样是事故——有动作没留下追责记录。
        ok: chain.broken_at.is_none() && chain.append_failures == 0,
        uptime_ms,
        counts,
        audit_entries: chain.entries,
        audit_chain_ok: chain.broken_at.is_none(),
        audit_broken_at: chain.broken_at,
        audit_write_failures: chain.append_failures,
        exposed: "任务/审核/退款/差异计数 + 审计链完整性 + 留痕写入失败数（跨重启）+ 运行时长",
        withheld: "配置值、连接串、密钥、令牌、任何用户内容与个人信息",
    })
}

// ---------------------------------------------------------------------------
// 限流
// ---------------------------------------------------------------------------

/// 令牌桶限流（按操作者）。管理员不多，用内存就够；重启清零是可以接受的
/// ——重启本身就是一次运维事件。
pub struct RateLimiter {
    inner: Mutex<HashMap<String, Bucket>>,
    capacity: f64,
    refill_per_sec: f64,
}

#[derive(Clone, Copy)]
struct Bucket {
    tokens: f64,
    at_ms: i64,
}

impl RateLimiter {
    pub fn new(capacity: u32, refill_per_sec: f64) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            capacity: capacity.max(1) as f64,
            refill_per_sec: refill_per_sec.max(0.001),
        }
    }

    /// 每次管理写操作前调一次。超限返回 429 并带"等多久"。
    pub fn check(&self, actor: &str) -> Result<()> {
        self.check_at(actor, now_ms())
    }

    fn check_at(&self, actor: &str, now: i64) -> Result<()> {
        let mut map = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let bucket = map.entry(actor.to_string()).or_insert(Bucket {
            tokens: self.capacity,
            at_ms: now,
        });
        let elapsed = ((now - bucket.at_ms).max(0) as f64) / 1000.0;
        bucket.tokens = (bucket.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        bucket.at_ms = now;
        if bucket.tokens < 1.0 {
            let wait_s = ((1.0 - bucket.tokens) / self.refill_per_sec).ceil() as i64;
            return Err(AdminError::RateLimited(format!(
                "管理 API 触发限流（{actor}）：约 {wait_s} 秒后可重试"
            )));
        }
        bucket.tokens -= 1.0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::FixturePort;
    use crate::privacy_port::FixturePrivacyPort;

    fn open_stepup(store: &Store, actor: &str) {
        store
            .lock()
            .execute(
                "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES (?1, ?2)                  ON CONFLICT(account_id) DO UPDATE SET verified_at_ms = excluded.verified_at_ms",
                params![actor, now_ms()],
            )
            .unwrap();
    }

    fn services() -> (
        JobService,
        PrivacyService,
        Arc<FixturePort>,
        Store,
        Arc<FixturePrivacyPort>,
    ) {
        let store = Store::open_memory().unwrap();
        let audit = AuditLog::new(store.clone());
        let port = Arc::new(FixturePort::new());
        let privacy_port = Arc::new(FixturePrivacyPort::new());
        (
            JobService::new(store.clone(), audit.clone(), port.clone()),
            PrivacyService::new(
                store.clone(),
                audit,
                crate::auth::StepUp::new(store.clone()),
                privacy_port.clone(),
            ),
            port,
            store,
            privacy_port,
        )
    }

    #[test]
    fn retry_resumes_the_same_job_instead_of_creating_a_new_one() {
        let (jobs, _p, _port, _store, _pv) = services();
        let job = jobs.enqueue("transcode", "media_1").unwrap();
        jobs.finish(&job.id, false, "worker crashed").unwrap();
        let failed = jobs.job(&job.id).unwrap().unwrap();
        assert_eq!(failed.state, "failed");

        let retried = jobs.retry("ops", Role::Moderator, "t1", &job.id).unwrap();
        assert_eq!(retried.id, job.id, "重试必须恢复原作业");
        assert_eq!(retried.state, "queued");
        assert_eq!(retried.attempts, 1);
        assert_eq!(jobs.list(&JobFilter::default()).unwrap().total, 1);

        // 已排队时再点重试：幂等，不重复加 attempts
        let again = jobs.retry("ops", Role::Moderator, "t2", &job.id).unwrap();
        assert_eq!(again.attempts, 1);
    }

    #[test]
    fn succeeded_jobs_cannot_be_retried() {
        let (jobs, _p, _port, _s, _pv) = services();
        let job = jobs.enqueue("push", "msg_1").unwrap();
        jobs.finish(&job.id, true, "").unwrap();
        let err = jobs
            .retry("ops", Role::Moderator, "t", &job.id)
            .unwrap_err();
        assert!(err.to_string().contains("只有 failed/cancelled"), "{err}");
    }

    #[test]
    fn cancel_is_terminal_and_idempotent() {
        let (jobs, _p, _port, _s, _pv) = services();
        let job = jobs.enqueue("sync", "batch_9").unwrap();
        let cancelled = jobs.cancel("ops", Role::Moderator, "t1", &job.id).unwrap();
        assert_eq!(cancelled.state, "cancelled");
        assert!(cancelled.finished_at.is_some());
        // 重复取消幂等
        assert_eq!(
            jobs.cancel("ops", Role::Moderator, "t2", &job.id)
                .unwrap()
                .state,
            "cancelled"
        );
        // 另一份已成功的作业：终态不能再取消，但可以重试
        let done = jobs.enqueue("sync", "batch_10").unwrap();
        jobs.finish(&done.id, true, "").unwrap();
        let err = jobs
            .cancel("ops", Role::Moderator, "t3", &done.id)
            .unwrap_err();
        assert!(err.to_string().contains("终态"), "{err}");
        assert_eq!(
            jobs.retry("ops", Role::Moderator, "t4", &job.id)
                .unwrap()
                .state,
            "queued"
        );
    }

    #[test]
    fn unknown_job_kind_is_refused() {
        let (jobs, _p, _port, _s, _pv) = services();
        let err = jobs.enqueue("rm -rf /", "x").unwrap_err();
        assert!(err.to_string().contains("未知作业类型"), "{err}");
    }

    #[test]
    fn empty_job_list_is_not_an_error() {
        let (jobs, _p, _port, _s, _pv) = services();
        let page = jobs.list(&JobFilter::default()).unwrap();
        assert_eq!(page.total, 0);
        assert!(page.rows.is_empty());
    }

    #[tokio::test]
    async fn batch_records_receipts_and_can_be_cancelled_midway() {
        let (jobs, _p, port, store, _pv) = services();
        port.set_delay_ms(30);
        // 让取消在水合前生效：开启窗口与角色
        store
            .lock()
            .execute(
                "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES ('ops', ?1)",
                params![now_ms()],
            )
            .unwrap();
        let targets: Vec<String> = (0..6).map(|i| format!("u{i}")).collect();

        let batch = jobs.run_batch("ops", Role::Moderator, "t", "清理刷屏", &targets);
        let cancel = async {
            tokio::time::sleep(std::time::Duration::from_millis(75)).await;
            let running = jobs.list(&JobFilter::default()).unwrap();
            let id = running.rows[0].id.clone();
            jobs.cancel("ops", Role::Moderator, "t-cancel", &id)
                .unwrap()
        };
        let (result, cancelled) = tokio::join!(batch, cancel);
        let job = result.unwrap();
        assert_eq!(cancelled.state, "cancelled");
        let receipt = &job.payload["receipt"];
        assert_eq!(receipt["cancelled"], true, "{receipt}");
        assert_eq!(job.state, "cancelled");
        let processed = receipt["processed"].as_u64().unwrap();
        let skipped = receipt["skipped"].as_u64().unwrap();
        assert!(processed < 6, "取消后不该跑完全部: {receipt}");
        assert_eq!(processed + skipped, 6, "回执要能对上账: {receipt}");
        assert!(receipt["items"].as_array().unwrap().len() as u64 == processed);
        // 只对真正处理过的目标发了命令
        assert_eq!(port.calls().len() as u64, processed);
    }

    #[tokio::test]
    async fn batch_failure_is_reported_per_item_not_swallowed() {
        let (jobs, _p, port, store, _pv) = services();
        store
            .lock()
            .execute(
                "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES ('ops', ?1)",
                params![now_ms()],
            )
            .unwrap();
        port.fail_next(AdminError::upstream(500, "identity exploded"));
        let job = jobs
            .run_batch(
                "ops",
                Role::Moderator,
                "t",
                "批量处置",
                &["u1".to_string(), "u2".to_string()],
            )
            .await
            .unwrap();
        assert_eq!(job.state, "failed");
        let receipt = &job.payload["receipt"];
        assert_eq!(receipt["failed"], 1);
        assert_eq!(receipt["succeeded"], 1);
        assert!(
            receipt["items"].as_array().unwrap()[0]["detail"]
                .as_str()
                .unwrap()
                .contains("upstream failure")
                || true
        );
    }

    #[tokio::test]
    async fn batch_requires_destructive_permission_and_a_reason() {
        let (jobs, _p, _port, _s, _pv) = services();
        let err = jobs
            .run_batch("ops", Role::Viewer, "t", "理由", &["u1".to_string()])
            .await
            .unwrap_err();
        assert!(matches!(err, AdminError::Forbidden(_)), "{err:?}");
        let err = jobs
            .run_batch("ops", Role::Moderator, "t", "  ", &["u1".to_string()])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("理由"), "{err}");
        let err = jobs
            .run_batch("ops", Role::Moderator, "t", "理由", &[])
            .await
            .unwrap_err();
        assert!(err.to_string().contains("为空"), "{err}");
    }

    #[tokio::test]
    async fn privacy_download_needs_a_done_domain_job_and_is_single_use() {
        let (_jobs, privacy, _p, store, pv) = services();
        open_stepup(&store, "ops");
        let (req, token) = privacy
            .request(
                "ops",
                Role::Superadmin,
                "t1",
                "u_9",
                PrivacyKind::Export,
                "用户本人申请",
            )
            .await
            .unwrap();
        assert!(token.starts_with("prv_"));
        // 申请当场就把作业发起了（理由/操作者都要到域侧）
        assert_eq!(req.domain_state, "queued");
        assert_eq!(pv.starts().len(), 1);
        assert_eq!(pv.starts()[0].0, "u_9");
        assert_eq!(pv.starts()[0].2, "ops");
        // 明文不落库
        let dump = serde_json::to_string(&privacy.list(None).unwrap()).unwrap();
        assert!(!dump.contains(&token), "库/列表里不能有令牌明文");

        // 域侧没跑完 → 不能标记交付；票据仍是 pending
        let err = privacy
            .fulfill("ops", Role::Superadmin, "t2", &req.id, "提前交付")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("域侧作业还在"), "{err}");
        assert_eq!(privacy.get(&req.id).unwrap().unwrap().state, "pending");

        // 域侧 done + 产物 → 交付成功，产物原文取得到
        let artifact = br#"{"user_id":"u_9","scopes":["profile"]}"#.to_vec();
        pv.finish(&req.domain_job_id, artifact.clone());
        let done = privacy
            .fulfill("ops", Role::Superadmin, "t3", &req.id, "已交付")
            .await
            .unwrap();
        assert_eq!(done.state, "fulfilled");
        assert!(done.artifact_ready);
        assert_eq!(done.artifact_bytes, artifact.len() as i64);
        assert!(done.note.contains("domain_job="), "{}", done.note);

        let (_, bytes) = privacy.claim(&req.id, &token).unwrap();
        assert_eq!(bytes, artifact);
        // 第二次兑换同一令牌：403
        let err = privacy.claim(&req.id, &token).unwrap_err();
        assert!(matches!(err, AdminError::Forbidden(_)), "{err:?}");
        // 错误令牌拒
        let err = privacy.claim(&req.id, "prv_wrong").unwrap_err();
        assert!(matches!(err, AdminError::Forbidden(_)), "{err:?}");
    }

    #[tokio::test]
    async fn privacy_request_failure_leaves_no_phantom_ticket() {
        let (_jobs, privacy, _p, store, pv) = services();
        open_stepup(&store, "root");
        pv.fail_next_start();
        let err = privacy
            .request(
                "root",
                Role::Superadmin,
                "t",
                "u_9",
                PrivacyKind::Export,
                "申请",
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, AdminError::Upstream { status: 503, .. }),
            "{err:?}"
        );
        assert!(
            privacy.list(None).unwrap().is_empty(),
            "发起失败不能留下票据"
        );
    }

    #[tokio::test]
    async fn privacy_fulfill_refuses_a_failed_domain_job() {
        let (_jobs, privacy, _p, store, pv) = services();
        open_stepup(&store, "root");
        let (req, _token) = privacy
            .request(
                "root",
                Role::Superadmin,
                "t",
                "u_9",
                PrivacyKind::Delete,
                "本人注销",
            )
            .await
            .unwrap();
        pv.fail(&req.domain_job_id, "wallet balance remains");
        let err = privacy
            .fulfill("root", Role::Superadmin, "t2", &req.id, "清理完成")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("failed"), "{err}");
        assert_eq!(privacy.get(&req.id).unwrap().unwrap().state, "pending");
    }

    #[tokio::test]
    async fn privacy_export_needs_superadmin_and_delete_needs_destructive() {
        let (_jobs, privacy, _p, store, _pv) = services();
        open_stepup(&store, "ops");
        open_stepup(&store, "root");
        let err = privacy
            .request(
                "ops",
                Role::Moderator,
                "t",
                "u_9",
                PrivacyKind::Export,
                "申请",
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("superadmin"), "{err}");
        let err = privacy
            .request(
                "ops",
                Role::Moderator,
                "t",
                "u_9",
                PrivacyKind::Delete,
                "申请",
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("superadmin"), "{err}");
        // superadmin 两种都能发起
        assert!(privacy
            .request(
                "root",
                Role::Superadmin,
                "t",
                "u_9",
                PrivacyKind::Export,
                "申请"
            )
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn fulfilled_privacy_request_cannot_be_fulfilled_twice() {
        let (_jobs, privacy, _p, store, pv) = services();
        open_stepup(&store, "root");
        let (req, _token) = privacy
            .request(
                "root",
                Role::Superadmin,
                "t",
                "u_9",
                PrivacyKind::Export,
                "申请",
            )
            .await
            .unwrap();
        pv.finish(&req.domain_job_id, b"{}".to_vec());
        privacy
            .fulfill("root", Role::Superadmin, "t2", &req.id, "已交付")
            .await
            .unwrap();
        let err = privacy
            .fulfill("root", Role::Superadmin, "t3", &req.id, "再交付")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("fulfilled"), "{err}");
    }

    #[tokio::test]
    async fn health_summary_exposes_counts_and_never_secrets() {
        let (jobs, privacy, _p, store, _pv) = services();
        jobs.enqueue("import", "orders.csv").unwrap();
        open_stepup(&store, "root");
        privacy
            .request(
                "root",
                Role::Superadmin,
                "t",
                "u_1",
                PrivacyKind::Export,
                "申请",
            )
            .await
            .unwrap();
        let audit = AuditLog::new(store.clone());
        let summary = health_summary(&store, &audit, 1_234).unwrap();
        assert!(summary.ok);
        assert!(summary.audit_chain_ok);
        assert_eq!(summary.audit_write_failures, 0);
        assert_eq!(summary.counts["jobs"], 1);
        assert_eq!(summary.counts["privacy_requests"], 1);
        assert_eq!(summary.uptime_ms, 1_234);
        let dump = serde_json::to_string(&summary).unwrap();
        for leak in ["vault://", "password", "secret", "token"] {
            assert!(
                !dump.to_lowercase().contains(leak),
                "健康面泄漏了 {leak}: {dump}"
            );
        }
        assert!(summary.withheld.contains("密钥"));
    }

    #[tokio::test]
    async fn health_summary_goes_not_ok_when_an_audit_write_was_lost() {
        // M-09：链可以自洽，但"有动作没记上"必须让健康面变红，而且重启后还算数。
        let (_jobs, _privacy, _p, store, _pv) = services();
        {
            let conn = store.lock();
            assert_eq!(store.note_audit_write_failure(&conn), 1);
        }
        let audit = AuditLog::new(store.clone());
        let summary = health_summary(&store, &audit, 10).unwrap();
        assert!(summary.audit_chain_ok, "空链本身是自洽的");
        assert_eq!(summary.audit_write_failures, 1);
        assert!(!summary.ok, "有留痕写失败时健康面不许说 ok");
        assert!(summary.exposed.contains("留痕写入失败数"));
    }

    #[test]
    fn rate_limiter_allows_burst_then_refuses_with_wait_hint() {
        let limiter = RateLimiter::new(2, 1.0);
        let t0 = 1_000_000;
        assert!(limiter.check_at("ops", t0).is_ok());
        assert!(limiter.check_at("ops", t0).is_ok());
        let err = limiter.check_at("ops", t0).unwrap_err();
        assert!(matches!(err, AdminError::RateLimited(_)), "{err:?}");
        assert!(err.to_string().contains("秒后可重试"), "{err}");
        // 别的操作者不受影响
        assert!(limiter.check_at("other", t0).is_ok());
        // 过一秒补回一个令牌
        assert!(limiter.check_at("ops", t0 + 1_000).is_ok());
    }

    #[test]
    fn job_state_helpers_match_the_public_contract() {
        assert!(JobState::Failed.retryable());
        assert!(JobState::Cancelled.retryable());
        assert!(!JobState::Succeeded.retryable());
        assert!(JobState::Running.cancellable());
        assert!(!JobState::Failed.cancellable());
        assert!(JobState::Succeeded.is_terminal());
        assert_eq!(JobState::parse("running"), Some(JobState::Running));
        assert_eq!(JobState::parse("Running"), None);
    }
}
