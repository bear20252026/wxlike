//! 发布审核服务职责子模块（#683 R2：状态全部落 wxlike-publishing 域）。
use super::*;
use crate::audit::{Draft, Outcome};
use crate::offload::offload;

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
            let (item_id, err_text, a, t, r) = (
                item.id.clone(),
                err.to_string(),
                actor.to_string(),
                trace.to_string(),
                reason.to_string(),
            );
            offload(move || {
                svc.audit.append(
                    Draft::new(&a, role.as_str(), "publish.decide", "review_item", &item_id)
                        .reason(&r)
                        .trace(&t)
                        .outcome(Outcome::Failed)
                        .detail(
                            serde_json::json!({"decision": decision.as_str(), "error": err_text}),
                        ),
                )
            })
            .await?;
            return Err(err);
        }
        Ok(())
    }

    pub async fn decide(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        decision: Decision,
        reason: &str,
    ) -> Result<Item> {
        let (item, state, next, reason) = self
            .decide_prepare(actor, role, id, decision, reason)
            .await?;
        if decision.needs_step_up() {
            self.apply_online(&item, decision, &reason, actor, trace, role)
                .await?;
        }
        self.decide_finish(&DecideFinishInput {
            actor,
            role,
            trace,
            id,
            decision,
            reason: &reason,
            state: &state,
            next,
        })
        .await
    }

    async fn decide_prepare(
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
        let item = self.item(id).await?.ok_or(AdminError::NotFound)?;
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
        if action.needs_step_up() {
            self.require_stepup(actor, action).await?;
        }
        let next = match decision {
            Decision::Approve | Decision::Restore => ItemState::Approved,
            Decision::Reject => ItemState::Rejected,
            Decision::TakeDown => ItemState::TakenDown,
        };
        Ok((item, state, next, reason))
    }

    async fn decide_finish(&self, input: &DecideFinishInput<'_>) -> Result<Item> {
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
        if !self
            .domain
            .decide_item(id, state.as_str(), next.as_str(), actor, reason, now)
            .await?
        {
            return Err(AdminError::bad_input(
                "审核项状态已被其他决定改变，本次决定未落库",
            ));
        }
        let updated = self.item(id).await?.ok_or(AdminError::NotFound)?;
        self.audit_append(
            Draft::new(actor, role.as_str(), "publish.decide", "review_item", id)
                .reason(reason)
                .trace(trace)
                .before(serde_json::json!({"state": state.as_str()}))
                .after(serde_json::json!({"state": next.as_str(), "decision": decision.as_str()})),
        )
        .await?;
        Ok(updated)
    }
}
