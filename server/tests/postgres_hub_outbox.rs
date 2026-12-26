//! M040 hub delivery_outbox 的 PG 原生端口真实集成测试。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行；缺失时 early-return（不计 ignored、不报错）。
//! 由 `ci/jobs/build/pg_platform_tests.sh` 自动发现 `postgres_` 前缀测试并纳管。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_net::DeliveryOutboxPort;
use wxlike_pg_runtime::SharedPg;
use wxlike_server::PgDeliveryOutbox;

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn unique_tag() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("huboutbox-{}-{nanos}", std::process::id())
}

#[tokio::test]
async fn postgres_hub_delivery_outbox_roundtrip() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 hub delivery_outbox PG 测试");
        return;
    };
    let shared = SharedPg::connect(&url).await.expect("shared pg connect");
    let outbox = PgDeliveryOutbox::from_pool(shared.pool().clone());
    let tag = unique_tag();
    let msg = format!("{tag}-msg");
    let rcpts = vec![format!("{tag}-u1"), format!("{tag}-u2")];

    outbox
        .ensure_deliveries(&msg, &rcpts)
        .await
        .expect("ensure deliveries");
    let mut pending = outbox.pending_deliveries(&msg).await.expect("pending");
    assert_eq!(pending, rcpts);

    outbox
        .mark_delivered(&msg, &rcpts[0])
        .await
        .expect("mark delivered");
    pending = outbox
        .pending_deliveries(&msg)
        .await
        .expect("pending after");
    assert_eq!(pending, vec![rcpts[1].clone()]);

    // 幂等重试不得把已送达收件人改回 pending。
    outbox
        .ensure_deliveries(&msg, &rcpts)
        .await
        .expect("ensure idempotent");
    pending = outbox
        .pending_deliveries(&msg)
        .await
        .expect("pending retry");
    assert_eq!(pending, vec![rcpts[1].clone()]);

    // 过期清理：把该测试行更新时间拨旧后 prune，必须删掉。
    sqlx::query(
        "UPDATE hub_delivery_outbox SET updated_at = updated_at - 100000 WHERE msg_id = $1",
    )
    .bind(&msg)
    .execute(shared.pool())
    .await
    .expect("age outbox rows");
    let removed = outbox
        .prune_deliveries(60_000)
        .await
        .expect("prune deliveries");
    assert!(removed >= 2, "prune 应删除至少两行测试数据：{removed}");

    sqlx::query("DELETE FROM hub_delivery_outbox WHERE msg_id = $1")
        .bind(&msg)
        .execute(shared.pool())
        .await
        .expect("cleanup outbox");
}
