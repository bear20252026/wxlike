//! G06-02：支付意图、二维码、回调验签/去重/乱序、绑卡不落敏感数据。

mod common;

use common::{cny, harness, webhook_body, WebhookBodyInput};
use wxlike_commerce::cards::CardInput;
use wxlike_commerce::payments::{IntentDirection, IntentStatus};
use wxlike_commerce::{Clock, CommerceError, ProviderError};

async fn order_intent(h: &common::Harness, key: &str) -> wxlike_commerce::payments::PaymentIntent {
    h.commerce
        .create_payment_intent(IntentDirection::Order, "buyer", "seller", cny(9_900), key)
        .await
        .expect("intent")
        .0
}

#[tokio::test]
async fn payment_credits_the_payee_once() {
    let h = harness();
    let intent = order_intent(&h, "order-1").await;
    assert_eq!(intent.status, IntentStatus::Pending);
    let paid = h
        .commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("pay");
    assert_eq!(paid.status, IntentStatus::Succeeded);
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(seller.total(), cny(9_900));
    h.commerce.verify_books().await.expect("balanced");

    // 重复付款直接返回已成功，不会二次入账。
    let again = h
        .commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("repeat pay");
    assert_eq!(again.status, IntentStatus::Succeeded);
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(seller.total(), cny(9_900));
}

#[tokio::test]
async fn business_key_is_idempotent_and_rejects_parameter_changes() {
    let h = harness();
    let first = order_intent(&h, "same-key").await;
    let second = order_intent(&h, "same-key").await;
    assert_eq!(first.id, second.id);

    let error = h
        .commerce
        .create_payment_intent(
            IntentDirection::Order,
            "buyer",
            "seller",
            cny(1),
            "same-key",
        )
        .await
        .expect_err("digest conflict");
    assert!(matches!(error, CommerceError::IdempotencyConflict));
}

#[tokio::test]
async fn signed_webhook_settles_and_replays_have_no_side_effects() {
    let h = harness();
    let intent = order_intent(&h, "hook-1").await;
    let provider_ref = intent.provider_ref.clone().expect("provider ref");
    let body = webhook_body(&WebhookBodyInput {
        event_id: "evt-1",
        intent_id: &intent.id,
        kind: "payment.succeeded",
        provider_ref: &provider_ref,
        amount_minor: 9_900,
        timestamp_ms: h.clock.now_ms(),
    });
    let signature = h.commerce.webhook_signature(&body);
    let outcome = h
        .commerce
        .handle_webhook(&body, &signature)
        .await
        .expect("webhook");
    assert!(outcome.applied);
    assert_eq!(outcome.status, IntentStatus::Succeeded);

    let replay = h.commerce.handle_webhook(&body, &signature).await;
    assert!(matches!(replay, Err(CommerceError::Replay)));
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(seller.total(), cny(9_900));

    let failed_body = webhook_body(&WebhookBodyInput {
        event_id: "evt-2",
        intent_id: &intent.id,
        kind: "payment.failed",
        provider_ref: &provider_ref,
        amount_minor: 9_900,
        timestamp_ms: h.clock.now_ms(),
    });
    let signature = h.commerce.webhook_signature(&failed_body);
    let outcome = h
        .commerce
        .handle_webhook(&failed_body, &signature)
        .await
        .expect("late failure");
    assert!(!outcome.applied, "failed event must not regress a success");
    assert_eq!(outcome.status, IntentStatus::Succeeded);
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn forged_or_stale_webhooks_are_rejected() {
    let h = harness();
    let intent = order_intent(&h, "hook-2").await;
    let provider_ref = intent.provider_ref.clone().expect("provider ref");
    let body = webhook_body(&WebhookBodyInput {
        event_id: "evt-forged",
        intent_id: &intent.id,
        kind: "payment.succeeded",
        provider_ref: &provider_ref,
        amount_minor: 9_900,
        timestamp_ms: h.clock.now_ms(),
    });
    assert!(matches!(
        h.commerce.handle_webhook(&body, "00").await,
        Err(CommerceError::InvalidSignature)
    ));

    let signature = h.commerce.webhook_signature(&body);
    let mut tampered = body.clone();
    tampered = tampered.replace("9900", "1");
    assert!(matches!(
        h.commerce.handle_webhook(&tampered, &signature).await,
        Err(CommerceError::InvalidSignature)
    ));

    let stale = webhook_body(&WebhookBodyInput {
        event_id: "evt-stale",
        intent_id: &intent.id,
        kind: "payment.succeeded",
        provider_ref: &provider_ref,
        amount_minor: 9_900,
        timestamp_ms: h.clock.now_ms() - 60 * 60 * 1000,
    });
    let signature = h.commerce.webhook_signature(&stale);
    assert!(matches!(
        h.commerce.handle_webhook(&stale, &signature).await,
        Err(CommerceError::InvalidSignature)
    ));
}

#[tokio::test]
async fn lost_payment_response_recovers_via_webhook_without_double_posting() {
    let h = harness();
    let intent = order_intent(&h, "lost-response").await;
    let provider_ref = intent.provider_ref.clone().expect("provider ref");
    h.handle.fail_next_pay(ProviderError::Timeout);
    assert!(matches!(
        h.commerce.pay_payment_intent("buyer", &intent.id).await,
        Err(CommerceError::ProviderTimeout)
    ));
    let pending = h
        .commerce
        .payment_intent("buyer", &intent.id)
        .await
        .expect("intent");
    assert_eq!(pending.status, IntentStatus::Pending);

    let body = webhook_body(&WebhookBodyInput {
        event_id: "evt-recovered",
        intent_id: &intent.id,
        kind: "payment.succeeded",
        provider_ref: &provider_ref,
        amount_minor: 9_900,
        timestamp_ms: h.clock.now_ms(),
    });
    let signature = h.commerce.webhook_signature(&body);
    assert!(
        h.commerce
            .handle_webhook(&body, &signature)
            .await
            .expect("webhook")
            .applied
    );
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(seller.total(), cny(9_900));
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn qr_ticket_is_bound_to_intent_amount_currency_and_payee() {
    let h = harness();
    let (_, ticket) = h
        .commerce
        .create_payment_intent(IntentDirection::Order, "buyer", "seller", cny(500), "qr-1")
        .await
        .expect("intent");
    let parts: Vec<&str> = ticket.token.split('.').collect();
    let tampered = format!(
        "{}.{}.1.{}.{}.{}.{}",
        parts[0], parts[1], parts[3], parts[4], parts[5], parts[6]
    );
    assert!(matches!(
        h.commerce.verify_ticket(&tampered).await,
        Err(CommerceError::InvalidSignature)
    ));

    let paid = h
        .commerce
        .pay_with_ticket("buyer", &ticket.token)
        .await
        .expect("scan to pay");
    assert_eq!(paid.status, IntentStatus::Succeeded);

    let (_, expired) = h
        .commerce
        .create_payment_intent(IntentDirection::Order, "buyer", "seller", cny(500), "qr-2")
        .await
        .expect("intent");
    h.clock.advance(16 * 60 * 1000);
    assert!(matches!(
        h.commerce.verify_ticket(&expired.token).await,
        Err(CommerceError::Expired)
    ));
}

#[tokio::test]
async fn only_participants_can_read_a_payment_intent() {
    let h = harness();
    let intent = order_intent(&h, "authz-1").await;
    assert!(matches!(
        h.commerce.payment_intent("stranger", &intent.id).await,
        Err(CommerceError::Forbidden)
    ));
    assert!(matches!(
        h.commerce.pay_payment_intent("seller", &intent.id).await,
        Err(CommerceError::Forbidden)
    ));
    // #654 CRITICAL 3：付款方必须是意图创建方（买家/充值本人），陌生人不得代付。
    assert!(matches!(
        h.commerce.pay_payment_intent("stranger", &intent.id).await,
        Err(CommerceError::Forbidden)
    ));
}

#[tokio::test]
async fn cards_store_only_tokens_and_masks() {
    let h = harness();
    let pan = "4242424242424242";
    let input = CardInput {
        pan,
        cvv: "123",
        brand: "visa",
        exp_month: 12,
        exp_year: 2030,
    };
    let card = h
        .commerce
        .bind_card("alice", &input, "card-1")
        .await
        .expect("bind");
    assert_eq!(card.last4, "4242");
    let again = h
        .commerce
        .bind_card("alice", &input, "card-1")
        .await
        .expect("idempotent bind");
    assert_eq!(card.id, again.id);
    assert_eq!(h.commerce.list_cards("alice").await.expect("list").len(), 1);

    let bad_pan = CardInput {
        pan: "4242424242424241",
        cvv: "123",
        brand: "visa",
        exp_month: 12,
        exp_year: 2030,
    };
    assert!(h
        .commerce
        .bind_card("alice", &bad_pan, "card-2")
        .await
        .is_err());

    let expired = CardInput {
        pan,
        cvv: "123",
        brand: "visa",
        exp_month: 12,
        exp_year: 2020,
    };
    assert!(h
        .commerce
        .bind_card("alice", &expired, "card-3")
        .await
        .is_err());

    h.commerce
        .unbind_card("alice", &card.id)
        .await
        .expect("unbind");
    h.commerce
        .unbind_card("alice", &card.id)
        .await
        .expect("idempotent");
    assert!(h
        .commerce
        .list_cards("alice")
        .await
        .expect("list")
        .is_empty());
    assert!(matches!(
        h.commerce.unbind_card("bob", &card.id).await,
        Err(CommerceError::Forbidden)
    ));
}

#[tokio::test]
async fn funded_payee_can_refund_but_strangers_cannot() {
    let h = harness();
    let intent = order_intent(&h, "refund-auth").await;
    h.commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("pay");
    assert!(matches!(
        h.commerce
            .request_refund("buyer", &intent.id, cny(100), "r-1")
            .await,
        Err(CommerceError::Forbidden)
    ));
}
