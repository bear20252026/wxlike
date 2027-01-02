//! #684 3B-1d：commerce PostgreSQL 后端最小连真库冒烟。
//!
//! 单元/CI 门禁要求 `WXLIKE_TEST_PG_URL` 指向已迁移的 PostgreSQL；未设置时
//! early-return（CI 注入且 pg_platform_tests.sh 要求真实执行 > 0）。每次运行
//! 生成独立 actor / 幂等键，避免持久 PG 上重复运行互相干扰。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_commerce::infrastructure::sandbox::SandboxProvider;
use wxlike_commerce::testkit::{FixedEntropy, ManualClock, StaticMembership};
use wxlike_commerce::{Commerce, CommerceConfig, Currency, Money, Ports};

#[tokio::test]
async fn postgres_commerce_sandbox_credit_balance_statement_and_verify() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        return;
    };
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let actor = format!("pg-smoke-{suffix}");
    let provider = SandboxProvider::new();
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let membership = Arc::new(StaticMembership::new());
    let ports = Ports::new(Arc::new(provider), membership)
        .with_clock_entropy(clock, Arc::new(FixedEntropy::default()));
    let commerce = Commerce::open_pg(
        &url,
        CommerceConfig::sandbox(b"webhook-secret".to_vec()),
        ports,
    )
    .await
    .expect("open commerce on pg");

    let amount = Money::from_minor(12_345, Currency::CNY);
    let first = commerce
        .sandbox_credit(&actor, amount, &format!("pg-smoke:{suffix}:grant"))
        .await
        .expect("pg sandbox credit");
    assert_eq!(first.total_minor, 12_345);
    assert_eq!(first.available_minor, 12_345);
    assert_eq!(first.locked_minor, 0);

    let again = commerce
        .sandbox_credit(&actor, amount, &format!("pg-smoke:{suffix}:grant"))
        .await
        .expect("pg sandbox credit replay");
    assert_eq!(again.total_minor, 12_345);

    let balance = commerce
        .wallet_balance(&actor, Currency::CNY)
        .await
        .expect("pg balance");
    assert_eq!(balance.total_minor, 12_345);

    let page = commerce
        .wallet_statement(&actor, Currency::CNY, None, 20)
        .await
        .expect("pg statement");
    assert_eq!(page.items.len(), 1);
    assert!(!page.has_more);

    commerce.verify_books().await.expect("pg books balance");
}
