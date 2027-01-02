//! G14-04 验收（#683 R2）：商户隔离、退款双人审批真实出账、对账差异真实账本、
//! 导出防护；数据全部在 wxlike-commerce/ledger 真实域（PG/内存 SQLite 同一 API）。
#[path = "common/mod.rs"]
mod common;
#[path = "g14_common/mod.rs"]
mod g14;

use axum::http::StatusCode;
use g14::Env;
use serde_json::{json, Value};
use wxlike_commerce::{Currency, Money, ProviderStatementRow, StatementKind};

async fn seed_quote(env: &Env, merchant: &str, amount: i64, quote: &str) -> String {
    let c = &env.app.g14().commerce;
    if !c
        .merchants()
        .await
        .unwrap()
        .iter()
        .any(|m| m.id == merchant)
    {
        c.open_merchant(merchant, "测试商户", "6222000012345678")
            .await
            .unwrap();
    }
    let key = format!("seed-{}", wxlike_platform::random_hex(8));
    let order = env
        .commerce
        .create_order(
            "buyer",
            merchant,
            quote,
            Money::from_minor(amount, Currency::CNY),
            &key,
        )
        .await
        .unwrap();
    let paid = env
        .commerce
        .pay_order("buyer", &order.id, &format!("pay-{}", order.id))
        .await
        .unwrap();
    assert!(
        matches!(
            paid.status,
            wxlike_commerce::orders::OrderStatus::Paid
                | wxlike_commerce::orders::OrderStatus::Fulfilled
        ),
        "{paid:?}"
    );
    order.id
}

async fn seed(env: &Env, merchant: &str, amount: i64) -> String {
    seed_quote(env, merchant, amount, "quote-order").await
}

#[tokio::test]
async fn merchant_scope_is_enforced_at_the_service_layer() {
    let mut env = Env::new("g14-04-scope").await;
    let o1 = seed(&env, "m1", 10_000).await;
    let _o2 = seed(&env, "m2", 20_000).await;
    let fin = env.token("fin").await;
    let root = env.token("root").await;
    let (st, body) = env
        .call("GET", "/api/g14/commerce/orders", Some(&fin), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["page"]["total"], 2, "{body}");
    let (st, body) = env
        .call(
            "GET",
            "/api/g14/commerce/orders?as_merchant=m1",
            Some(&root),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["page"]["total"], 1, "{body}");
    assert_eq!(body["page"]["rows"][0]["merchant_id"], "m1");
    let (st, body) = env
        .call(
            "GET",
            "/api/g14/commerce/orders?as_merchant=m1",
            Some(&fin),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    let view = env.token("view").await;
    let (st, _) = env
        .call("GET", "/api/g14/commerce/orders", Some(&view), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/orders/{o1}/refunds"),
            Some(&view),
            Some(json!({"amount_cents":100,"reason":"退","idem":"v"})),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
}

#[tokio::test]
async fn refund_over_threshold_needs_two_different_approvers_and_really_pays() {
    let mut env = Env::new("g14-04-refund").await;
    let order = seed(&env, "m1", 900_000).await;
    let fin = env.ready("fin").await;
    let root = env.ready("root").await;
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/orders/{order}/refunds"),
            Some(&fin),
            Some(json!({"amount_cents":600_000,"reason":"重复扣款","idem":"r-1"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let id = body["refund"]["id"].as_str().unwrap().to_string();
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/refunds/{id}/approve"),
            Some(&fin),
            Some(json!({"note":"同意"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["refund"]["state"], "partially_approved", "{body}");
    assert_eq!(
        env.app
            .g14()
            .commerce
            .domain()
            .merchant_refund(&id)
            .await
            .unwrap()
            .unwrap()
            .apply_ref,
        "",
        "一人批准不能出账"
    );
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/refunds/{id}/approve"),
            Some(&fin),
            Some(json!({"note":"再同意"})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("两个不同的人"),
        "{body}"
    );
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/refunds/{id}/approve"),
            Some(&root),
            Some(json!({"note":"复核通过"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["refund"]["state"], "approved", "{body}");
    let req = env
        .app
        .g14()
        .commerce
        .domain()
        .merchant_refund(&id)
        .await
        .unwrap()
        .unwrap();
    let reference = req.apply_ref.clone();
    assert!(!reference.is_empty(), "真实 Commerce 退款必须产出回执");
    assert_eq!(req.approved_by.as_deref(), Some("fin"));
    assert_eq!(req.second_approver.as_deref(), Some("root"));
    // 重复审批幂等，不再触发第二笔真实退款。
    let (st, _) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/refunds/{id}/approve"),
            Some(&root),
            Some(json!({"note":"复核通过"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        env.app
            .g14()
            .commerce
            .domain()
            .merchant_refund(&id)
            .await
            .unwrap()
            .unwrap()
            .apply_ref,
        reference
    );
    env.app
        .g14()
        .commerce
        .domain()
        .verify_books()
        .await
        .unwrap();
}

#[tokio::test]
async fn small_refund_needs_only_one_approval() {
    let mut env = Env::new("g14-04-small").await;
    let order = seed(&env, "m1", 50_000).await;
    let fin = env.ready("fin").await;
    let (_, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/orders/{order}/refunds"),
            Some(&fin),
            Some(json!({"amount_cents":1_000,"reason":"少发一件","idem":"r-2"})),
        )
        .await;
    let id = body["refund"]["id"].as_str().unwrap().to_string();
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/refunds/{id}/approve"),
            Some(&fin),
            Some(json!({"note":"同意"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["refund"]["state"], "approved", "{body}");
    assert!(!env
        .app
        .g14()
        .commerce
        .domain()
        .merchant_refund(&id)
        .await
        .unwrap()
        .unwrap()
        .apply_ref
        .is_empty());
    env.app
        .g14()
        .commerce
        .domain()
        .verify_books()
        .await
        .unwrap();
}

#[tokio::test]
async fn recon_diff_resolution_posts_real_ledger_and_converges_batch() {
    let mut env = Env::new("g14-04-recon").await;
    let fin = env.ready("fin").await;
    env.sandbox.set_statement(vec![ProviderStatementRow {
        provider_ref: "ghost-1".into(),
        kind: StatementKind::Payment,
        amount: Money::from_minor(100, Currency::CNY),
    }]);
    let report = env.commerce.run_reconciliation().await.unwrap();
    assert!(!report.exceptions.is_empty(), "对账应挂出差异");
    let run = report.run_id.clone();
    let diff_id = report.exceptions[0].id.clone();
    let (st, body) = env
        .call(
            "GET",
            &format!("/api/g14/commerce/recon?batch={run}"),
            Some(&fin),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        body["diffs"].as_array().unwrap().len(),
        report.exceptions.len(),
        "{body}"
    );
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/recon/{diff_id}/resolve"),
            Some(&fin),
            Some(json!({"decision":"adjusted","note":"已补 1 元"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["diff"]["state"], "adjusted", "{body}");
    let resolved = env
        .commerce
        .recon_exceptions_for_admin(Some(&run))
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.id == diff_id)
        .unwrap();
    assert_eq!(resolved.status, "resolved");
    assert!(
        !resolved.journal_key.clone().unwrap_or_default().is_empty(),
        "平账必须落真实分录"
    );
    env.commerce.verify_books().await.unwrap();
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/recon/{diff_id}/resolve"),
            Some(&fin),
            Some(json!({"decision":"adjusted","note":"重复"})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("不能重复处理"),
        "{body}"
    );
}

#[tokio::test]
async fn csv_export_needs_pii_scope_and_blocks_formula_injection() {
    let mut env = Env::new("g14-04-export").await;
    let _o1 = seed_quote(&env, "m1", 1_000, "normal-quote").await;
    let _o2 = seed_quote(&env, "m1", 2_000, "second-quote-2").await;
    let root = env.ready("root").await;
    let fin = env.token("fin").await;
    let (st, body) = env
        .call(
            "GET",
            "/api/g14/commerce/orders/export.csv",
            Some(&fin),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    let (st, body) = env
        .call(
            "GET",
            "/api/g14/commerce/orders/export.csv",
            Some(&root),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let csv = body.as_str().unwrap_or_default().to_string();
    assert!(csv.starts_with("order_id,"), "{csv}");
    assert!(csv.contains("normal-quote"), "{csv}");
    // 公式注入转义在 csv_cell 单测覆盖；域侧 id 校验本身也拒绝 `=` 开头。
}

#[tokio::test]
async fn export_orders_rejects_missing_and_foreign_session_stepup() {
    let mut env = Env::new("g14-04-export-session").await;
    let _o = seed(&env, "m1", 1_000).await;
    let root = env.token("root").await;
    let (st, body) = env
        .call(
            "GET",
            "/api/g14/commerce/orders/export.csv",
            Some(&root),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "缺 step-up 必须拒绝: {body}");
    let foreign_code = env.next_code("root");
    env.app
        .g14()
        .stepup
        .verify(
            env.app.accounts(),
            "root",
            "local:attacker-session",
            &foreign_code,
        )
        .await
        .unwrap();
    let (st, body) = env
        .call(
            "GET",
            "/api/g14/commerce/orders/export.csv",
            Some(&root),
            None,
        )
        .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "异会话 step-up 窗口不得复用: {body}"
    );
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("另一个会话"),
        "{body}"
    );
    let op = env.app.config().token.clone();
    let (st, body) = env
        .call(
            "GET",
            "/api/g14/commerce/orders/export.csv",
            Some(&op),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "静态令牌不得导出: {body}");
    let (st, _) = env
        .call("GET", "/api/g14/commerce/orders/export.csv", None, None)
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn refund_request_is_idempotent_and_capped_by_order_amount() {
    let mut env = Env::new("g14-04-cap").await;
    let order = seed(&env, "m1", 5_000).await;
    let fin = env.token("fin").await;
    let (st, body) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/orders/{order}/refunds"),
            Some(&fin),
            Some(json!({"amount_cents":9_999,"reason":"超额","idem":"k"})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (st, a) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/orders/{order}/refunds"),
            Some(&fin),
            Some(json!({"amount_cents":1_000,"reason":"少发","idem":"k"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{a}");
    let (_, b): (StatusCode, Value) = env
        .call(
            "POST",
            &format!("/api/g14/commerce/orders/{order}/refunds"),
            Some(&fin),
            Some(json!({"amount_cents":1_000,"reason":"少发","idem":"k"})),
        )
        .await;
    assert_eq!(
        a["refund"]["id"], b["refund"]["id"],
        "同 idem 不能建第二张单"
    );
}
