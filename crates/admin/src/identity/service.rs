use std::sync::Arc;

use wxlike_sqlstore::params;

use crate::audit::AuditLog;
use crate::auth::StepUp;

use crate::audit::{Draft, Outcome};
use crate::auth::Role;
use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::read::{now_ms, page_limit, Bind, Clause, Paged};
use crate::store::Store;

use super::helpers::{required_reason, resource_for};
use super::model::{
    batch_target_hash, current_view, fingerprint, fingerprint_with_state, row_to_case, CASE_COLS,
};
use super::*;

/// [`IdentityService::danger_prepare`] 的结论：要么只发预览，要么放行执行。
/// 私有类型——它只是"同步前段 → 端口 await → 同步后段"之间的搬运形状。
enum DangerPrep {
    Preview(Preview),
    Execute {
        target: String,
        reason: String,
        cmd: Command,
        /// 确认时服务端复读到的当前状态（已投影）。进审计，证明操作人
        /// 确认的是哪一份状态。
        current: serde_json::Value,
    },
}

/// 一次危险动作的请求。
#[derive(Clone, Debug)]
pub struct DangerRequest {
    pub actor: String,
    pub role: Role,
    pub trace: String,
    pub target: String,
    pub reason: String,
    pub until_ms: Option<i64>,
    /// `None` = 只预览（dry run），`Some` = 真的执行。
    pub confirm: Option<String>,
}

/// 危险动作执行后留痕（`record_danger`）所需的全部字段。
struct RecordDangerInput<'a> {
    req: &'a DangerRequest,
    op: &'a str,
    object_kind: &'a str,
    target: &'a str,
    reason: &'a str,
    confirmed_current: &'a serde_json::Value,
    // 原函数按值接收 outcome 并 move 进 offload 闭包；Result 非 Clone（AdminError
    // 含不可 Clone 的底层错误），无法从借用克隆，故按值拥有、调用点直接 move 进来。
    outcome: Result<Effect>,
}

impl IdentityService {
    pub fn new(store: Store, audit: AuditLog, port: Arc<dyn PlatformPort>, stepup: StepUp) -> Self {
        Self {
            store,
            audit,
            port,
            stepup,
            confirmer: Confirmer::new(),
        }
    }

    pub fn with_confirmer(mut self, confirmer: Confirmer) -> Self {
        self.confirmer = confirmer;
        self
    }

    /// 批量封禁的两阶段准入：角色 → step-up → 预览/消费一次性令牌。
    ///
    /// 单目标 `danger_prepare` 已有同样的门；批量以前只有角色检查，等于
    /// 用一次请求绕过了 step-up 和二次确认。
    pub fn batch_prepare(
        &self,
        actor: &str,
        role: Role,
        reason: &str,
        targets: &[String],
        confirm: Option<&str>,
    ) -> Result<BatchPrep> {
        let reason = required_reason(reason)?;
        if targets.is_empty() {
            return Err(AdminError::bad_input("批量处罚的目标列表为空"));
        }
        let mut normalized: Vec<String> = targets
            .iter()
            .map(|target| crate::target::check_target(target))
            .collect::<Result<Vec<_>>>()?;
        normalized.sort_unstable();
        normalized.dedup();
        if normalized.is_empty() {
            return Err(AdminError::bad_input("批量处罚的目标列表为空"));
        }

        auth::require(role, Resource::Identity, Action::Destructive)?;
        self.stepup.require(actor, Action::Destructive)?;

        let target_hash = batch_target_hash(&normalized);
        let fingerprint_want = fingerprint("batch_suspend", &target_hash, &reason, None);
        let Some(token) = confirm else {
            let confirmation = self
                .confirmer
                .prepare("batch_suspend", &target_hash, &reason, None);
            return Ok(BatchPrep::Preview(BatchPreview {
                action: "batch_suspend".into(),
                reason,
                total: normalized.len(),
                targets: normalized,
                target_hash,
                confirmation,
                next: "确认无误后带 {\"confirm\":\"<token>\"} 重发同一请求".into(),
            }));
        };
        self.confirmer.consume(token, &fingerprint_want)?;
        Ok(BatchPrep::Execute {
            targets: normalized,
            target_hash,
        })
    }

    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    // -- 工单 ---------------------------------------------------------------

    pub fn create_case(&self, actor: &str, role: Role, trace: &str, req: NewCase) -> Result<Case> {
        auth::require(role, Resource::Case, Action::Write)?;
        let reason = required_reason(&req.reason)?;
        if req.kind.trim().is_empty() || req.subject_id.trim().is_empty() {
            return Err(AdminError::bad_input("工单必须有 kind 与 subject_id"));
        }
        let subject_id = crate::target::check_target(&req.subject_id)?;
        if let Some(appeal_of) = &req.appeal_of {
            crate::target::check_target(appeal_of)?;
        }
        let now = now_ms();
        let case = Case {
            id: format!("case_{}", wxlike_platform::random_hex(8)),
            kind: req.kind.trim().to_string(),
            subject_kind: req.subject_kind.trim().to_string(),
            subject_id: subject_id.clone(),
            state: CaseState::Open.as_str().to_string(),
            reporter: req.reporter.trim().to_string(),
            assignee: String::new(),
            reason,
            decision_reason: String::new(),
            appeal_of: req.appeal_of.clone(),
            created_at: now,
            updated_at: now,
        };
        self.store.lock().execute(
            "INSERT INTO g14_case (id, kind, subject_kind, subject_id, state, reporter, assignee, \
             reason, decision_reason, appeal_of, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?7, '', ?8, ?9, ?9)",
            params![
                case.id,
                case.kind,
                case.subject_kind,
                case.subject_id,
                case.state,
                case.reporter,
                case.reason,
                case.appeal_of,
                now
            ],
        )?;
        self.audit.append(
            Draft::new(actor, role.as_str(), "case.create", "case", &case.id)
                .reason(&case.reason)
                .trace(trace)
                .after(serde_json::json!({"kind": case.kind, "state": case.state}))
                .detail(serde_json::json!({"subject_id": case.subject_id})),
        )?;
        Ok(case)
    }

    pub fn cases(&self, filter: &CaseFilter) -> Result<Paged<Case>> {
        let limit = page_limit(filter.limit);
        let offset = filter.offset.unwrap_or(0).max(0);
        let mut clause = Clause::new();
        if let Some(state) = filter.state {
            clause.add(" state = ?", Bind::Text(state.as_str().to_string()));
        }
        if let Some(kind) = &filter.kind {
            clause.add(" kind = ?", Bind::Text(kind.clone()));
        }
        if let Some(subject) = &filter.subject_id {
            clause.add(" subject_id = ?", Bind::Text(subject.clone()));
        }
        let conn = self.store.lock();
        Paged::query(
            &conn,
            &mut clause,
            "g14_case",
            CASE_COLS,
            " ORDER BY updated_at DESC",
            limit,
            offset,
            row_to_case,
        )
    }

    pub fn case(&self, id: &str) -> Result<Option<Case>> {
        crate::target::check_target(id)?;
        let conn = self.store.lock();
        let row = conn
            .query_row(
                &format!("SELECT {CASE_COLS} FROM g14_case WHERE id = ?1"),
                [id],
                row_to_case,
            )
            .ok();
        Ok(row)
    }

    /// 流转。`reason` 必填：处置与驳回都要能复核。
    pub fn transition(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        next: CaseState,
        reason: &str,
        assignee: Option<&str>,
    ) -> Result<Case> {
        let action = match next {
            CaseState::Actioned | CaseState::Rejected => Action::Destructive,
            _ => Action::Write,
        };
        auth::require(role, Resource::Case, action)?;
        let reason = required_reason(reason)?;
        let current = self.case(id)?.ok_or(AdminError::NotFound)?;
        let from = CaseState::parse(&current.state).ok_or_else(|| {
            AdminError::bad_input(format!("库里的工单状态 {:?} 认不出", current.state))
        })?;
        if !from.can_transition_to(next) {
            return Err(AdminError::bad_input(format!(
                "工单 {} 不能从 {} 直接到 {}（合法路径见 identity::CaseState::can_transition_to）",
                id,
                from.as_str(),
                next.as_str()
            )));
        }
        // 状态机先判、步进验证后要：非法流转的结论比"再验一次码"更该先说。
        if action.needs_step_up() {
            self.stepup.require(actor, action)?;
        }
        let now = now_ms();
        let assignee = assignee.map(str::trim).filter(|s| !s.is_empty());
        self.store.lock().execute(
            "UPDATE g14_case SET state = ?2, decision_reason = ?3, updated_at = ?4, \
             assignee = COALESCE(?5, assignee) WHERE id = ?1",
            params![id, next.as_str(), reason, now, assignee],
        )?;
        let updated = self.case(id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(actor, role.as_str(), "case.transition", "case", id)
                .reason(&reason)
                .trace(trace)
                .before(serde_json::json!({"state": from.as_str()}))
                .after(serde_json::json!({"state": next.as_str()})),
        )?;
        Ok(updated)
    }

    // -- 危险动作 -----------------------------------------------------------

    pub async fn suspend(&self, req: DangerRequest) -> Result<Dangerous> {
        let port = self.port.clone();
        self.danger(req, "suspend", "user", move |cmd| async move {
            port.suspend_user(&cmd).await
        })
        .await
    }

    /// 解封也走 Destructive：误封恢复要留痕，但"能解封"不该比"能封"更宽松。
    pub async fn unsuspend(&self, req: DangerRequest) -> Result<Dangerous> {
        let port = self.port.clone();
        self.danger(req, "unsuspend", "user", move |cmd| async move {
            port.unsuspend_user(&cmd).await
        })
        .await
    }

    pub async fn revoke_device(&self, req: DangerRequest) -> Result<Dangerous> {
        let port = self.port.clone();
        self.danger(req, "revoke_device", "device", move |cmd| async move {
            port.revoke_device(&cmd).await
        })
        .await
    }

    pub async fn govern_group(&self, req: DangerRequest, verb: &str) -> Result<Dangerous> {
        let reason = format!("{}（{}）", req.reason.trim(), verb);
        let port = self.port.clone();
        let verb_owned = verb.to_string();
        self.danger(
            DangerRequest { reason, ..req },
            "govern_group",
            "group",
            move |cmd| {
                let verb = verb_owned.clone();
                async move {
                    let cmd = Command {
                        verb: Some(verb),
                        ..cmd
                    };
                    port.govern_group(&cmd).await
                }
            },
        )
        .await
    }

    /// ADR-28：三段式——准入/确认（碰库）进阻塞池，端口 await 留在 async，
    /// 结果留痕（碰库）再进阻塞池。锁与审计哈希链都不跨 await。
    async fn danger<F, Fut>(
        &self,
        req: DangerRequest,
        op: &str,
        object_kind: &str,
        run: F,
    ) -> Result<Dangerous>
    where
        F: FnOnce(Command) -> Fut,
        Fut: std::future::Future<Output = Result<Effect>>,
    {
        let prepared = self.prepare_danger(&req, op, object_kind).await?;
        let (target, reason, cmd, confirmed_current) = match prepared {
            DangerPrep::Preview(preview) => return Ok(Dangerous::Preview(preview)),
            DangerPrep::Execute {
                target,
                reason,
                cmd,
                current,
            } => (target, reason, cmd, current),
        };

        // 执行并留痕。失败也留痕（含上游 5xx / 传输失败）；留痕段整段进池。
        let outcome = run(cmd).await;
        self.record_danger(RecordDangerInput {
            req: &req,
            op,
            object_kind,
            target: &target,
            reason: &reason,
            confirmed_current: &confirmed_current,
            outcome,
        })
        .await
    }

    async fn prepare_danger(
        &self,
        req: &DangerRequest,
        op: &str,
        object_kind: &str,
    ) -> Result<DangerPrep> {
        let target = crate::target::check_target(&req.target)?;
        // 预览与确认都必须先由服务端复读当前状态；客户端 body 里的 current
        // 已不在请求结构里。复读失败就拒绝，不拿陈旧/伪造状态做确认。
        let current = self
            .port
            .current_state(object_kind, &target, &req.actor)
            .await?;
        let svc = self.clone();
        let req = req.clone();
        let (op, kind) = (op.to_string(), object_kind.to_string());
        let (target, current) = (target.clone(), current.clone());
        offload(move || svc.danger_prepare(&req, &op, &kind, &target, &current)).await
    }

    async fn record_danger(&self, input: RecordDangerInput<'_>) -> Result<Dangerous> {
        let RecordDangerInput {
            req,
            op,
            object_kind,
            target,
            reason,
            confirmed_current,
            outcome,
        } = input;
        let svc = self.clone();
        let req = req.clone();
        let (op, kind) = (op.to_string(), object_kind.to_string());
        // offload 闭包要求 'static：把借用字段物化成拥有值，闭包体保持原样。
        let target = target.to_string();
        let reason = reason.to_string();
        let confirmed_current = confirmed_current.clone();
        offload(move || {
            svc.record_effect(
                &req,
                &op,
                &kind,
                &target,
                &reason,
                &confirmed_current,
                outcome,
            )
        })
        .await
    }

    /// [`Self::danger`] 的同步前段：准入 + 两阶段确认。整段在阻塞池里跑。
    fn danger_prepare(
        &self,
        req: &DangerRequest,
        op: &str,
        object_kind: &str,
        target: &str,
        current: &serde_json::Value,
    ) -> Result<DangerPrep> {
        let reason = required_reason(&req.reason)?;
        let target = crate::target::check_target(target)?;
        let current = current_view(object_kind, current);

        // 1) 准入：角色 + 步进验证。被拒也留痕——"谁试过封号"是运维要看的。
        let gate = auth::require(req.role, resource_for(object_kind), Action::Destructive)
            .and_then(|()| self.stepup.require(&req.actor, Action::Destructive));
        if let Err(err) = gate {
            self.audit_denied(req, op, object_kind, &target, &reason, &err)?;
            return Err(err);
        }

        // 2) 两阶段：没带确认令牌就只发预览。
        let want = fingerprint_with_state(op, &target, &reason, req.until_ms, Some(&current));
        let Some(token) = req.confirm.as_deref() else {
            let confirmation = self.confirmer.prepare_with_state(
                op,
                &target,
                &reason,
                req.until_ms,
                Some(&current),
            );
            return Ok(DangerPrep::Preview(Preview {
                action: op.to_string(),
                target,
                reason,
                until_ms: req.until_ms,
                current,
                confirmation,
                next: "确认无误后带 {\"confirm\":\"<token>\"} 重发同一请求".into(),
            }));
        };
        if let Err(err) = self.confirmer.consume(token, &want) {
            self.audit_denied(req, op, object_kind, &target, &reason, &err)?;
            return Err(err);
        }

        Ok(DangerPrep::Execute {
            target: target.clone(),
            reason: reason.clone(),
            cmd: Command {
                target,
                reason,
                until_ms: req.until_ms,
                actor: req.actor.clone(),
                trace: req.trace.clone(),
                verb: None,
            },
            current,
        })
    }

    fn audit_denied(
        &self,
        req: &DangerRequest,
        op: &str,
        object_kind: &str,
        target: &str,
        reason: &str,
        err: &AdminError,
    ) -> Result<()> {
        self.audit.append(
            Draft::new(&req.actor, req.role.as_str(), op, object_kind, target)
                .reason(reason)
                .trace(&req.trace)
                .outcome(Outcome::Denied)
                .detail(serde_json::json!({"denied": err.to_string()})),
        )?;
        Ok(())
    }

    fn record_effect(
        &self,
        req: &DangerRequest,
        op: &str,
        object_kind: &str,
        target: &str,
        reason: &str,
        confirmed_current: &serde_json::Value,
        outcome: Result<Effect>,
    ) -> Result<Dangerous> {
        match outcome {
            Ok(effect) => {
                self.audit.append(
                    Draft::new(&req.actor, req.role.as_str(), op, object_kind, target)
                        .reason(reason)
                        .trace(&req.trace)
                        // 审计的 before 是操作人确认过的服务端预览，不是上游
                        // 回执里可能已经变化的状态；上游 before 放 detail 对照。
                        .before(confirmed_current.clone())
                        .after(effect.after.clone())
                        .detail(serde_json::json!({
                            "reference": effect.reference,
                            "sessions_revoked": effect.sessions_revoked,
                            "already": effect.already,
                            "confirmed_current": confirmed_current,
                            "upstream_before": effect.before,
                        })),
                )?;
                Ok(Dangerous::Done(effect))
            }
            Err(err) => {
                self.audit.append(
                    Draft::new(&req.actor, req.role.as_str(), op, object_kind, target)
                        .reason(reason)
                        .trace(&req.trace)
                        .outcome(Outcome::Failed)
                        .detail(serde_json::json!({
                            "error": err.to_string(),
                            "confirmed_current": confirmed_current,
                        })),
                )?;
                Err(err)
            }
        }
    }
}
