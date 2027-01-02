//! #683 R2 返工：双人退款阈值由 `wxlike-commerce` 域按金额强制，域级 API 无法绕过。
use wxlike_commerce::backoffice::DUAL_APPROVAL_THRESHOLD_CENTS;
use wxlike_commerce::{Commerce, Currency, Money};

fn sandbox() -> Commerce {
    Commerce::sandbox_in_memory_with_handle()
        .expect("sandbox commerce")
        .0
}

async fn paid_order(commerce: &Commerce, merchant: &str, amount: i64) -> String {
    commerce
        .open_merchant(merchant, "域测试商户", "****1234")
        .await
        .expect("open merchant");
    let order = commerce
        .create_order(
            "buyer",
            merchant,
            "quote",
            Money::from_minor(amount, Currency::CNY),
            &format!("bk-{}", order_suffix()),
        )
        .await
        .expect("create order");
    commerce
        .pay_order("buyer", &order.id, &format!("pay-{}", order.id))
        .await
        .expect("pay order");
    order.id
}

fn order_suffix() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos()
        .to_string()
}

#[tokio::test]
async fn high_value_refund_requires_two_distinct_approvers_at_domain_level() {
    let commerce = sandbox();
    let amount = DUAL_APPROVAL_THRESHOLD_CENTS + 1;
    let order = paid_order(&commerce, "m-dual", amount).await;
    let req = commerce
        .request_merchant_refund("fin-1", &order, amount, "大额退款", "idem-dual")
        .await
        .expect("request refund");
    let first = commerce
        .approve_merchant_refund("fin-1", &req.id, "第一审批")
        .await
        .expect("first approval");
    assert!(first.dual_required, "域必须按金额判定双人审批");
    assert_eq!(first.request.state, "partially_approved");
    assert!(first.reference.is_empty(), "双人未齐不得出账");
    let err = commerce
        .approve_merchant_refund("fin-1", &req.id, "同人再批")
        .await
        .expect_err("同一审批人第二次审批必须失败");
    assert!(err.to_string().contains("两个不同的人"), "{err}");
    let second = commerce
        .approve_merchant_refund("root-2", &req.id, "第二审批")
        .await
        .expect("second approval");
    assert_eq!(second.request.state, "approved");
    assert!(!second.reference.is_empty(), "双人齐后必须真实出账");
    commerce.verify_books().await.expect("books balance");
}

#[tokio::test]
async fn below_threshold_refund_is_single_approver() {
    let commerce = sandbox();
    let order = paid_order(&commerce, "m-single", 1_000).await;
    let req = commerce
        .request_merchant_refund("fin-1", &order, 1_000, "小额退款", "idem-single")
        .await
        .expect("request refund");
    let approved = commerce
        .approve_merchant_refund("fin-1", &req.id, "单审批")
        .await
        .expect("single approval");
    assert!(!approved.dual_required);
    assert_eq!(approved.request.state, "approved");
    assert!(!approved.reference.is_empty());
    commerce.verify_books().await.expect("books balance");
}
