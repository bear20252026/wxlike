//! 发布审核服务的职责子模块（由 `publishing/service.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

/// 审核判定的同步后段（UPDATE + 审计）所需字段。
struct DecideFinishInput<'a> {
    actor: &'a str,
    role: Role,
    trace: &'a str,
    id: &'a str,
    decision: Decision,
    reason: &'a str,
    state: &'a ItemState,
    next: ItemState,
}

impl PublishingService {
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
            svc.decide_finish(&DecideFinishInput {
                actor: &actor,
                role,
                trace: &trace,
                id: &id,
                decision,
                reason: &reason,
                state: &state,
                next,
            })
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
    fn decide_finish(&self, input: &DecideFinishInput<'_>) -> Result<Item> {
        let DecideFinishInput {
            actor,
            role,
            trace,
            id,
            decision,
            reason,
            state,
            next,
        } = *input;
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
}
