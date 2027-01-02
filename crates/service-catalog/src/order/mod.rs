//! 统一供应商订单：订单类型、服务构造与共享的内部原语。
//!
//! 拆分说明：报价（`quote`）、下单与支付落定（`create`）、履约/取消/退款/查询
//! （`lifecycle`）分在子模块里，共用 [`OrderService`] 的私有字段。公开面仍由
//! `crate::order` 暴露——`lib.rs` 的 `pub use order::{...}` 不变，外部调用点不需要改。

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::auth::Authenticator;
use crate::catalog::{Catalog, ServiceCard, ServiceDirectory, ServiceType};
use crate::clock::Clock;
use crate::error::{Result, ServiceError, ServiceErrorCode as Code};
use crate::payment::{PaymentPort, RefundReceipt};
use crate::provider::{map_provider_error, ProviderError, ProviderReceipt, ServiceProvider};
use crate::store::{MemoryStore, OrderStore};
use crate::support::SupportPort;

mod create;
mod lifecycle;
mod quote;

pub const DEFAULT_QUOTE_TTL_MS: i64 = 5 * 60 * 1000;
pub const DEFAULT_MAX_QUANTITY: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderState {
    Created,
    Paid,
    Fulfilling,
    Fulfilled,
    Cancelling,
    Cancelled,
    Refunding,
    Refunded,
    Failed,
    PendingReconciliation,
}

impl OrderState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Paid => "paid",
            Self::Fulfilling => "fulfilling",
            Self::Fulfilled => "fulfilled",
            Self::Cancelling => "cancelling",
            Self::Cancelled => "cancelled",
            Self::Refunding => "refunding",
            Self::Refunded => "refunded",
            Self::Failed => "failed",
            Self::PendingReconciliation => "pending_reconciliation",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Fulfilled | Self::Cancelled | Self::Refunded | Self::Failed
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderEvent {
    pub state: OrderState,
    pub at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub order_id: String,
    pub actor: String,
    pub quote_id: String,
    pub service_id: String,
    pub kind: ServiceType,
    pub provider: String,
    pub provider_order_id: String,
    pub amount_minor: i64,
    pub currency: String,
    pub state: OrderState,
    pub receipt: Option<ProviderReceipt>,
    pub payment_id: Option<String>,
    pub refund: Option<RefundReceipt>,
    pub support_ticket: Option<String>,
    pub events: Vec<OrderEvent>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl Order {
    pub(super) fn transition(&mut self, state: OrderState, now_ms: i64) {
        self.state = state;
        self.updated_at_ms = now_ms;
        self.events.push(OrderEvent {
            state,
            at_ms: now_ms,
        });
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateOrderRequest {
    pub quote_id: String,
    pub idempotency_key: String,
    pub confirmed_amount_minor: i64,
    pub params: Value,
}

#[derive(Clone, Debug)]
pub struct OrderConfig {
    pub quote_ttl_ms: i64,
    pub max_quantity: u32,
}

impl Default for OrderConfig {
    fn default() -> Self {
        Self {
            quote_ttl_ms: DEFAULT_QUOTE_TTL_MS,
            max_quantity: DEFAULT_MAX_QUANTITY,
        }
    }
}

pub struct OrderService {
    pub(super) catalog: Arc<Catalog>,
    /// 发布域异步目录；注入后报价/下单不再只认内存 Catalog。
    pub(super) directory: Option<(Arc<dyn ServiceDirectory>, String)>,
    pub(super) providers: Vec<Arc<dyn ServiceProvider>>,
    pub(super) payments: Arc<dyn PaymentPort>,
    pub(super) auth: Arc<dyn Authenticator>,
    pub(super) clock: Arc<dyn Clock>,
    pub(super) support: Option<Arc<dyn SupportPort>>,
    pub(super) config: OrderConfig,
    pub(super) store: Arc<dyn OrderStore>,
}

impl OrderService {
    pub fn new(
        catalog: Arc<Catalog>,
        providers: Vec<Arc<dyn ServiceProvider>>,
        payments: Arc<dyn PaymentPort>,
        auth: Arc<dyn Authenticator>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self::with_store(
            catalog,
            providers,
            payments,
            auth,
            clock,
            Arc::new(MemoryStore::default()),
        )
    }

    /// 真实集成验收必须传入落盘仓储（[`crate::store::FileStore`]）；
    /// [`MemoryStore`] 只允许出现在故障注入与并行开发路径里。
    pub fn with_store(
        catalog: Arc<Catalog>,
        providers: Vec<Arc<dyn ServiceProvider>>,
        payments: Arc<dyn PaymentPort>,
        auth: Arc<dyn Authenticator>,
        clock: Arc<dyn Clock>,
        store: Arc<dyn OrderStore>,
    ) -> Self {
        Self {
            catalog,
            directory: None,
            providers,
            payments,
            auth,
            clock,
            support: None,
            config: OrderConfig::default(),
            store,
        }
    }

    pub fn with_support(mut self, support: Arc<dyn SupportPort>) -> Self {
        self.support = Some(support);
        self
    }

    pub fn with_config(mut self, config: OrderConfig) -> Self {
        self.config = config;
        self
    }

    /// 注入发布域异步目录与默认区域：报价/下单按真实配置解析服务，而非空 Catalog。
    pub fn with_directory(
        mut self,
        directory: Arc<dyn ServiceDirectory>,
        region: impl Into<String>,
    ) -> Self {
        self.directory = Some((directory, region.into()));
        self
    }

    pub async fn list_orders(&self, session: &str) -> Result<Vec<Order>> {
        let actor = self.actor(session).await?;
        self.store.list_orders(&actor).await
    }

    pub async fn purge_expired_quotes(&self) -> usize {
        self.store.purge_expired(self.clock.now_ms()).await
    }

    pub(super) async fn actor(&self, session: &str) -> Result<String> {
        self.auth.authenticate(session).await
    }

    pub(super) fn provider_by_id(&self, id: &str) -> Result<Arc<dyn ServiceProvider>> {
        self.providers
            .iter()
            .find(|candidate| candidate.id() == id)
            .cloned()
            .ok_or_else(|| ServiceError::new(Code::BlockedExternal, "provider unavailable"))
    }

    pub(super) async fn owned_order(&self, actor: &str, order_id: &str) -> Result<Order> {
        let order = self
            .store
            .get_order(order_id)
            .await?
            .filter(|order| order.actor == actor)
            .ok_or_else(|| ServiceError::new(Code::NotFound, "order not found"))?;
        Ok(order)
    }

    pub(super) async fn order_by_id(&self, order_id: &str) -> Result<Order> {
        self.store
            .get_order(order_id)
            .await?
            .ok_or_else(|| ServiceError::new(Code::NotFound, "order not found"))
    }

    pub(super) async fn order_for_quote(
        &self,
        actor: &str,
        quote_id: &str,
    ) -> Result<Option<Order>> {
        self.store.find_order_by_quote(actor, quote_id).await
    }

    pub(super) async fn persist(&self, order: &Order) -> Result<()> {
        self.store.save_order(order).await
    }

    pub(super) async fn ticket(&self, actor: &str, order_id: &str, reason: &str) -> Option<String> {
        let support = self.support.as_ref()?;
        support.open_ticket(actor, order_id, reason).await.ok()
    }

    pub(super) async fn reconcile_failure(
        &self,
        actor: &str,
        mut order: Order,
        provider: &str,
        err: ProviderError,
        reason: &str,
    ) -> Result<Order> {
        order.transition(OrderState::PendingReconciliation, self.clock.now_ms());
        order.support_ticket = self.ticket(actor, &order.order_id, reason).await;
        self.persist(&order).await?;
        Err(map_provider_error(provider, err))
    }
}

/// 报价/下单共用的服务卡片可用性校验。
pub(super) fn require_card_available(catalog: &Catalog, card: &ServiceCard) -> Result<()> {
    if !card.enabled {
        return Err(ServiceError::new(Code::BlockedExternal, "service disabled"));
    }
    if !catalog.region_enabled(card.kind, &card.region) {
        return Err(ServiceError::new(
            Code::BlockedExternal,
            "region unavailable",
        ));
    }
    Ok(())
}
