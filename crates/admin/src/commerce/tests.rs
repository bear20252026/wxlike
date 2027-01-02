#![cfg(test)]

use std::sync::Arc;

use wxlike_commerce::{Currency, Money};
use wxlike_sqlstore::params;

use crate::audit::AuditLog;
use crate::auth::Role;
use crate::auth::StepUp;
use crate::error::AdminError;
use crate::read::now_ms;
use crate::store::Store;

use super::helpers::csv_cell;
use super::model::mask_payout;
use super::service::refund::RequestRefundInput;
use super::*;

async fn service() -> (
    CommerceService,
    Arc<wxlike_commerce::Commerce>,
    Store,
    wxlike_commerce::infrastructure::SandboxHandle,
) {
    let store = Store::open_memory().await.unwrap();
    let audit = AuditLog::new(store.clone());
    let (inner, handle) = wxlike_commerce::Commerce::sandbox_in_memory_with_handle().unwrap();
    let domain = Arc::new(inner);
    let svc = CommerceService::new(
        store.clone(),
        audit,
        domain.clone(),
        StepUp::new(store.clone()),
    );
    (svc, domain, store, handle)
}

async fn open_step_up(store: &Store, actor: &str) {
    store
        .conn()
        .execute(
            "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES (?1, ?2) \
         ON CONFLICT(account_id) DO UPDATE SET verified_at_ms = excluded.verified_at_ms",
            params![actor, now_ms()],
        )
        .await
        .unwrap();
}

async fn seed(
    svc: &CommerceService,
    domain: &wxlike_commerce::Commerce,
    merchant: &str,
    amount: i64,
) -> String {
    if svc
        .merchants()
        .await
        .unwrap()
        .iter()
        .all(|m| m.id != merchant)
    {
        svc.open_merchant(merchant, "测试商户", "6222 0000 1234 5678")
            .await
            .unwrap();
    }
    let key = format!("seed-{}", wxlike_platform::random_hex(8));
    let order = domain
        .create_order(
            "buyer",
            merchant,
            "quote",
            Money::from_minor(amount, Currency::CNY),
            &key,
        )
        .await
        .unwrap();
    domain
        .pay_order("buyer", &order.id, &format!("pay-{}", order.id))
        .await
        .unwrap();
    order.id
}

#[tokio::test]
async fn payout_details_are_masked() {
    assert_eq!(mask_payout("6222 0000 1234 5678"), "****5678");
    assert_eq!(mask_payout("123"), "***");
    let (svc, _d, _s, _h) = service().await;
    let m = svc
        .open_merchant("m1", "店铺", "6222000012345678")
        .await
        .unwrap();
    assert_eq!(m.payout_masked, "****5678");
    assert!(!serde_json::to_string(&m)
        .unwrap()
        .contains("6222000012345678"));
}

#[tokio::test]
async fn merchant_scope_hides_other_peoples_orders() {
    let (svc, domain, _s, _h) = service().await;
    let o1 = seed(&svc, &domain, "m1", 1_000).await;
    let _o2 = seed(&svc, &domain, "m2", 2_000).await;
    let all = svc
        .orders(&MerchantScope::All, &OrderFilter::default())
        .await
        .unwrap();
    assert_eq!(all.total, 2);
    let only = svc
        .orders(&MerchantScope::Only("m1".into()), &OrderFilter::default())
        .await
        .unwrap();
    assert_eq!(only.total, 1);
    assert_eq!(only.rows[0].id, o1);
    assert!(svc
        .order(
            &MerchantScope::Only("m1".into()),
            &all.rows.iter().find(|o| o.id != o1).unwrap().id
        )
        .await
        .unwrap()
        .is_none());
    let filtered = svc
        .orders(
            &MerchantScope::Only("m1".into()),
            &OrderFilter {
                merchant_id: Some("m2".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(filtered.total, 0);
}

#[tokio::test]
async fn refund_dual_approval_uses_real_commerce_and_idempotent() {
    let (svc, domain, store, _h) = service().await;
    let order = seed(&svc, &domain, "m1", 900_000).await;
    open_step_up(&store, "fin").await;
    open_step_up(&store, "root").await;
    let req = svc
        .request_refund(&RequestRefundInput {
            actor: "fin",
            role: Role::Finance,
            trace: "t",
            scope: &MerchantScope::All,
            order_id: &order,
            amount_cents: 600_000,
            reason: "重复扣款",
            idem: "r-1",
        })
        .await
        .unwrap();
    let a = svc
        .approve_refund("fin", Role::Finance, "t", &req.id, "同意")
        .await
        .unwrap();
    assert_eq!(a.state, "partially_approved");
    assert_eq!(
        domain
            .merchant_refund(&req.id)
            .await
            .unwrap()
            .unwrap()
            .apply_ref,
        ""
    );
    let err = svc
        .approve_refund("fin", Role::Finance, "t", &req.id, "再同意")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("两个不同的人"), "{err}");
    let b = svc
        .approve_refund("root", Role::Superadmin, "t", &req.id, "复核")
        .await
        .unwrap();
    assert_eq!(b.state, "approved");
    let first = domain
        .merchant_refund(&req.id)
        .await
        .unwrap()
        .unwrap()
        .apply_ref;
    assert!(!first.is_empty());
    let again = svc
        .approve_refund("root", Role::Superadmin, "t", &req.id, "复核")
        .await
        .unwrap();
    assert_eq!(again.state, "approved");
    assert_eq!(
        domain
            .merchant_refund(&req.id)
            .await
            .unwrap()
            .unwrap()
            .apply_ref,
        first
    );
    domain.verify_books().await.unwrap();
}

#[tokio::test]
async fn cumulative_refunds_cannot_exceed_the_order() {
    let (svc, domain, _s, _h) = service().await;
    let order = seed(&svc, &domain, "m1", 10_000).await;
    svc.request_refund(&RequestRefundInput {
        actor: "fin",
        role: Role::Finance,
        trace: "t",
        scope: &MerchantScope::All,
        order_id: &order,
        amount_cents: 8_000,
        reason: "第一笔",
        idem: "cum-1",
    })
    .await
    .unwrap();
    let err = svc
        .request_refund(&RequestRefundInput {
            actor: "fin",
            role: Role::Finance,
            trace: "t",
            scope: &MerchantScope::All,
            order_id: &order,
            amount_cents: 3_000,
            reason: "第二笔",
            idem: "cum-2",
        })
        .await
        .unwrap_err();
    assert!(err.to_string().contains("累计退款"), "{err}");
}

#[tokio::test]
async fn refund_request_is_idempotent() {
    let (svc, domain, _s, _h) = service().await;
    let order = seed(&svc, &domain, "m1", 5_000).await;
    let a = svc
        .request_refund(&RequestRefundInput {
            actor: "fin",
            role: Role::Finance,
            trace: "t",
            scope: &MerchantScope::All,
            order_id: &order,
            amount_cents: 1_000,
            reason: "少发",
            idem: "k",
        })
        .await
        .unwrap();
    let b = svc
        .request_refund(&RequestRefundInput {
            actor: "fin",
            role: Role::Finance,
            trace: "t",
            scope: &MerchantScope::All,
            order_id: &order,
            amount_cents: 1_000,
            reason: "少发",
            idem: "k",
        })
        .await
        .unwrap();
    assert_eq!(a.id, b.id);
    assert_eq!(svc.refunds().await.unwrap().len(), 1);
}

#[tokio::test]
async fn csv_export_blocks_formula_injection() {
    let (svc, domain, store, _h) = service().await;
    open_step_up(&store, "ops").await;
    let order = seed(&svc, &domain, "m1", 1_000).await;
    // 真实订单断言导出含表头与真实行；公式转义在 csv_cell 单测里覆盖。
    let csv = svc
        .export_orders(
            "ops",
            Role::Superadmin,
            "t",
            &MerchantScope::All,
            &OrderFilter::default(),
        )
        .await
        .unwrap();
    assert!(csv.starts_with("order_id,"), "{csv}");
    assert!(csv.contains(&order), "{csv}");
    assert_eq!(csv_cell("o1"), "o1");
    assert_eq!(csv_cell("a,b"), "\"a,b\"");
    assert_eq!(csv_cell("he said \"hi\""), "\"he said \"\"hi\"\"\"");
    assert_eq!(csv_cell("@SUM(1)"), "'@SUM(1)");
    assert_eq!(csv_cell("=cmd|'/c calc'!A1"), "'=cmd|'/c calc'!A1");
}

#[tokio::test]
async fn export_without_step_up_is_refused() {
    let (svc, domain, _s, _h) = service().await;
    let _ = seed(&svc, &domain, "m1", 1_000).await;
    let err = svc
        .export_orders(
            "ops",
            Role::Superadmin,
            "t",
            &MerchantScope::All,
            &OrderFilter::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AdminError::MfaRequired(_)), "{err:?}");
}

#[tokio::test]
async fn recon_diff_resolve_uses_real_exception_and_cannot_repeat() {
    let (svc, domain, store, handle) = service().await;
    open_step_up(&store, "ops").await;
    handle.set_statement(vec![wxlike_commerce::ProviderStatementRow {
        provider_ref: "ghost".into(),
        kind: wxlike_commerce::StatementKind::Payment,
        amount: Money::from_minor(100, Currency::CNY),
    }]);
    let run = domain.run_reconciliation().await.unwrap();
    let diff = run.exceptions[0].id.clone();
    let resolved = svc
        .resolve_diff("ops", Role::Finance, "t", &diff, "adjusted", "已补 1 元")
        .await
        .unwrap();
    assert_eq!(resolved.state, "adjusted");
    let err = svc
        .resolve_diff("ops", Role::Finance, "t2", &diff, "adjusted", "重复")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("不能重复处理"), "{err}");
    domain.verify_books().await.unwrap();
}

#[tokio::test]
async fn card_redeem_cannot_cross_merchants() {
    let (svc, domain, _s, _h) = service().await;
    let o1 = seed(&svc, &domain, "m1", 1_000).await;
    let o2 = seed(&svc, &domain, "m2", 1_000).await;
    let card = svc
        .issue_card("ops", Role::Finance, "t1", "m1", "满100减10", 1_000)
        .await
        .unwrap();
    let err = svc
        .redeem_card("ops", Role::Finance, "t2", &card.id, &o2)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("跨商户"), "{err}");
    assert_eq!(
        svc.redeem_card("ops", Role::Finance, "t3", &card.id, &o1)
            .await
            .unwrap(),
        1_000
    );
    assert!(svc
        .redeem_card("ops", Role::Finance, "t4", &card.id, &o1)
        .await
        .is_err());
}

#[tokio::test]
async fn no_parallel_admin_g14_tables_in_sqlite_migration() {
    let store = Store::open_memory().await.unwrap();
    let conn = store.conn();
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")
        .unwrap();
    let names: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .await
        .unwrap()
        .collect::<std::result::Result<Vec<_>, _>>()
        .unwrap();
    for old in [
        "g14_merchant",
        "g14_order",
        "g14_card",
        "g14_card_redeem",
        "g14_refund",
        "g14_recon_diff",
        "g14_review_item",
        "g14_mini_release",
        "g14_service_config",
    ] {
        assert!(
            !names.iter().any(|n| n == old),
            "admin schema 不应再有 {old}"
        );
    }
}
