//! 退款审批：admin 只做准入/审计，状态机与真实出账全在 wxlike-commerce 域。
use super::super::model::DUAL_APPROVAL_THRESHOLD_CENTS;
use super::*;
use crate::commerce::helpers::{domain, to_refund};

pub(crate) struct RequestRefundInput<'a> {
    pub(crate) actor: &'a str,
    pub(crate) role: Role,
    pub(crate) trace: &'a str,
    pub(crate) scope: &'a MerchantScope,
    pub(crate) order_id: &'a str,
    pub(crate) amount_cents: i64,
    pub(crate) reason: &'a str,
    pub(crate) idem: &'a str,
}

impl CommerceService {
    pub(crate) fn request_refund(&self, input: &RequestRefundInput<'_>) -> Result<Refund> {
        let RequestRefundInput {
            actor,
            role,
            trace,
            scope,
            order_id,
            amount_cents,
            reason,
            idem,
        } = *input;
        auth::require(role, Resource::Order, Action::Write)?;
        let order = self.order(scope, order_id)?.ok_or(AdminError::NotFound)?;
        let refund = to_refund(domain(self.domain.request_merchant_refund(
            actor,
            &order.id,
            amount_cents,
            reason,
            idem,
        ))?);
        self.audit.append(Draft::new(actor, role.as_str(), "commerce.refund_request", "refund", &refund.id)
            .reason(&refund.reason).trace(trace)
            .after(serde_json::json!({"order_id": refund.order_id, "amount_cents": refund.amount_cents})))?;
        Ok(refund)
    }

    pub async fn approve_refund(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        refund_id: &str,
        note: &str,
    ) -> Result<Refund> {
        auth::require(role, Resource::Order, Action::ApproveMoney)?;
        self.stepup.require(actor, Action::ApproveMoney)?;
        if note.trim().is_empty() {
            return Err(AdminError::bad_input("审批必须写意见"));
        }
        let svc = self.clone();
        let lookup_id = refund_id.to_string();
        let before = offload(move || svc.refund(&lookup_id))
            .await?
            .ok_or(AdminError::NotFound)?;
        if before.state == "approved" {
            return Ok(before);
        }
        let svc = self.clone();
        let (actor_owned, id_owned, note_owned) =
            (actor.to_string(), refund_id.to_string(), note.to_string());
        let needs_two = before.amount_cents >= DUAL_APPROVAL_THRESHOLD_CENTS;
        let approval = offload(move || {
            svc.approve_refund_sync(&actor_owned, &id_owned, needs_two, &note_owned)
        })
        .await?;
        let refund = to_refund(approval.request);
        self.audit.append(Draft::new(actor, role.as_str(), "commerce.refund_approve", "refund", refund_id)
            .reason(note).trace(trace)
            .before(serde_json::json!({"state": before.state}))
            .after(serde_json::json!({"state": refund.state, "dual_required": needs_two, "upstream": approval.reference})))?;
        Ok(refund)
    }

    fn approve_refund_sync(
        &self,
        actor: &str,
        refund_id: &str,
        needs_two: bool,
        note: &str,
    ) -> Result<wxlike_commerce::backoffice::RefundApproval> {
        domain(
            self.domain
                .approve_merchant_refund(actor, refund_id, needs_two, note),
        )
    }

    pub fn refund(&self, id: &str) -> Result<Option<Refund>> {
        let id = crate::target::check_target(id)?;
        Ok(domain(self.domain.merchant_refund(&id))?.map(to_refund))
    }

    pub fn refunds(&self) -> Result<Vec<Refund>> {
        Ok(domain(self.domain.merchant_refunds())?
            .into_iter()
            .map(to_refund)
            .collect())
    }
}
