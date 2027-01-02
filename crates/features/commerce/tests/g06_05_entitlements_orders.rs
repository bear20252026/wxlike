//! G06-05：规则版本、权益认领、一次性核销、票证条码与订单状态机。

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use common::{cny, harness};
use serde_json::json;
use wxlike_commerce::entitlements::{EntitlementKind, EntitlementStatus};
use wxlike_commerce::infrastructure::sandbox::SandboxProvider;
use wxlike_commerce::orders::OrderStatus;
use wxlike_commerce::payments::IntentStatus;
use wxlike_commerce::testkit::{FixedEntropy, ManualClock, StaticMembership};
use wxlike_commerce::{
    Clock, Commerce, CommerceConfig, CommerceError, PaymentProvider, Ports, ProviderError,
    ProviderIntent, ProviderIntentRequest, ProviderMode, ProviderPayment, ProviderPayout,
    ProviderPayoutRequest, ProviderRefund, ProviderRefundRequest, ProviderStatementRow,
};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[tokio::test]
async fn rules_are_versioned_and_issues_pin_the_latest_version() {
    let h = harness();
    let first = h
        .commerce
        .publish_entitlement_rule(
            "shop",
            EntitlementKind::Card,
            &json!({"valid_days": 30, "tier": "silver"}),
        )
        .await
        .expect("rule v1");
    let second = h
        .commerce
        .publish_entitlement_rule(
            "shop",
            EntitlementKind::Card,
            &json!({"valid_days": 60, "tier": "gold"}),
        )
        .await
        .expect("rule v2");
    assert_eq!((first.version, second.version), (1, 2));
    assert_ne!(first.digest, second.digest);

    let issued = h
        .commerce
        .issue_entitlement(
            "shop",
            Some("alice"),
            EntitlementKind::Card,
            &json!({"seat": "A1"}),
            "card-1",
        )
        .await
        .expect("issue");
    let now = h.clock.now_ms();
    assert_eq!(issued.rule_version, 2);
    assert_eq!(issued.valid_to, now + 60 * DAY_MS);
    assert_eq!(issued.status, EntitlementStatus::Active);

    assert!(matches!(
        h.commerce
            .issue_entitlement(
                "nobody",
                Some("alice"),
                EntitlementKind::Card,
                &json!({}),
                "card-2"
            )
            .await,
        Err(CommerceError::BadInput(_))
    ));
    assert!(matches!(
        h.commerce
            .publish_entitlement_rule("shop", EntitlementKind::Coupon, &json!([1, 2]))
            .await,
        Err(CommerceError::BadInput(_))
    ));
    let conflict = h
        .commerce
        .issue_entitlement(
            "shop",
            Some("alice"),
            EntitlementKind::Card,
            &json!({"seat": "B2"}),
            "card-1",
        )
        .await;
    assert!(matches!(conflict, Err(CommerceError::IdempotencyConflict)));
}

#[tokio::test]
async fn unowned_entitlement_is_claimed_once_then_redeemed_once() {
    let h = harness();
    h.commerce
        .publish_entitlement_rule("shop", EntitlementKind::Coupon, &json!({"valid_days": 10}))
        .await
        .expect("rule");
    let issued = h
        .commerce
        .issue_entitlement(
            "shop",
            None,
            EntitlementKind::Coupon,
            &json!({"discount": 20}),
            "coupon-1",
        )
        .await
        .expect("issue");
    assert_eq!(issued.owner_id, None);
    assert!(matches!(
        h.commerce.entitlement("bob", &issued.id).await,
        Err(CommerceError::Forbidden)
    ));

    let claimed = h
        .commerce
        .claim_entitlement("bob", &issued.id)
        .await
        .expect("claim");
    assert_eq!(claimed.owner_id.as_deref(), Some("bob"));
    assert_eq!(
        h.commerce
            .claim_entitlement("bob", &issued.id)
            .await
            .expect("idempotent"),
        claimed
    );
    assert!(matches!(
        h.commerce.claim_entitlement("carol", &issued.id).await,
        Err(CommerceError::Forbidden)
    ));
    assert_eq!(
        h.commerce
            .entitlement("shop", &issued.id)
            .await
            .expect("issuer view")
            .id,
        issued.id
    );

    assert!(matches!(
        h.commerce
            .request_redemption_token("carol", &issued.id)
            .await,
        Err(CommerceError::Forbidden)
    ));
    let token = h
        .commerce
        .request_redemption_token("bob", &issued.id)
        .await
        .expect("token");
    assert!(matches!(
        h.commerce
            .redeem_entitlement("carol", &token.token, "redeem-stolen")
            .await,
        Err(CommerceError::Forbidden)
    ));
    let redeemed = h
        .commerce
        .redeem_entitlement("bob", &token.token, "redeem-1")
        .await
        .expect("redeem");
    assert_eq!(redeemed.entitlement_id, issued.id);
    assert_eq!(
        h.commerce
            .redeem_entitlement("bob", &token.token, "redeem-1")
            .await
            .expect("idempotent retry"),
        redeemed
    );
    assert!(matches!(
        h.commerce
            .redeem_entitlement("bob", &token.token, "redeem-2")
            .await,
        Err(CommerceError::Conflict(_))
    ));
    assert_eq!(
        h.commerce
            .entitlement("bob", &issued.id)
            .await
            .expect("view")
            .status,
        EntitlementStatus::Redeemed
    );
    assert!(matches!(
        h.commerce.request_redemption_token("bob", &issued.id).await,
        Err(CommerceError::Conflict(_))
    ));
}

#[tokio::test]
async fn redemption_token_expires_and_offline_mode_is_refused() {
    let h = harness();
    h.commerce
        .publish_entitlement_rule("shop", EntitlementKind::Coupon, &json!({"valid_days": 10}))
        .await
        .expect("rule");
    let coupon = h
        .commerce
        .issue_entitlement(
            "shop",
            Some("alice"),
            EntitlementKind::Coupon,
            &json!({"discount": 10}),
            "coupon-exp",
        )
        .await
        .expect("issue");
    let token = h
        .commerce
        .request_redemption_token("alice", &coupon.id)
        .await
        .expect("token");
    h.clock.advance(6 * 60 * 1000);
    assert!(matches!(
        h.commerce
            .redeem_entitlement("alice", &token.token, "late-1")
            .await,
        Err(CommerceError::Expired)
    ));
    assert!(matches!(
        h.commerce.redeem_offline("alice", &token.token).await,
        Err(CommerceError::BadInput(_))
    ));
    assert_eq!(
        h.commerce
            .entitlement("alice", &coupon.id)
            .await
            .expect("view")
            .status,
        EntitlementStatus::Active
    );

    h.clock.advance(10 * DAY_MS);
    assert!(matches!(
        h.commerce
            .request_redemption_token("alice", &coupon.id)
            .await,
        Err(CommerceError::Expired)
    ));
}

#[tokio::test]
async fn ticket_barcode_exposes_no_owner_or_credentials() {
    let h = harness();
    h.commerce
        .publish_entitlement_rule("venue", EntitlementKind::Ticket, &json!({"valid_days": 1}))
        .await
        .expect("ticket rule");
    h.commerce
        .publish_entitlement_rule("venue", EntitlementKind::Coupon, &json!({"valid_days": 1}))
        .await
        .expect("coupon rule");
    let ticket = h
        .commerce
        .issue_entitlement(
            "venue",
            Some("alice"),
            EntitlementKind::Ticket,
            &json!({"seat": "12A"}),
            "ticket-1",
        )
        .await
        .expect("issue");
    let barcode = h
        .commerce
        .ticket_barcode("alice", &ticket.id)
        .await
        .expect("barcode");
    assert_eq!(barcode.format, "wxlike.ticket.v1");
    assert!(barcode.value.starts_with("wx1."));
    assert!(barcode.value.contains(&ticket.id));
    assert!(!barcode.value.contains("alice"));
    assert!(!barcode.value.contains("12A"));
    assert!(matches!(
        h.commerce.ticket_barcode("bob", &ticket.id).await,
        Err(CommerceError::Forbidden)
    ));

    let coupon = h
        .commerce
        .issue_entitlement(
            "venue",
            Some("alice"),
            EntitlementKind::Coupon,
            &json!({"discount": 5}),
            "coupon-barcode",
        )
        .await
        .expect("issue coupon");
    assert!(matches!(
        h.commerce.ticket_barcode("alice", &coupon.id).await,
        Err(CommerceError::BadInput(_))
    ));
}

#[tokio::test]
async fn paying_an_order_does_not_fulfil_it() {
    let h = harness();
    let order = h
        .commerce
        .create_order("buyer", "seller", "quote-1", cny(9_900), "order-1")
        .await
        .expect("order");
    assert_eq!(order.status, OrderStatus::Created);

    assert!(matches!(
        h.commerce.fulfil_order("seller", &order.id, "ship-0").await,
        Err(CommerceError::IllegalTransition(_))
    ));
    let paid = h
        .commerce
        .pay_order("buyer", &order.id, "pay-1")
        .await
        .expect("pay");
    assert_eq!(paid.status, OrderStatus::Paid);
    assert!(h
        .commerce
        .order_payment("buyer", &order.id)
        .await
        .expect("intent")
        .is_some());
    assert_eq!(
        h.commerce
            .order_payment("buyer", &order.id)
            .await
            .expect("intent")
            .expect("some")
            .status,
        IntentStatus::Succeeded
    );
    assert!(matches!(
        h.commerce.fulfil_order("buyer", &order.id, "ship-1").await,
        Err(CommerceError::Forbidden)
    ));
    let fulfilled = h
        .commerce
        .fulfil_order("seller", &order.id, "ship-1")
        .await
        .expect("fulfil");
    assert_eq!(fulfilled.status, OrderStatus::Fulfilled);
    assert_eq!(
        h.commerce
            .fulfil_order("seller", &order.id, "ship-1")
            .await
            .expect("idempotent fulfil"),
        fulfilled
    );
    assert!(matches!(
        h.commerce.fulfil_order("seller", &order.id, "ship-2").await,
        Err(CommerceError::Conflict(_))
    ));
    assert!(matches!(
        h.commerce.order("stranger", &order.id).await,
        Err(CommerceError::Forbidden)
    ));

    let again = h
        .commerce
        .pay_order("buyer", &order.id, "pay-2")
        .await
        .expect("paid order is terminal");
    assert_eq!(again.status, OrderStatus::Fulfilled);
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("seller");
    assert_eq!(seller.total(), cny(9_900), "payment must post once");
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn only_unpaid_orders_can_be_cancelled() {
    let h = harness();
    let order = h
        .commerce
        .create_order("buyer", "seller", "quote-2", cny(500), "order-cancel")
        .await
        .expect("order");
    let cancelled = h
        .commerce
        .cancel_order("buyer", &order.id)
        .await
        .expect("cancel");
    assert_eq!(cancelled.status, OrderStatus::Cancelled);
    assert_eq!(
        h.commerce
            .cancel_order("buyer", &order.id)
            .await
            .expect("idempotent")
            .status,
        OrderStatus::Cancelled
    );
    assert!(matches!(
        h.commerce
            .pay_order("buyer", &order.id, "pay-cancelled")
            .await,
        Err(CommerceError::IllegalTransition(_))
    ));

    let paid_order = h
        .commerce
        .create_order("buyer", "seller", "quote-3", cny(600), "order-paid")
        .await
        .expect("order");
    h.commerce
        .pay_order("buyer", &paid_order.id, "pay-paid")
        .await
        .expect("pay");
    assert!(matches!(
        h.commerce.cancel_order("buyer", &paid_order.id).await,
        Err(CommerceError::IllegalTransition(_))
    ));
    assert!(matches!(
        h.commerce.cancel_order("seller", &paid_order.id).await,
        Err(CommerceError::Forbidden)
    ));
}

#[tokio::test]
async fn provider_timeout_leaves_the_order_unpaid_until_retry_succeeds() {
    let h = harness();
    let order = h
        .commerce
        .create_order("buyer", "seller", "quote-4", cny(1_200), "order-timeout")
        .await
        .expect("order");
    h.handle.fail_next_pay(ProviderError::Timeout);
    assert!(matches!(
        h.commerce
            .pay_order("buyer", &order.id, "pay-timeout")
            .await,
        Err(CommerceError::ProviderTimeout)
    ));
    let pending = h.commerce.order("buyer", &order.id).await.expect("order");
    assert_eq!(pending.status, OrderStatus::Created);
    assert_eq!(pending.payment_intent_id, None);

    let paid = h
        .commerce
        .pay_order("buyer", &order.id, "pay-timeout")
        .await
        .expect("retry");
    assert_eq!(paid.status, OrderStatus::Paid);
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("seller");
    assert_eq!(seller.total(), cny(1_200));
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn order_creation_is_idempotent_and_rejects_self_dealing() {
    let h = harness();
    let order = h
        .commerce
        .create_order("buyer", "seller", "quote-5", cny(800), "order-dup")
        .await
        .expect("order");
    let same = h
        .commerce
        .create_order("buyer", "seller", "quote-5", cny(800), "order-dup")
        .await
        .expect("idempotent");
    assert_eq!(same.id, order.id);
    assert!(matches!(
        h.commerce
            .create_order("buyer", "seller", "quote-5", cny(900), "order-dup")
            .await,
        Err(CommerceError::IdempotencyConflict)
    ));
    assert!(matches!(
        h.commerce
            .create_order("buyer", "buyer", "quote-6", cny(800), "order-self")
            .await,
        Err(CommerceError::BadInput(_))
    ));
    assert!(matches!(
        h.commerce
            .create_order(
                "buyer",
                "seller",
                "quote-7",
                cny(100_000_000_000),
                "order-big"
            )
            .await,
        Err(CommerceError::AmountTooLarge)
    ));
}

/// #654 CRITICAL 3：并发支付同一订单（不同调用方 business_key）不得创建重复
/// 支付意图或重复入账。意图键按订单确定性派生，账本成功分录幂等，卖家只收一次。
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_pay_order_with_different_keys_credits_once() {
    let h = harness();
    let order = h
        .commerce
        .create_order("buyer", "seller", "quote-race", cny(10_000), "order-race")
        .await
        .expect("order");

    let commerce = h.commerce.clone();
    let order_id = order.id.clone();
    let mut handles = Vec::new();
    for i in 0..2 {
        let commerce = commerce.clone();
        let order_id = order_id.clone();
        handles.push(tokio::spawn(async move {
            commerce
                .pay_order("buyer", &order_id, &format!("pay-race-{i}"))
                .await
        }));
    }
    let mut results = Vec::with_capacity(handles.len());
    for handle in handles {
        results.push(handle.await.unwrap());
    }

    assert!(
        results.iter().all(|r| r.is_ok()),
        "并发支付都应幂等成功: {results:?}"
    );
    let paid = h.commerce.order("buyer", &order.id).await.expect("order");
    assert_eq!(paid.status, OrderStatus::Paid);
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("seller");
    assert_eq!(seller.total(), cny(10_000), "并发支付不得重复入账");
    h.commerce.verify_books().await.expect("balanced");
}

/// 测试用阻塞点：在真实扣款（`pay`）或建支付单（`create_intent`）进入时暂停，
/// 让测试任务把 `cancel_order` 精确插进支付流程的窗口。
#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockPoint {
    CreateIntent,
    Pay,
}

/// 包装真实沙箱供应商：到指定阻塞点先通知测试任务并等待放行，再委托沙箱。
struct BlockingProvider {
    inner: SandboxProvider,
    block_on: BlockPoint,
    entered: Mutex<Option<Sender<()>>>,
    release: Mutex<Receiver<()>>,
    pay_calls: AtomicUsize,
}

impl BlockingProvider {
    fn new(block_on: BlockPoint) -> (Arc<Self>, Receiver<()>, Sender<()>) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let provider = Arc::new(Self {
            inner: SandboxProvider::new(),
            block_on,
            entered: Mutex::new(Some(entered_tx)),
            release: Mutex::new(release_rx),
            pay_calls: AtomicUsize::new(0),
        });
        (provider, entered_rx, release_tx)
    }

    fn block_here(&self) {
        if let Some(tx) = self
            .entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            tx.send(()).expect("notify test that provider was reached");
        }
        self.release
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv_timeout(Duration::from_secs(5))
            .expect("test must release blocked provider");
    }
}

impl PaymentProvider for BlockingProvider {
    fn mode(&self) -> ProviderMode {
        self.inner.mode()
    }

    fn create_intent(
        &self,
        req: &ProviderIntentRequest,
    ) -> std::result::Result<ProviderIntent, ProviderError> {
        if self.block_on == BlockPoint::CreateIntent {
            self.block_here();
        }
        self.inner.create_intent(req)
    }

    fn pay(&self, provider_ref: &str) -> std::result::Result<ProviderPayment, ProviderError> {
        self.pay_calls.fetch_add(1, Ordering::SeqCst);
        if self.block_on == BlockPoint::Pay {
            self.block_here();
        }
        self.inner.pay(provider_ref)
    }

    fn query_payment(
        &self,
        provider_ref: &str,
    ) -> std::result::Result<ProviderPayment, ProviderError> {
        self.inner.query_payment(provider_ref)
    }

    fn refund(
        &self,
        req: &ProviderRefundRequest,
    ) -> std::result::Result<ProviderRefund, ProviderError> {
        self.inner.refund(req)
    }

    fn payout(
        &self,
        req: &ProviderPayoutRequest,
    ) -> std::result::Result<ProviderPayout, ProviderError> {
        self.inner.payout(req)
    }

    fn statement(&self) -> std::result::Result<Vec<ProviderStatementRow>, ProviderError> {
        self.inner.statement()
    }
}

fn blocking_commerce(
    block_on: BlockPoint,
) -> (
    Arc<Commerce>,
    Arc<BlockingProvider>,
    Receiver<()>,
    Sender<()>,
) {
    let (provider, entered, release) = BlockingProvider::new(block_on);
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let membership = Arc::new(StaticMembership::new());
    let ports = Ports::new(provider.clone(), membership)
        .with_clock_entropy(clock, Arc::new(FixedEntropy::default()));
    let commerce = Commerce::in_memory(CommerceConfig::sandbox(b"webhook-secret".to_vec()), ports)
        .expect("commerce");
    (Arc::new(commerce), provider, entered, release)
}

/// #679 交错回归（cancel 插在读状态与确认支付之间——正卡在供应商扣款中）：
/// 支付已原子认领订单，取消必须被拒并且订单终态为 paid、卖家恰好入账一次；
/// 旧实现会先让取消成功，再扣款入账并让 confirm 报 Conflict，留下
/// "已取消订单被扣款且无退款"。
#[tokio::test(flavor = "multi_thread")]
async fn cancel_interleaved_with_in_flight_payment_is_rejected_and_funds_match_paid() {
    let (commerce, _provider, entered, release) = blocking_commerce(BlockPoint::Pay);
    let order = commerce
        .create_order(
            "buyer",
            "seller",
            "quote-race-cancel",
            cny(4_200),
            "order-race-cancel",
        )
        .await
        .expect("order");
    let order_id = order.id.clone();

    let pay_commerce = commerce.clone();
    let pay_order_id = order_id.clone();
    let payer = tokio::spawn(async move {
        pay_commerce
            .pay_order("buyer", &pay_order_id, "pay-race-cancel")
            .await
    });
    entered
        .recv_timeout(Duration::from_secs(5))
        .expect("pay_order reached provider.pay");
    // 精确定位竞态窗口：pay_order 已读完 created 并已发起扣款，尚未 confirm。
    let cancel = commerce.cancel_order("buyer", &order_id).await;
    release.send(()).expect("release provider.pay");
    let paid = payer.await.unwrap().expect("payment must finish");

    assert!(
        matches!(cancel, Err(CommerceError::IllegalTransition(_))),
        "支付进行中的订单不得被取消: {cancel:?}"
    );
    assert_eq!(paid.status, OrderStatus::Paid);
    let stored = commerce.order("buyer", &order_id).await.expect("order");
    assert_eq!(stored.status, OrderStatus::Paid);
    let seller = commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("seller balance");
    assert_eq!(
        seller.total(),
        cny(4_200),
        "资金与订单终态必须一致：paid 且卖家恰好入账一次"
    );
    commerce.verify_books().await.expect("balanced");
}

/// #679 交错回归（cancel 插在读状态之后、扣款认领之前——卡在创建支付单）：
/// 取消先提交则支付认领看到 cancelled 直接中止，绝不调用 provider.pay；
/// 订单终态 cancelled 且卖家零入账。旧实现会继续扣款并入账后 confirm 才冲突。
#[tokio::test(flavor = "multi_thread")]
async fn cancel_winning_before_payment_claim_aborts_without_charging() {
    let (commerce, provider, entered, release) = blocking_commerce(BlockPoint::CreateIntent);
    let order = commerce
        .create_order(
            "buyer",
            "seller",
            "quote-cancel-win",
            cny(3_600),
            "order-cancel-win",
        )
        .await
        .expect("order");
    let order_id = order.id.clone();

    let pay_commerce = commerce.clone();
    let pay_order_id = order_id.clone();
    let payer = tokio::spawn(async move {
        pay_commerce
            .pay_order("buyer", &pay_order_id, "pay-cancel-win")
            .await
    });
    entered
        .recv_timeout(Duration::from_secs(5))
        .expect("pay_order reached provider.create_intent");
    let cancelled = commerce
        .cancel_order("buyer", &order_id)
        .await
        .expect("cancel wins before payment claim");
    release.send(()).expect("release provider.create_intent");
    let pay_result = payer.await.unwrap();

    assert_eq!(cancelled.status, OrderStatus::Cancelled);
    assert!(
        matches!(pay_result, Err(CommerceError::IllegalTransition(_))),
        "取消已赢时支付必须中止: {pay_result:?}"
    );
    let stored = commerce.order("buyer", &order_id).await.expect("order");
    assert_eq!(stored.status, OrderStatus::Cancelled);
    assert_eq!(
        provider.pay_calls.load(Ordering::SeqCst),
        0,
        "取消已赢时绝不能发起扣款"
    );
    let seller = commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("seller balance");
    assert_eq!(seller.total(), cny(0), "已取消订单不得有资金入账");
    commerce.verify_books().await.expect("balanced");
}
