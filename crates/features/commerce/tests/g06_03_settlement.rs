//! G06-03：充值、提现超时恢复、退款上限、对账差异与审批挂账。

mod common;

use common::{cny, fund, harness};
use wxlike_commerce::payments::IntentStatus;
use wxlike_commerce::ports::{ProviderPayoutStatus, ProviderStatementRow, StatementKind};
use wxlike_commerce::settlement::{Refund, RefundStatus, TopupStatus, WithdrawalStatus};
use wxlike_commerce::{CommerceError, ProviderError};

#[tokio::test]
async fn topup_is_settled_by_the_payment_intent() {
    let h = harness();
    let (topup, _) = h
        .commerce
        .create_topup("alice", cny(5_000), "topup-1")
        .await
        .expect("topup");
    assert_eq!(topup.status, TopupStatus::Pending);
    h.commerce
        .pay_payment_intent("alice", &topup.intent_id)
        .await
        .expect("pay");
    let topup = h
        .commerce
        .confirm_topup("alice", &topup.id)
        .await
        .expect("confirm");
    assert_eq!(topup.status, TopupStatus::Succeeded);
    let balance = h
        .commerce
        .wallet_balance("alice", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(balance.total(), cny(5_000));
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn withdrawal_timeout_keeps_funds_held_then_recovers_without_double_pay() {
    let h = harness();
    fund(&h, "alice", 10_000).await;
    h.handle.fail_next_payout(ProviderError::Timeout);
    let error = h
        .commerce
        .request_withdrawal("alice", cny(10_000), "acct-1", "wd-1")
        .await
        .expect_err("timeout");
    assert!(matches!(error, CommerceError::ProviderTimeout));

    let held = h
        .commerce
        .wallet_balance("alice", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(held.locked_minor, 10_000);
    assert_eq!(held.available_minor, 0);

    let pending = h
        .commerce
        .request_withdrawal("alice", cny(10_000), "acct-1", "wd-1")
        .await
        .expect("idempotent retry");
    assert_eq!(pending.status, WithdrawalStatus::Processing);
    let withdrawal = h
        .commerce
        .refresh_withdrawal("alice", &pending.id)
        .await
        .expect("refresh");
    assert_eq!(withdrawal.status, WithdrawalStatus::Paid);
    let balance = h
        .commerce
        .wallet_balance("alice", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(balance.total_minor, 0);
    assert_eq!(balance.locked_minor, 0);

    let retry = h
        .commerce
        .request_withdrawal("alice", cny(10_000), "acct-1", "wd-1")
        .await
        .expect("retry");
    assert_eq!(retry.id, withdrawal.id);
    let payouts = h
        .handle
        .statement()
        .into_iter()
        .filter(|row| row.kind == StatementKind::Payout)
        .count();
    assert_eq!(payouts, 1, "must not pay twice");
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn rejected_withdrawal_releases_the_hold() {
    let h = harness();
    fund(&h, "bob", 5_000).await;
    h.handle.fail_next_payout(ProviderError::Rejected);
    assert!(matches!(
        h.commerce
            .request_withdrawal("bob", cny(5_000), "acct-2", "wd-2")
            .await,
        Err(CommerceError::ProviderRejected)
    ));
    let balance = h
        .commerce
        .wallet_balance("bob", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(balance.available_minor, 5_000);
    let failed = h
        .commerce
        .withdrawal("bob", "missing")
        .await
        .expect_err("unknown");
    assert!(matches!(failed, CommerceError::NotFound));
}

#[tokio::test]
async fn partial_refunds_respect_the_cap_and_are_idempotent() {
    let h = harness();
    let (intent, _) = h
        .commerce
        .create_payment_intent(
            wxlike_commerce::payments::IntentDirection::Order,
            "buyer",
            "seller",
            cny(10_000),
            "pay-refund",
        )
        .await
        .expect("intent");
    h.commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("pay");

    let first = h
        .commerce
        .request_refund("seller", &intent.id, cny(3_000), "refund-1")
        .await
        .expect("partial refund");
    assert_eq!(first.status, RefundStatus::Succeeded);
    let again = h
        .commerce
        .request_refund("seller", &intent.id, cny(3_000), "refund-1")
        .await
        .expect("idempotent refund");
    assert_eq!(again.id, first.id);
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(seller.total(), cny(7_000));

    assert!(matches!(
        h.commerce
            .request_refund("seller", &intent.id, cny(7_001), "refund-too-much")
            .await,
        Err(CommerceError::BadInput(_))
    ));
    let rest = h
        .commerce
        .request_refund("seller", &intent.id, cny(7_000), "refund-2")
        .await
        .expect("rest refund");
    assert_eq!(rest.status, RefundStatus::Succeeded);
    let intent = h
        .commerce
        .payment_intent("buyer", &intent.id)
        .await
        .expect("intent");
    assert_eq!(intent.status, IntentStatus::Refunded);
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(seller.total_minor, 0);
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn reconciliation_flags_differences_and_requires_approval_to_adjust() {
    let h = harness();
    let (intent, _) = h
        .commerce
        .create_payment_intent(
            wxlike_commerce::payments::IntentDirection::Order,
            "buyer",
            "seller",
            cny(5_000),
            "recon-pay",
        )
        .await
        .expect("intent");
    h.commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("pay");

    let clean = h.commerce.run_reconciliation().await.expect("run");
    assert_eq!(clean.checked, 1);
    assert!(clean.exceptions.is_empty());

    h.handle.set_statement(vec![
        ProviderStatementRow {
            provider_ref: "ghost_ref".to_string(),
            kind: StatementKind::Payment,
            amount: cny(1_234),
        },
        ProviderStatementRow {
            provider_ref: intent.provider_ref.clone().expect("ref"),
            kind: StatementKind::Payment,
            amount: cny(5_000),
        },
    ]);
    let report = h
        .commerce
        .run_reconciliation()
        .await
        .expect("run with ghost");
    assert_eq!(report.exceptions.len(), 1);
    let ghost = &report.exceptions[0];
    assert_eq!(ghost.provider_ref, "ghost_ref");
    assert!(ghost.reason.contains("provider_only"));

    h.clock.advance(1_000);
    let resolved = h
        .commerce
        .resolve_exception("admin", &ghost.id, "AP-0001", "adj-1")
        .await
        .expect("approve");
    assert_eq!(resolved.status, "resolved");
    assert_eq!(resolved.approval_ref.as_deref(), Some("AP-0001"));
    assert!(resolved.journal_key.is_some());
    h.commerce
        .verify_books()
        .await
        .expect("balanced after adjustment");
    assert!(matches!(
        h.commerce
            .resolve_exception("admin", &ghost.id, "AP-0002", "adj-2")
            .await,
        Err(CommerceError::Conflict(_))
    ));
    h.handle.clear_statement_override();
}

#[test]
fn sandbox_and_live_provider_modes_cannot_mix() {
    use wxlike_commerce::{CommerceConfig, FundClass};
    let mut config = CommerceConfig::sandbox(b"webhook".to_vec());
    config.fund_class = FundClass::Real;
    assert!(config.validate().is_err());
    let live = CommerceConfig::live(FundClass::Real, "prod/pay");
    assert!(live.validate().is_err(), "webhook secret still unresolved");
}

#[tokio::test]
async fn payout_status_override_is_still_reported() {
    let h = harness();
    fund(&h, "carol", 2_000).await;
    h.handle.set_payout_status(ProviderPayoutStatus::Submitted);
    let window = h
        .commerce
        .request_withdrawal("carol", cny(2_000), "acct-3", "wd-3")
        .await
        .expect("submitted");
    assert_eq!(window.status, WithdrawalStatus::Processing);
    let provider_ref = window.provider_ref.clone().expect("provider ref");
    h.handle
        .force_payout_status(&provider_ref, ProviderPayoutStatus::Paid);
    let paid = h
        .commerce
        .refresh_withdrawal("carol", &window.id)
        .await
        .expect("paid");
    assert_eq!(paid.status, WithdrawalStatus::Paid);
    h.commerce.verify_books().await.expect("balanced");
}

/// #654 CRITICAL 3：不同 business_key 的并发退款不得绕过在途预占超额退款。
/// 意图 10,000，两任务各退 6,000：第一笔 processing 行预占 6,000 后，第二笔
/// 必须在额度检查处被拒（available = 10,000 - 0 成功 - 6,000 在途 = 4,000），
/// 供应商只收到一次退款。
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_refunds_different_keys_cannot_exceed_intent() {
    let h = harness();
    let (intent, _) = h
        .commerce
        .create_payment_intent(
            wxlike_commerce::payments::IntentDirection::Order,
            "buyer",
            "seller",
            cny(10_000),
            "pay-race",
        )
        .await
        .expect("intent");
    h.commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("pay");

    let commerce = h.commerce.clone();
    let intent_id = intent.id.clone();
    let mut handles = Vec::new();
    for i in 0..2 {
        let commerce = commerce.clone();
        let intent_id = intent_id.clone();
        handles.push(tokio::spawn(async move {
            commerce
                .request_refund(
                    "seller",
                    &intent_id,
                    cny(6_000),
                    &format!("refund-race-{i}"),
                )
                .await
        }));
    }
    let mut results: Vec<Result<Refund, CommerceError>> = Vec::new();
    for handle in handles {
        results.push(handle.await.unwrap());
    }

    let ok = results.iter().filter(|r| r.is_ok()).count();
    let rejected = results.iter().filter(|r| r.is_err()).count();
    assert_eq!(ok, 1, "恰好一笔退款被受理");
    assert_eq!(rejected, 1, "另一笔必须被并发额度检查拒绝");
    assert!(
        results
            .iter()
            .find_map(|r| r.as_ref().err())
            .is_some_and(|e| matches!(e, CommerceError::BadInput(_))),
        "被拒原因应为超额 BadInput"
    );

    let provider_refunds = h
        .handle
        .statement()
        .into_iter()
        .filter(|row| row.kind == StatementKind::Refund)
        .count();
    assert_eq!(provider_refunds, 1, "供应商只退款一次");

    let updated = h
        .commerce
        .payment_intent("buyer", &intent.id)
        .await
        .expect("intent");
    assert_eq!(updated.refunded_minor, 6_000, "成功退款额不得超额");
    let seller = h
        .commerce
        .wallet_balance("seller", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(
        seller.total_minor, 4_000,
        "卖家只剩 4,000（10,000 - 6,000）"
    );
    h.commerce.verify_books().await.expect("balanced");
}

/// #654 CRITICAL 3：同一 business_key 的并发退款必须幂等收敛到同一退款单，
/// 供应商只退款一次（幂等重放不重复触发外部退款）。
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_refunds_same_business_key_are_idempotent() {
    let h = harness();
    let (intent, _) = h
        .commerce
        .create_payment_intent(
            wxlike_commerce::payments::IntentDirection::Order,
            "buyer",
            "seller",
            cny(10_000),
            "pay-race-same",
        )
        .await
        .expect("intent");
    h.commerce
        .pay_payment_intent("buyer", &intent.id)
        .await
        .expect("pay");

    let commerce = h.commerce.clone();
    let intent_id = intent.id.clone();
    let mut handles = Vec::new();
    for _ in 0..2 {
        let commerce = commerce.clone();
        let intent_id = intent_id.clone();
        handles.push(tokio::spawn(async move {
            commerce
                .request_refund("seller", &intent_id, cny(3_000), "refund-same-key")
                .await
        }));
    }
    let mut results: Vec<Result<Refund, CommerceError>> = Vec::new();
    for handle in handles {
        results.push(handle.await.unwrap());
    }

    assert!(results.iter().all(|r| r.is_ok()), "同键并发都应幂等成功");
    let ids: std::collections::HashSet<String> = results
        .iter()
        .map(|r| r.as_ref().expect("ok").id.clone())
        .collect();
    assert_eq!(ids.len(), 1, "同键必须返回同一退款单");

    let provider_refunds = h
        .handle
        .statement()
        .into_iter()
        .filter(|row| row.kind == StatementKind::Refund)
        .count();
    assert_eq!(provider_refunds, 1, "供应商退款仅一次");
    h.commerce.verify_books().await.expect("balanced");
}
