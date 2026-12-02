use std::sync::Arc;

use rusqlite::params;

use crate::audit::{AuditLog, Draft, Outcome};
use crate::auth::{self, Action, Resource, StepUp};
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::rbac::Role;
use crate::read::{kind_state_clause, now_ms, paging, Paged};
use crate::store::Store;
use crate::upstream;

use super::helpers::{required_reason, row_to_release, row_to_service};
use super::model::{check_key_ref, row_to_item, rule_version_for, ITEM_COLS, RULES};
use super::*;

// ---------------------------------------------------------------------------
// 服务
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct PublishingService {
    store: Store,
    audit: AuditLog,
    port: Arc<dyn ContentPort>,
    stepup: StepUp,
}

/// [`PublishingService::publish_prepare`] 的结论：幂等命中直接返回，
/// 否则带着签名进入"发布 await → 落库"两段。私有搬运形状。
enum PublishPrep {
    Done(Release),
    Proceed {
        release: Release,
        state: ReleaseState,
        signature: String,
    },
}

/// 同一个幂等键重放：返回已存在的那条。
fn find_by_idem(conn: &rusqlite::Connection, idem: &str) -> Option<Item> {
    conn.query_row(
        &format!("SELECT {ITEM_COLS} FROM g14_review_item WHERE idem = ?1"),
        [idem],
        row_to_item,
    )
    .ok()
}

/// 新建待审条目（幂等检查在调用方）。
fn new_item(sub: &Submission, rule: &str, subject_id: String, actor: &str, now: i64) -> Item {
    Item {
        id: format!("rv_{}", wxlike_platform::random_hex(8)),
        kind: sub.kind.clone(),
        subject_id,
        version: sub.version.trim().to_string(),
        rule_version: rule.to_string(),
        state: ItemState::Pending.as_str().to_string(),
        // M-11：归因只来自 AuthContext。`Submission` 上不再有 `submitted_by`，
        // 客户端即便在 body 里塞了这个字段也会被 serde 忽略。
        submitted_by: actor.to_string(),
        decided_by: None,
        reason: String::new(),
        created_at: now,
        decided_at: None,
    }
}

fn insert_item(conn: &rusqlite::Connection, item: &Item, idem: &str, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO g14_review_item (id, kind, subject_id, version, rule_version, state, \
         submitted_by, decided_by, reason, created_at, decided_at, idem) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,NULL,'',?8,NULL,?9)",
        params![
            item.id,
            item.kind,
            item.subject_id,
            item.version,
            item.rule_version,
            item.state,
            item.submitted_by,
            now,
            idem
        ],
    )?;
    Ok(())
}

/// 新草稿版本行（未签名、未发布）。
fn draft_release(app_id: String, version: String, now: i64) -> Release {
    Release {
        id: format!("rel_{}", wxlike_platform::random_hex(8)),
        app_id,
        version,
        state: ReleaseState::Draft.as_str().to_string(),
        signed_by: None,
        published_by: None,
        signature_digest: String::new(),
        created_at: now,
        updated_at: now,
    }
}

fn insert_release(
    conn: &rusqlite::Connection,
    release: &Release,
    idem: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO g14_mini_release (id, app_id, version, state, signed_by, published_by, \
         signature, idem, created_at, updated_at) VALUES (?1,?2,?3,?4,NULL,NULL,NULL,?5,?6,?6)",
        params![
            release.id,
            release.app_id,
            release.version,
            release.state,
            idem,
            now
        ],
    )?;
    Ok(())
}

service_new!(PublishingService, ContentPort);

impl PublishingService {
    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    // -- 队列 ---------------------------------------------------------------

    pub fn submit(&self, actor: &str, role: Role, trace: &str, sub: Submission) -> Result<Item> {
        auth::require(role, Resource::Content, Action::Write)?;
        let rule = rule_version_for(&sub.kind).ok_or_else(|| {
            AdminError::bad_input(format!(
                "未知审核类型 {:?}（只收 {}）",
                sub.kind,
                RULES.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("/")
            ))
        })?;
        if sub.idem.trim().is_empty() {
            return Err(AdminError::bad_input("提交必须有幂等键 idem"));
        }
        let subject_id = upstream::check_target(&sub.subject_id)?;
        let now = now_ms();
        let conn = self.store.lock();
        // 幂等：同一个 idem 重放，返回已存在的那条，不新建版本
        if let Some(existing) = find_by_idem(&conn, &sub.idem) {
            return Ok(existing);
        }
        let item = new_item(&sub, rule, subject_id, actor, now);
        insert_item(&conn, &item, &sub.idem, now)?;
        drop(conn);
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "publish.submit",
                "review_item",
                &item.id,
            )
            .reason("提交审核")
            .trace(trace)
            .after(serde_json::json!({
                "kind": item.kind,
                "subject_id": item.subject_id,
                "version": item.version,
                "rule_version": item.rule_version,
            })),
        )?;
        Ok(item)
    }

    pub fn queue(&self, filter: &QueueFilter) -> Result<Paged<Item>> {
        let (limit, offset) = paging(filter.limit, filter.offset);
        let mut clause =
            kind_state_clause(filter.kind.as_deref(), filter.state.map(|s| s.as_str()));
        let conn = self.store.lock();
        Paged::query(
            &conn,
            &mut clause,
            "g14_review_item",
            ITEM_COLS,
            " ORDER BY created_at ASC",
            limit,
            offset,
            row_to_item,
        )
    }

    pub fn item(&self, id: &str) -> Result<Option<Item>> {
        upstream::check_target(id)?;
        let conn = self.store.lock();
        Ok(conn
            .query_row(
                &format!("SELECT {ITEM_COLS} FROM g14_review_item WHERE id = ?1"),
                [id],
                row_to_item,
            )
            .ok())
    }

    /// 线上效果先做：域侧失败就不改库，否则"库里下架了、线上还在"。
    async fn apply_online(
        &self,
        item: &Item,
        decision: Decision,
        reason: &str,
        actor: &str,
        trace: &str,
        role: Role,
    ) -> Result<()> {
        let state_word = if decision == Decision::TakeDown {
            "taken_down"
        } else {
            "approved"
        };
        let idempotency_key = format!("review:{}:{}", item.id, decision.as_str());
        if let Err(err) = self
            .port
            .set_visibility(
                actor,
                &item.kind,
                &item.subject_id,
                state_word,
                reason,
                &idempotency_key,
            )
            .await
        {
            let svc = self.clone();
            let item_id = item.id.clone();
            let err_text = err.to_string();
            let a = actor.to_string();
            let t = trace.to_string();
            let r = reason.to_string();
            offload(move || {
                svc.audit.append(
                    Draft::new(&a, role.as_str(), "publish.decide", "review_item", &item_id)
                        .reason(&r)
                        .trace(&t)
                        .outcome(Outcome::Failed)
                        .detail(serde_json::json!({
                            "decision": decision.as_str(),
                            "error": err_text,
                        })),
                )
            })
            .await?;
            return Err(err);
        }
        Ok(())
    }

    /// 判定。`reason` 必填（复核要看依据）；下架/恢复还要 step-up。
    ///
    /// ADR-28：前段（准入/状态机）与后段（UPDATE+审计）各自整段进阻塞池；
    /// 线上效果的 await 留在 async。"先线上后落库"的顺序不变。
    pub async fn decide(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        decision: Decision,
        reason: &str,
    ) -> Result<Item> {
        let svc = self.clone();
        let (actor, trace, id, reason) = (
            actor.to_string(),
            trace.to_string(),
            id.to_string(),
            reason.to_string(),
        );
        let (a, i, r) = (actor.clone(), id.clone(), reason.clone());
        let (item, state, next, reason) =
            offload(move || svc.decide_prepare(&a, role, &i, decision, &r)).await?;

        if decision.needs_step_up() {
            self.apply_online(&item, decision, &reason, &actor, &trace, role)
                .await?;
        }

        let svc = self.clone();
        offload(move || {
            svc.decide_finish(&actor, role, &trace, &id, decision, &reason, &state, next)
        })
        .await
    }

    /// [`Self::decide`] 的同步前段：准入 + 状态机 + 步进验证。整段在阻塞池里跑。
    fn decide_prepare(
        &self,
        actor: &str,
        role: Role,
        id: &str,
        decision: Decision,
        reason: &str,
    ) -> Result<(Item, ItemState, ItemState, String)> {
        let action = if decision.needs_step_up() {
            Action::Destructive
        } else {
            Action::Write
        };
        auth::require(role, Resource::Content, action)?;
        let reason = required_reason(reason)?;
        let item = self.item(id)?.ok_or(AdminError::NotFound)?;
        let state = ItemState::parse(&item.state).ok_or_else(|| {
            AdminError::bad_input(format!("库里的审核状态 {:?} 认不出", item.state))
        })?;
        if !state.allows(decision) {
            return Err(AdminError::bad_input(format!(
                "审核项 {} 当前是 {}，不能执行 {}（合法组合见 ItemState::allows）",
                id,
                state.as_str(),
                decision.as_str()
            )));
        }
        // 状态机过了才要步进验证：先告诉用户"这一步本来就不允许"，
        // 比先要一次动态码再拒绝有用得多。
        if action.needs_step_up() {
            self.stepup.require(actor, action)?;
        }
        let next = match decision {
            Decision::Approve => ItemState::Approved,
            Decision::Reject => ItemState::Rejected,
            Decision::TakeDown => ItemState::TakenDown,
            Decision::Restore => ItemState::Approved,
        };
        Ok((item, state, next, reason))
    }

    /// [`Self::decide`] 的同步后段：UPDATE + 审计整段一个临界区。
    #[allow(clippy::too_many_arguments)]
    fn decide_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        decision: Decision,
        reason: &str,
        state: &ItemState,
        next: ItemState,
    ) -> Result<Item> {
        let now = now_ms();
        let updated_rows = self.store.lock().execute(
            "UPDATE g14_review_item SET state = ?2, decided_by = ?3, reason = ?4, decided_at = ?5 \
             WHERE id = ?1 AND state = ?6",
            params![id, next.as_str(), actor, reason, now, state.as_str()],
        )?;
        if updated_rows != 1 {
            return Err(AdminError::bad_input(
                "审核项状态已被其他决定改变，本次决定未落库",
            ));
        }
        let updated = self.item(id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(actor, role.as_str(), "publish.decide", "review_item", id)
                .reason(reason)
                .trace(trace)
                .before(serde_json::json!({"state": state.as_str()}))
                .after(serde_json::json!({"state": next.as_str(), "decision": decision.as_str()})),
        )?;
        Ok(updated)
    }

    // -- 小程序 -------------------------------------------------------------

    /// 建草稿（幂等）。
    pub fn create_release(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        app_id: &str,
        version: &str,
        idem: &str,
    ) -> Result<Release> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let app_id = upstream::check_target(app_id)?;
        let version = upstream::check_target(version)?;
        if idem.trim().is_empty() {
            return Err(AdminError::bad_input("建版本必须有幂等键 idem"));
        }
        let conn = self.store.lock();
        if let Ok(existing) = self.release_by_idem(&conn, idem) {
            return Ok(existing);
        }
        if let Ok(existing) = self.release_by_version(&conn, &app_id, &version) {
            // 同版本已存在：返回它，让调用方看到"已存在"而不是报一个 500
            return Ok(existing);
        }
        let now = now_ms();
        let release = draft_release(app_id, version, now);
        insert_release(&conn, &release, idem, now)?;
        drop(conn);
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.create_release",
                "mini_release",
                &release.id,
            )
            .reason("建小程序版本")
            .trace(trace)
            .after(serde_json::json!({"app_id": release.app_id, "version": release.version})),
        )?;
        Ok(release)
    }

    /// 签名。审核岗没有这个权限——这是任务单点名的"审核角色不能签包"。
    ///
    /// ADR-28：前段（准入/状态）与后段（UPDATE+审计）进阻塞池，签名 await 留 async。
    pub async fn sign(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        let svc = self.clone();
        let (actor, trace, release_id) =
            (actor.to_string(), trace.to_string(), release_id.to_string());
        let (a, rid) = (actor.clone(), release_id.clone());
        let (release, state) = offload(move || svc.sign_prepare(&a, role, &rid)).await?;
        let idempotency_key = format!("mini:{}:{}:sign", release.app_id, release.version);
        // 先预占再调上游：两个并发 sign 只能有一个进入签名服务。
        let svc = self.clone();
        let (rid, from) = (release_id.clone(), ReleaseState::Draft.as_str());
        let reserved = offload(move || svc.transition_release(&rid, from, "signing")).await?;
        if !reserved {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let signature = match self
            .port
            .sign_package(&actor, &release.app_id, &release.version, &idempotency_key)
            .await
        {
            Ok(signature) => signature,
            Err(err) => {
                self.restore_release_transition(&release_id, "signing", "draft");
                return Err(err);
            }
        };
        let svc = self.clone();
        offload(move || svc.sign_finish(&actor, role, &trace, &release_id, &state, &signature))
            .await
    }

    /// 预占/推进发行状态。返回 false 表示状态已不是 `from`，调用方不能碰上游。
    pub(super) fn transition_release(
        &self,
        release_id: &str,
        from: &str,
        to: &str,
    ) -> Result<bool> {
        let now = now_ms();
        let updated = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, updated_at = ?3 \
             WHERE id = ?1 AND state = ?4",
            params![release_id, to, now, from],
        )?;
        Ok(updated == 1)
    }

    /// 上游明确失败时把预占状态退回，允许用同一幂等键重试。
    fn restore_release_transition(&self, release_id: &str, from: &str, to: &str) {
        let now = now_ms();
        let _ = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, updated_at = ?3 \
             WHERE id = ?1 AND state = ?4",
            params![release_id, to, now, from],
        );
    }

    /// [`Self::sign`] 的同步前段。整段在阻塞池里跑。
    fn sign_prepare(
        &self,
        actor: &str,
        role: Role,
        release_id: &str,
    ) -> Result<(Release, ReleaseState)> {
        auth::require(role, Resource::MiniApp, Action::SignPackage)?;
        self.stepup.require(actor, Action::SignPackage)?;
        let release = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        let state = ReleaseState::parse(&release.state)
            .ok_or_else(|| AdminError::bad_input("库里的发行状态认不出"))?;
        if state != ReleaseState::Draft {
            return Err(AdminError::bad_input(format!(
                "只有 draft 能签名，当前是 {}",
                state.as_str()
            )));
        }
        Ok((release, state))
    }

    /// [`Self::sign`] 的同步后段：UPDATE + 审计整段一个临界区。
    fn sign_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        state: &ReleaseState,
        signature: &str,
    ) -> Result<Release> {
        let now = now_ms();
        let updated_rows = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, signed_by = ?3, signature = ?4, updated_at = ?5 \
             WHERE id = ?1 AND state = 'signing'",
            params![
                release_id,
                ReleaseState::Signed.as_str(),
                actor,
                signature,
                now
            ],
        )?;
        if updated_rows != 1 {
            return Err(AdminError::bad_input("签名预占状态已变化，签名结果未落库"));
        }
        let updated = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.sign",
                "mini_release",
                release_id,
            )
            .reason("签名小程序包")
            .trace(trace)
            .before(serde_json::json!({"state": state.as_str()}))
            .after(serde_json::json!({
                "state": ReleaseState::Signed.as_str(),
                "signature_digest": updated.signature_digest,
            })),
        )?;
        Ok(updated)
    }

    /// 发布。失败不改状态，重试用同一个 release 即可——不会多出一个版本。
    ///
    /// ADR-28：前段（准入/状态/读签名）与后段（UPDATE+审计）进阻塞池，
    /// 发布 await 留 async。
    pub async fn publish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        let svc = self.clone();
        let (actor, trace, release_id) =
            (actor.to_string(), trace.to_string(), release_id.to_string());
        let rid = release_id.clone();
        let prepared = offload(move || svc.publish_prepare(role, &rid)).await?;
        let (release, state, signature) = match prepared {
            PublishPrep::Done(release) => return Ok(release),
            PublishPrep::Proceed {
                release,
                state,
                signature,
            } => (release, state, signature),
        };
        let idempotency_key = format!("mini:{}:{}:publish", release.app_id, release.version);
        let svc = self.clone();
        let rid = release_id.clone();
        let reserved =
            offload(move || svc.transition_release(&rid, "signed", "publishing")).await?;
        if !reserved {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let reference = match self
            .port
            .publish_release(
                &actor,
                &release.app_id,
                &release.version,
                &signature,
                &idempotency_key,
            )
            .await
        {
            Ok(reference) => reference,
            Err(err) => {
                self.restore_release_transition(&release_id, "publishing", "signed");
                return Err(err);
            }
        };
        let svc = self.clone();
        offload(move || svc.publish_finish(&actor, role, &trace, &release_id, &state, &reference))
            .await
    }

    /// [`Self::publish`] 的同步前段。整段在阻塞池里跑。
    fn publish_prepare(&self, role: Role, release_id: &str) -> Result<PublishPrep> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let release = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        let state = ReleaseState::parse(&release.state)
            .ok_or_else(|| AdminError::bad_input("库里的发行状态认不出"))?;
        if state == ReleaseState::Published {
            // 幂等：重复发布返回当前状态，不再打一次上游
            return Ok(PublishPrep::Done(release));
        }
        if state != ReleaseState::Signed {
            return Err(AdminError::bad_input(format!(
                "只有 signed 能发布（当前 {}）：先由 publisher 角色签名",
                state.as_str()
            )));
        }
        // 签名在前段里读出来：锁不能跨 await 活着（MutexGuard 不是 Send）
        let signature = self
            .signature_of(release_id)?
            .ok_or_else(|| AdminError::bad_input("这条发行没有签名记录，先重新签名"))?;
        Ok(PublishPrep::Proceed {
            release,
            state,
            signature,
        })
    }

    /// [`Self::publish`] 的同步后段：UPDATE + 审计整段一个临界区。
    fn publish_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        state: &ReleaseState,
        reference: &str,
    ) -> Result<Release> {
        let now = now_ms();
        let updated_rows = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, published_by = ?3, updated_at = ?4 \
             WHERE id = ?1 AND state = 'publishing'",
            params![release_id, ReleaseState::Published.as_str(), actor, now],
        )?;
        if updated_rows != 1 {
            return Err(AdminError::bad_input("发布预占状态已变化，发布结果未落库"));
        }
        let updated = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.publish",
                "mini_release",
                release_id,
            )
            .reason("发布小程序版本")
            .trace(trace)
            .before(serde_json::json!({"state": state.as_str()}))
            .after(serde_json::json!({
                "state": ReleaseState::Published.as_str(),
                "upstream": reference,
            })),
        )?;
        Ok(updated)
    }

    /// ADR-28：前段（准入/状态）与后段（UPDATE+审计）进阻塞池，撤回 await 留 async。
    pub async fn revoke(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        reason: &str,
    ) -> Result<Release> {
        let svc = self.clone();
        let (actor, trace, release_id, reason) = (
            actor.to_string(),
            trace.to_string(),
            release_id.to_string(),
            reason.to_string(),
        );
        let (a, rid, r) = (actor.clone(), release_id.clone(), reason.clone());
        let (release, state, reason) =
            offload(move || svc.revoke_prepare(&a, role, &rid, &r)).await?;
        let idempotency_key = format!("mini:{}:{}:revoke", release.app_id, release.version);
        let svc = self.clone();
        let rid = release_id.clone();
        let reserved =
            offload(move || svc.transition_release(&rid, "published", "revoking")).await?;
        if !reserved {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let reference = match self
            .port
            .revoke_release(
                &actor,
                &release.app_id,
                &release.version,
                &reason,
                &idempotency_key,
            )
            .await
        {
            Ok(reference) => reference,
            Err(err) => {
                self.restore_release_transition(&release_id, "revoking", "published");
                return Err(err);
            }
        };
        let svc = self.clone();
        offload(move || {
            svc.revoke_finish(
                &actor,
                role,
                &trace,
                &release_id,
                &reason,
                &state,
                &reference,
            )
        })
        .await
    }

    /// [`Self::revoke`] 的同步前段。整段在阻塞池里跑。
    fn revoke_prepare(
        &self,
        actor: &str,
        role: Role,
        release_id: &str,
        reason: &str,
    ) -> Result<(Release, ReleaseState, String)> {
        auth::require(role, Resource::MiniApp, Action::Destructive)?;
        self.stepup.require(actor, Action::Destructive)?;
        let reason = required_reason(reason)?;
        let release = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        let state = ReleaseState::parse(&release.state)
            .ok_or_else(|| AdminError::bad_input("库里的发行状态认不出"))?;
        if state != ReleaseState::Published {
            return Err(AdminError::bad_input(format!(
                "只有已发布版本能撤回（当前 {}）",
                state.as_str()
            )));
        }
        Ok((release, state, reason))
    }

    /// [`Self::revoke`] 的同步后段：UPDATE + 审计整段一个临界区。
    #[allow(clippy::too_many_arguments)]
    fn revoke_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        reason: &str,
        state: &ReleaseState,
        reference: &str,
    ) -> Result<Release> {
        let now = now_ms();
        let updated_rows = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, updated_at = ?3 \
             WHERE id = ?1 AND state = 'revoking'",
            params![release_id, ReleaseState::Revoked.as_str(), now],
        )?;
        if updated_rows != 1 {
            return Err(AdminError::bad_input("撤回预占状态已变化，撤回结果未落库"));
        }
        let updated = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.revoke",
                "mini_release",
                release_id,
            )
            .reason(reason)
            .trace(trace)
            .before(serde_json::json!({"state": state.as_str()}))
            .after(serde_json::json!({
                "state": ReleaseState::Revoked.as_str(),
                "upstream": reference,
            })),
        )?;
        Ok(updated)
    }

    /// H-12：把进程中断留下的瞬时状态退回可重试状态。
    ///
    /// `signing -> draft`、`publishing -> signed`、`revoking -> published`。
    /// 退回后调用方用同一幂等键重试，不会产生第二次外部副作用。
    pub fn reconcile_release(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let release = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        let (from, to) = match ReleaseState::parse(&release.state) {
            Some(ReleaseState::Signing) => ("signing", "draft"),
            Some(ReleaseState::Publishing) => ("publishing", "signed"),
            Some(ReleaseState::Revoking) => ("revoking", "published"),
            _ => return Ok(release),
        };
        let now = now_ms();
        let updated = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, updated_at = ?3 \
             WHERE id = ?1 AND state = ?4",
            params![release_id, to, now, from],
        )?;
        if updated != 1 {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，reconcile 未生效",
            ));
        }
        let after = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.reconcile",
                "mini_release",
                release_id,
            )
            .reason("回收中断的发行预占状态")
            .trace(trace)
            .before(serde_json::json!({"state": from}))
            .after(serde_json::json!({"state": to})),
        )?;
        Ok(after)
    }

    /// 读签名串。单独一个方法而不是内联在发布流程里：锁不该跨 `await`。
    fn signature_of(&self, id: &str) -> Result<Option<String>> {
        let conn = self.store.lock();
        Ok(conn
            .query_row(
                "SELECT signature FROM g14_mini_release WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap_or(None))
    }

    pub fn release(&self, id: &str) -> Result<Option<Release>> {
        upstream::check_target(id)?;
        let conn = self.store.lock();
        let row = conn
            .query_row(
                "SELECT id, app_id, version, state, signed_by, published_by, signature, \
                 created_at, updated_at FROM g14_mini_release WHERE id = ?1",
                [id],
                row_to_release,
            )
            .ok();
        Ok(row)
    }

    pub fn releases(&self, app_id: Option<&str>) -> Result<Vec<Release>> {
        let conn = self.store.lock();
        let sql = "SELECT id, app_id, version, state, signed_by, published_by, signature, \
                   created_at, updated_at FROM g14_mini_release";
        let (sql, args): (&str, Vec<Box<dyn rusqlite::ToSql>>) = match app_id {
            Some(id) => (
                "SELECT id, app_id, version, state, signed_by, published_by, signature, \
                 created_at, updated_at FROM g14_mini_release WHERE app_id = ?1 ORDER BY created_at DESC",
                vec![Box::new(id.to_string()) as Box<dyn rusqlite::ToSql>],
            ),
            None => (sql, Vec::new()),
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), row_to_release)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn release_by_idem(
        &self,
        conn: &rusqlite::Connection,
        idem: &str,
    ) -> std::result::Result<Release, rusqlite::Error> {
        conn.query_row(
            "SELECT id, app_id, version, state, signed_by, published_by, signature, created_at, \
             updated_at FROM g14_mini_release WHERE idem = ?1",
            [idem],
            row_to_release,
        )
    }

    fn release_by_version(
        &self,
        conn: &rusqlite::Connection,
        app_id: &str,
        version: &str,
    ) -> std::result::Result<Release, rusqlite::Error> {
        conn.query_row(
            "SELECT id, app_id, version, state, signed_by, published_by, signature, created_at, \
             updated_at FROM g14_mini_release WHERE app_id = ?1 AND version = ?2",
            params![app_id, version],
            row_to_release,
        )
    }

    // -- 服务卡片 -----------------------------------------------------------

    pub fn services(&self) -> Result<Vec<ServiceConfig>> {
        let conn = self.store.lock();
        let mut stmt = conn.prepare(
            "SELECT service_id, title, category, regions, enabled, key_ref, version, updated_at, \
             updated_by FROM g14_service_config ORDER BY category, title",
        )?;
        let rows = stmt
            .query_map([], row_to_service)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn service(&self, id: &str) -> Result<Option<ServiceConfig>> {
        upstream::check_target(id)?;
        let conn = self.store.lock();
        Ok(conn
            .query_row(
                "SELECT service_id, title, category, regions, enabled, key_ref, version, \
                 updated_at, updated_by FROM g14_service_config WHERE service_id = ?1",
                [id],
                row_to_service,
            )
            .ok())
    }

    /// 配置变更版本化：每次成功写入 `version + 1`，旧版本号进审计。
    pub fn upsert_service(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        patch: ServicePatch,
    ) -> Result<ServiceConfig> {
        auth::require(role, Resource::Service, Action::Write)?;
        let id = upstream::check_target(id)?;
        if patch.title.trim().is_empty() || patch.category.trim().is_empty() {
            return Err(AdminError::bad_input("服务卡片必须有 title 与 category"));
        }
        let key_ref = check_key_ref(&patch.key_ref)?;
        let before = self.service(&id)?;
        let version = before.as_ref().map(|s| s.version + 1).unwrap_or(1);
        let now = now_ms();
        let regions = serde_json::to_string(&patch.regions)?;
        self.store.lock().execute(
            "INSERT INTO g14_service_config (service_id, title, category, regions, enabled, key_ref, \
             version, updated_at, updated_by) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) \
             ON CONFLICT(service_id) DO UPDATE SET title = excluded.title, \
             category = excluded.category, regions = excluded.regions, enabled = excluded.enabled, \
             key_ref = excluded.key_ref, version = excluded.version, \
             updated_at = excluded.updated_at, updated_by = excluded.updated_by",
            params![
                id,
                patch.title.trim(),
                patch.category.trim(),
                regions,
                i64::from(patch.enabled),
                key_ref,
                version,
                now,
                actor
            ],
        )?;
        let after = self.service(&id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(actor, role.as_str(), "service.upsert", "service", &id)
                .reason("更新服务卡片配置")
                .trace(trace)
                .before(serde_json::json!({
                    "version": before.as_ref().map(|s| s.version),
                    "enabled": before.as_ref().map(|s| s.enabled),
                    "key_ref": before.as_ref().map(|s| s.key_ref.clone()),
                }))
                .after(serde_json::json!({
                    "version": after.version,
                    "enabled": after.enabled,
                    "key_ref": after.key_ref,
                })),
        )?;
        Ok(after)
    }
}
