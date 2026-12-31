//! 下单：创建订单、幂等键预留/提交、支付意图落定。

use sha2::{Digest, Sha256};

use super::{
    require_card_available, CreateOrderRequest, Order, OrderEvent, OrderService, OrderState,
};
use crate::catalog::ServiceCard;
use crate::error::{Result, ServiceError, ServiceErrorCode as Code};
use crate::ids::new_id;
use crate::payment::{PaymentIntent, PaymentIntentRequest};
use crate::provider::{
    map_provider_error, ProviderOrder, ProviderOrderRequest, ProviderOrderState, ProviderReceipt,
    ProviderResult,
};
use crate::quote::Quote;

const MAX_IDEM_KEY_LEN: usize = 128;

impl OrderService {
    pub async fn create(&self, session: &str, request: CreateOrderRequest) -> Result<Order> {
        let actor = self.actor(session).await?;
        self.validate_create_input(&request)?;
        let (quote, card) = self.validated_quote(&actor, &request).await?;
        let Some(card) = card else {
            return Err(ServiceError::new(
                Code::BlockedExternal,
                "no provider configured",
            ));
        };
        let key = format!("{actor}:{}", request.idempotency_key);
        let hash = request_hash(&quote, request.confirmed_amount_minor);
        // reserve 返回 Conflict 表示别人（或历史请求）持有该键：既不得执行，
        // 也不得在后续错误分支里清掉别人的定稿记录。
        let reserved = match self.store.reserve_idem(&key, &hash).await {
            Ok(existing) => existing,
            Err(err) => return Err(err),
        };
        if let Some(existing) = reserved {
            return self.order_by_id(&existing).await;
        }
        let outcome = self.place(&actor, &quote, &card, &key).await;
        match &outcome {
            Ok(order) => self.store.commit_idem(&key, &hash, &order.order_id).await?,
            Err(_) => {
                if let Some(order) = self.order_for_quote(&actor, &quote.quote_id).await? {
                    self.store.commit_idem(&key, &hash, &order.order_id).await?;
                } else {
                    self.store.abort_idem(&key).await?;
                }
            }
        }
        outcome
    }

    fn validate_create_input(&self, request: &CreateOrderRequest) -> Result<()> {
        if request.idempotency_key.is_empty() || request.idempotency_key.len() > MAX_IDEM_KEY_LEN {
            return Err(ServiceError::new(Code::InvalidArgument, "idempotency key"));
        }
        if request.confirmed_amount_minor <= 0 {
            return Err(ServiceError::new(Code::InvalidArgument, "confirmed amount"));
        }
        if request.params.is_null() {
            return Err(ServiceError::new(Code::InvalidArgument, "params"));
        }
        Ok(())
    }

    async fn validated_quote(
        &self,
        actor: &str,
        request: &CreateOrderRequest,
    ) -> Result<(Quote, Option<ServiceCard>)> {
        let quote = self.store.get_quote(&request.quote_id).await?;
        if quote.actor != actor {
            return Err(ServiceError::new(Code::NotFound, "quote not found"));
        }
        if quote.expires_at_ms <= self.clock.now_ms() {
            return Err(ServiceError::new(Code::Expired, "quote expired"));
        }
        if request.confirmed_amount_minor != quote.amount_minor {
            return Err(ServiceError::new(
                Code::Conflict,
                "amount changed; re-confirm",
            ));
        }
        if request.params != quote.params {
            return Err(ServiceError::new(Code::InvalidArgument, "params changed"));
        }
        if let Some((directory, region)) = &self.directory {
            let entry = directory
                .resolve_service(&quote.service_id, region)
                .await?
                .ok_or_else(|| ServiceError::new(Code::NotFound, "service not found"))?;
            if !entry.regions.is_empty() && !entry.regions.iter().any(|r| r == region) {
                return Err(ServiceError::new(
                    Code::BlockedExternal,
                    "region unavailable",
                ));
            }
            if entry.revision as u64 != quote.card_revision {
                return Err(ServiceError::new(Code::Conflict, "price changed; re-quote"));
            }
            return Ok((quote, None));
        }
        let card = self.catalog.get(&quote.service_id)?;
        if card.revision != quote.card_revision {
            return Err(ServiceError::new(Code::Conflict, "price changed; re-quote"));
        }
        require_card_available(&self.catalog, &card)?;
        Ok((quote, Some(card)))
    }

    async fn place(
        &self,
        actor: &str,
        quote: &Quote,
        card: &ServiceCard,
        idem_key: &str,
    ) -> Result<Order> {
        let provider = self.require_provider(card)?;
        let now = self.clock.now_ms();
        let order_id = new_id("ord");
        let request = provider_request(actor, quote, card, idem_key);
        let placed = provider
            .place_order(&request)
            .await
            .map_err(|err| map_provider_error(provider.id(), err))?;
        validate_placed_receipt(&placed)?;
        let mut order = new_order(
            order_id.clone(),
            actor,
            quote,
            provider.id(),
            placed.provider_order_id,
            now,
        );
        let intent = self
            .payments
            .create_intent(&PaymentIntentRequest {
                actor: actor.to_owned(),
                order_id,
                amount_minor: quote.amount_minor,
                currency: quote.currency.clone(),
                idempotency_key: format!("{idem_key}:pay"),
            })
            .await;
        let settled = self
            .settle_intent(actor, &mut order, placed.state, placed.receipt, intent)
            .await;
        if settled
            .as_ref()
            .is_err_and(|err| err.code() == Code::PaymentDeclined)
        {
            let _ = provider
                .cancel(&order.provider_order_id, &format!("{idem_key}:cancel"))
                .await;
        }
        settled
    }

    async fn settle_intent(
        &self,
        actor: &str,
        order: &mut Order,
        provider_state: ProviderOrderState,
        receipt: Option<ProviderReceipt>,
        intent: ProviderResult<PaymentIntent>,
    ) -> Result<Order> {
        let intent = match intent {
            Ok(intent) => intent,
            Err(err) => {
                let failed = order.clone();
                return self
                    .reconcile_failure(actor, failed, order.provider.as_str(), err, "payment_error")
                    .await;
            }
        };
        order.payment_id = Some(intent.payment_id);
        if !intent.succeeded {
            order.transition(OrderState::Failed, self.clock.now_ms());
            order.support_ticket = self
                .ticket(actor, &order.order_id, "payment_declined")
                .await;
            self.persist(order).await?;
            return Err(ServiceError::new(Code::PaymentDeclined, "payment declined"));
        }
        if provider_state == ProviderOrderState::Fulfilled {
            order.receipt = receipt;
            order.transition(OrderState::Fulfilled, self.clock.now_ms());
        } else if matches!(
            provider_state,
            ProviderOrderState::Accepted | ProviderOrderState::Pending
        ) {
            order.transition(OrderState::Paid, self.clock.now_ms());
        } else {
            order.transition(OrderState::PendingReconciliation, self.clock.now_ms());
            order.support_ticket = self
                .ticket(actor, &order.order_id, "provider_pending")
                .await;
        }
        self.persist(order).await?;
        Ok(order.clone())
    }
}

fn provider_request(
    actor: &str,
    quote: &Quote,
    card: &ServiceCard,
    idem_key: &str,
) -> ProviderOrderRequest {
    ProviderOrderRequest {
        actor: actor.to_owned(),
        service_id: card.service_id.clone(),
        kind: card.kind,
        region: card.region.clone(),
        amount_minor: quote.amount_minor,
        currency: quote.currency.clone(),
        params: quote.params.clone(),
        idempotency_key: idem_key.to_owned(),
    }
}

fn validate_placed_receipt(placed: &ProviderOrder) -> Result<()> {
    if placed
        .receipt
        .as_ref()
        .is_some_and(|receipt| !receipt.validate())
    {
        return Err(ServiceError::new(
            Code::Internal,
            "invalid provider receipt",
        ));
    }
    Ok(())
}

fn new_order(
    order_id: String,
    actor: &str,
    quote: &Quote,
    provider: &str,
    provider_order_id: String,
    now_ms: i64,
) -> Order {
    Order {
        order_id,
        actor: actor.to_owned(),
        quote_id: quote.quote_id.clone(),
        service_id: quote.service_id.clone(),
        kind: quote.kind,
        provider: provider.to_owned(),
        provider_order_id,
        amount_minor: quote.amount_minor,
        currency: quote.currency.clone(),
        state: OrderState::Created,
        receipt: None,
        payment_id: None,
        refund: None,
        support_ticket: None,
        events: vec![OrderEvent {
            state: OrderState::Created,
            at_ms: now_ms,
        }],
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    }
}

fn request_hash(quote: &Quote, confirmed_amount_minor: i64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(quote.quote_id.as_bytes());
    hasher.update(quote.service_id.as_bytes());
    hasher.update(confirmed_amount_minor.to_le_bytes());
    hasher.update(quote.params.to_string().as_bytes());
    hex::encode(hasher.finalize())
}
