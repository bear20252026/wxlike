//! 线 A 质量治理 · commerce 域自然重构的行为回归测试。
//!
//! 只验证重构后可观察行为：充值/退款/提现/权益发放的幂等摘要契约，以及
//! 供应商支付失败时的状态迁移。每个用例对应一个被收敛的领域步骤；
//! 若把摘要字段顺序、失败状态守卫改错，测试应变红。

mod common;

use common::{cny, fund, harness};
use serde_json::json;
use wxlike_commerce::entitlements::EntitlementKind;
use wxlike_commerce::payments::{IntentDirection, IntentStatus};
use wxlike_commerce::ports::{ProviderPaymentStatus, StatementKind};
use wxlike_commerce::settlement::{RefundStatus, WithdrawalStatus};
use wxlike_commerce::CommerceError;

#[tokio::test]
async fn topup_replay_same_key_returns_same_topup_and_rejects_changed_amount() {
    let h = harness();
    let (first, _) = h
        .commerce
        .create_topup("alice", cny(5_000), "topup-dup")
        .await
        .expect("first topup");
    let (again, _) = h
        .commerce
        .create_topup("alice", cny(5_000), "topup-dup")
        .await
        .expect("idempotent topup replay");
    assert_eq!(again.id, first.id);
    assert_eq!(
        h.commerce.topup("alice", &first.id).await.expect("load").id,
        first.id
    );

    let changed = h
        .commerce
        .create_topup("alice", cny(6_000), "topup-dup")
        .await;
    assert!(
        matches!(changed, Err(CommerceError::IdempotencyConflict)),
        "same business key with a different amount must conflict"
    );
}

#[tokio::test]
async fn refund_replay_same_key_returns_same_refund_without_second_dispatch() {
    let h = harness();
    let (intent, _) = h
        .commerce
        .create_payment_intent(
            IntentDirection::Order,
            "buyer",
            "seller",
            cny(10_000),
            "refund-dup-intent",
        )
        .await
        .expect("intent");
    h.commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("pay");

    let first = h
        .commerce
        .request_refund("seller", &intent.id, cny(3_000), "refund-dup")
        .await
        .expect("first refund");
    assert_eq!(first.status, RefundStatus::Succeeded);
    let again = h
        .commerce
        .request_refund("seller", &intent.id, cny(3_000), "refund-dup")
        .await
        .expect("idempotent refund replay");
    assert_eq!(again.id, first.id);

    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(seller.total(), cny(7_000), "replay must not refund twice");
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn withdrawal_replay_same_key_returns_same_withdrawal_and_pays_once() {
    let h = harness();
    fund(&h, "alice", 10_000).await;
    let first = h
        .commerce
        .request_withdrawal("alice", cny(10_000), "acct-wd", "wd-dup")
        .await
        .expect("first withdrawal");
    assert_eq!(first.status, WithdrawalStatus::Paid);

    let again = h
        .commerce
        .request_withdrawal("alice", cny(10_000), "acct-wd", "wd-dup")
        .await
        .expect("idempotent withdrawal replay");
    assert_eq!(again.id, first.id);

    let payouts = h
        .handle
        .statement()
        .into_iter()
        .filter(|row| row.kind == StatementKind::Payout)
        .count();
    assert_eq!(
        payouts, 1,
        "replay must not call the provider a second time"
    );
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn entitlement_issue_replay_same_payload_returns_same_and_changed_conflicts() {
    let h = harness();
    h.commerce
        .publish_entitlement_rule("shop", EntitlementKind::Card, &json!({"valid_days": 30}))
        .await
        .expect("rule");
    let first = h
        .commerce
        .issue_entitlement(
            "shop",
            Some("alice"),
            EntitlementKind::Card,
            &json!({"seat": "A1"}),
            "ent-dup",
        )
        .await
        .expect("first issue");
    let again = h
        .commerce
        .issue_entitlement(
            "shop",
            Some("alice"),
            EntitlementKind::Card,
            &json!({"seat": "A1"}),
            "ent-dup",
        )
        .await
        .expect("idempotent issue replay");
    assert_eq!(again.id, first.id);

    let changed = h
        .commerce
        .issue_entitlement(
            "shop",
            Some("alice"),
            EntitlementKind::Card,
            &json!({"seat": "B2"}),
            "ent-dup",
        )
        .await;
    assert!(
        matches!(changed, Err(CommerceError::IdempotencyConflict)),
        "same business key with a different payload must conflict"
    );

    // 同键换属主也必须冲突：摘要里漏掉 owner 会让这条变异漏网。
    h.commerce
        .issue_entitlement(
            "shop",
            Some("alice"),
            EntitlementKind::Card,
            &json!({"seat": "C1"}),
            "ent-owner",
        )
        .await
        .expect("owned issue");
    let other_owner = h
        .commerce
        .issue_entitlement(
            "shop",
            Some("bob"),
            EntitlementKind::Card,
            &json!({"seat": "C1"}),
            "ent-owner",
        )
        .await;
    assert!(
        matches!(other_owner, Err(CommerceError::IdempotencyConflict)),
        "same business key with a different owner must conflict"
    );
}

#[tokio::test]
async fn failed_provider_payment_marks_intent_failed_and_gate_blocks_repay() {
    let h = harness();
    let intent = h
        .commerce
        .create_payment_intent(
            IntentDirection::Order,
            "buyer",
            "seller",
            cny(1_000),
            "pay-failed",
        )
        .await
        .expect("intent")
        .0;
    h.handle.set_payment_status(ProviderPaymentStatus::Failed);

    let paid = h
        .commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("provider failure is persisted as failed");
    assert_eq!(paid.status, IntentStatus::Failed);

    let repay = h.commerce.pay_payment_intent("buyer", &intent.id).await;
    assert!(
        matches!(repay, Err(CommerceError::IllegalTransition(_))),
        "a failed intent must not be payable again"
    );
}
