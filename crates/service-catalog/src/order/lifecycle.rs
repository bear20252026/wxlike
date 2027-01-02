//! 履约/取消/退款/查询：订单状态机在供应商回调与支付结果之间的推进。

use super::{Order, OrderService, OrderState};
use crate::error::{Result, ServiceError, ServiceErrorCode as Code};
use crate::payment::RefundRequest;
use crate::provider::{
    map_provider_error, ProviderCancellation, ProviderError, ProviderOrderState, ProviderReceipt,
};

impl OrderService {
    pub async fn fulfill(&self, session: &str, order_id: &str) -> Result<Order> {
        let actor = self.actor(session).await?;
        let mut order = self.owned_order(&actor, order_id).await?;
        if order.state == OrderState::Fulfilled {
            return Ok(order);
        }
        if !matches!(order.state, OrderState::Paid | OrderState::Created) {
            return Err(ServiceError::new(Code::Conflict, "order not fulfillable"));
        }
        let provider = self.provider_by_id(&order.provider)?;
        let now = self.clock.now_ms();
        order.transition(OrderState::Fulfilling, now);
        self.persist(&order).await?;
        let key = format!("{order_id}:fulfill");
        match provider.fulfill(&order.provider_order_id, &key).await {
            Ok(receipt) if receipt.validate() => {
                order.receipt = Some(receipt);
                order.transition(OrderState::Fulfilled, now);
                self.persist(&order).await?;
                Ok(order)
            }
            Ok(_) => Err(ServiceError::new(
                Code::Internal,
                "invalid provider receipt",
            )),
            Err(err) => {
                self.reconcile_failure(&actor, order, provider.id(), err, "fulfill_failed")
                    .await
            }
        }
    }

    pub async fn cancel(&self, session: &str, order_id: &str, reason: &str) -> Result<Order> {
        let actor = self.actor(session).await?;
        let mut order = self.owned_order(&actor, order_id).await?;
        match order.state {
            OrderState::Cancelled | OrderState::Refunded => return Ok(order),
            OrderState::Fulfilled => {
                return Err(ServiceError::new(
                    Code::Conflict,
                    "delivered order needs refund",
                ));
            }
            OrderState::PendingReconciliation => {
                return Err(ServiceError::new(
                    Code::Conflict,
                    "order awaits reconciliation",
                ));
            }
            _ => {}
        }
        let provider = self.provider_by_id(&order.provider)?;
        order.transition(OrderState::Cancelling, self.clock.now_ms());
        self.persist(&order).await?;
        let key = format!("{order_id}:cancel");
        match provider.cancel(&order.provider_order_id, &key).await {
            Ok(cancellation) if cancellation.accepted => {
                self.settle_cancellation(&actor, order, cancellation, reason)
                    .await
            }
            Ok(_) => {
                let err = ProviderError::Rejected("provider rejected cancellation");
                self.reconcile_failure(&actor, order, provider.id(), err, "cancel_rejected")
                    .await
            }
            Err(err) => {
                self.reconcile_failure(&actor, order, provider.id(), err, "cancel_failed")
                    .await
            }
        }
    }

    pub async fn refund(&self, session: &str, order_id: &str, reason: &str) -> Result<Order> {
        let actor = self.actor(session).await?;
        let mut order = self.owned_order(&actor, order_id).await?;
        if order.state == OrderState::Refunded {
            return Ok(order);
        }
        if !matches!(order.state, OrderState::Fulfilled | OrderState::Paid) {
            return Err(ServiceError::new(Code::Conflict, "order not refundable"));
        }
        let Some(payment_id) = order.payment_id.clone() else {
            return Err(ServiceError::new(Code::Conflict, "order has no payment"));
        };
        let provider = self.provider_by_id(&order.provider)?;
        let _ = provider
            .cancel(
                &order.provider_order_id,
                &format!("{order_id}:refund-provider"),
            )
            .await;
        order.transition(OrderState::Refunding, self.clock.now_ms());
        self.persist(&order).await?;
        let request = RefundRequest {
            actor: actor.to_owned(),
            order_id: order_id.to_owned(),
            payment_id,
            amount_minor: order.amount_minor,
            currency: order.currency.clone(),
            idempotency_key: format!("{order_id}:refund"),
        };
        match self.payments.refund(&request).await {
            Ok(receipt) => {
                order.refund = Some(receipt);
                order.transition(OrderState::Refunded, self.clock.now_ms());
                self.persist(&order).await?;
                Ok(order)
            }
            Err(err) => {
                self.reconcile_failure(&actor, order, provider.id(), err, reason)
                    .await
            }
        }
    }

    pub async fn query(&self, session: &str, order_id: &str) -> Result<Order> {
        let actor = self.actor(session).await?;
        let mut order = self.owned_order(&actor, order_id).await?;
        if matches!(
            order.state,
            OrderState::Cancelled | OrderState::Refunded | OrderState::Failed
        ) {
            return Ok(order);
        }
        let provider = self.provider_by_id(&order.provider)?;
        let status = provider
            .query(&order.provider_order_id)
            .await
            .map_err(|err| map_provider_error(provider.id(), err))?;
        self.apply_provider_status(&mut order, status.state, status.receipt, &actor)
            .await?;
        self.persist(&order).await?;
        Ok(order)
    }

    pub async fn order(&self, session: &str, order_id: &str) -> Result<Order> {
        let actor = self.actor(session).await?;
        self.owned_order(&actor, order_id).await
    }

    async fn settle_cancellation(
        &self,
        actor: &str,
        mut order: Order,
        cancellation: ProviderCancellation,
        reason: &str,
    ) -> Result<Order> {
        let refund_due = cancellation.refund_due_minor.min(order.amount_minor);
        let Some(payment_id) = order.payment_id.clone().filter(|_| refund_due > 0) else {
            order.transition(OrderState::Cancelled, self.clock.now_ms());
            self.persist(&order).await?;
            return Ok(order);
        };
        order.transition(OrderState::Refunding, self.clock.now_ms());
        self.persist(&order).await?;
        let request = RefundRequest {
            actor: actor.to_owned(),
            order_id: order.order_id.clone(),
            payment_id,
            amount_minor: refund_due,
            currency: order.currency.clone(),
            idempotency_key: format!("{}:cancel-refund", order.order_id),
        };
        match self.payments.refund(&request).await {
            Ok(receipt) => {
                order.refund = Some(receipt);
                order.transition(OrderState::Refunded, self.clock.now_ms());
                self.persist(&order).await?;
                Ok(order)
            }
            Err(err) => {
                let provider = order.provider.clone();
                self.reconcile_failure(actor, order, &provider, err, reason)
                    .await
            }
        }
    }

    async fn apply_provider_status(
        &self,
        order: &mut Order,
        state: ProviderOrderState,
        receipt: Option<ProviderReceipt>,
        actor: &str,
    ) -> Result<()> {
        match state {
            ProviderOrderState::Fulfilled => {
                order.receipt = receipt;
                order.transition(OrderState::Fulfilled, self.clock.now_ms());
            }
            ProviderOrderState::Cancelled => {
                order.transition(OrderState::Cancelled, self.clock.now_ms());
            }
            ProviderOrderState::Failed => {
                order.transition(OrderState::Failed, self.clock.now_ms());
                order.support_ticket = self.ticket(actor, &order.order_id, "provider_failed").await;
            }
            ProviderOrderState::Accepted | ProviderOrderState::Pending => {}
        }
        Ok(())
    }
}
