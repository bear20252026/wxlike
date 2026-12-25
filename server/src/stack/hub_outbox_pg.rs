//! Hub 投递任务（delivery_outbox）的原生 PostgreSQL 端口（M040）。
//!
//! SQLite 模式继续走 `wxlike_core::Store::delivery_outbox`（零回归）；PG 模式由
//! 组合根注入本适配器，`ensure_deliveries` / `pending_deliveries` / `mark_delivered`
//! 与后台清理全部使用共享 `PgPool` 上的纯 async SQL，多实例可见同一份投递状态。

use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use sqlx::postgres::PgPool;
use wxlike_net::DeliveryOutboxPort;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// M040 `hub_delivery_outbox` 适配器（与 `PgHistoryArchive` 复用同一个共享池）。
#[derive(Clone)]
pub struct PgDeliveryOutbox {
    pool: PgPool,
}

impl PgDeliveryOutbox {
    /// 复用已有共享池构造（组合根不新建池；PG 集成测试使用共享池直测）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl DeliveryOutboxPort for PgDeliveryOutbox {
    async fn ensure_deliveries(&self, msg_id: &str, recipients: &[String]) -> anyhow::Result<()> {
        if msg_id.is_empty() || recipients.is_empty() {
            return Ok(());
        }
        let now = now_ms();
        let mut tx = self.pool.begin().await?;
        for recipient in recipients {
            sqlx::query(
                "INSERT INTO hub_delivery_outbox(msg_id, recipient, state, attempts, created_at, updated_at)
                 VALUES ($1, $2, 'pending', 0, $3, $3)
                 ON CONFLICT(msg_id, recipient) DO NOTHING",
            )
            .bind(msg_id)
            .bind(recipient)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn pending_deliveries(&self, msg_id: &str) -> anyhow::Result<Vec<String>> {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT recipient FROM hub_delivery_outbox
              WHERE msg_id = $1 AND state = 'pending'
              ORDER BY created_at, recipient",
        )
        .bind(msg_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    async fn mark_delivered(&self, msg_id: &str, recipient: &str) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE hub_delivery_outbox
                SET state = 'delivered', attempts = attempts + 1, updated_at = $3
              WHERE msg_id = $1 AND recipient = $2",
        )
        .bind(msg_id)
        .bind(recipient)
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn prune_deliveries(&self, older_than_ms: i64) -> anyhow::Result<usize> {
        let cutoff = now_ms() - older_than_ms;
        let done = sqlx::query("DELETE FROM hub_delivery_outbox WHERE updated_at < $1")
            .bind(cutoff)
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected() as usize)
    }
}
