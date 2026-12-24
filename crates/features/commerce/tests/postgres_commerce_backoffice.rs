//! #683 R2：commerce 后台真实域 API 的 PostgreSQL 集成验证。
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_commerce::backoffice::OrderQuery;
use wxlike_commerce::infrastructure::sandbox::SandboxProvider;
use wxlike_commerce::testkit::{FixedEntropy, ManualClock, StaticMembership};
use wxlike_commerce::{Commerce, CommerceConfig, Currency, Money, Ports};

#[test]
fn postgres_backoffice_merchant_card_order_refund_and_ledger() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let merchant_id = format!("pg-m-{suffix}");
    let quote = format!("pg-q-{suffix}");
    let provider = SandboxProvider::new();
    let ports = Ports::new(Arc::new(provider), Arc::new(StaticMembership::new()))
        .with_clock_entropy(
            Arc::new(ManualClock::new(1_700_000_000_000)),
            Arc::new(FixedEntropy::default()),
        );
    let commerce = Commerce::open_pg(
        &url,
        CommerceConfig::sandbox(b"webhook-secret".to_vec()),
        ports,
    )
    .expect("open commerce pg");

    let merchant = commerce
        .open_merchant(&merchant_id, "PG 测试商户", "****1234")
        .expect("open merchant pg");
    assert_eq!(merchant.id, merchant_id);
    assert!(commerce
        .merchants()
        .expect("list merchants pg")
        .iter()
        .any(|m| m.id == merchant_id));

    let card = commerce
        .issue_merchant_card(&merchant_id, "满100减10", 1000)
        .expect("issue card pg");
    assert_eq!(
        commerce
            .merchant_cards(Some(&merchant_id))
            .expect("cards pg")
            .len(),
        1
    );

    let order = commerce
        .create_order(
            "pg-buyer",
            &merchant_id,
            &quote,
            Money::from_minor(5_000, Currency::CNY),
            &format!("bk-{suffix}"),
        )
        .expect("create order pg");
    commerce
        .pay_order("pg-buyer", &order.id, &format!("pay-{suffix}"))
        .expect("pay order pg");
    let page = commerce
        .merchant_orders(&OrderQuery {
            scope_merchant: Some(merchant_id.clone()),
            merchant_id: None,
            state: None,
            limit: 10,
            offset: 0,
        })
        .expect("orders pg");
    assert!(
        page.rows.iter().any(|o| o.id == order.id),
        "真实订单必须出现在后台投影: {page:?}"
    );
    let other = commerce
        .merchant_orders(&OrderQuery {
            scope_merchant: Some("pg-other".into()),
            merchant_id: None,
            state: None,
            limit: 10,
            offset: 0,
        })
        .expect("scoped orders pg");
    assert!(other.rows.iter().all(|o| o.id != order.id));

    let redeem = commerce
        .redeem_merchant_card(&card.id, &order.id)
        .expect("redeem card pg");
    assert_eq!(redeem.entitlement_id, card.id);

    let req = commerce
        .request_merchant_refund(
            "pg-fin",
            &order.id,
            1_000,
            "少发一件",
            &format!("idem-{suffix}"),
        )
        .expect("request refund pg");
    assert_eq!(req.state, "pending");
    let approval = commerce
        .approve_merchant_refund("pg-fin", &req.id, false, "同意")
        .expect("approve refund pg");
    assert_eq!(approval.request.state, "approved");
    let stored = commerce
        .merchant_refund(&req.id)
        .expect("load refund pg")
        .unwrap();
    assert!(
        !stored.apply_ref.is_empty(),
        "退款必须经 Commerce::request_refund 真出账"
    );
    commerce.verify_books().expect("pg books balance");
}
