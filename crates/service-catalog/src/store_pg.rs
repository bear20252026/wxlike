//! #684 Stage 3B-3e：服务目录订单/报价/幂等键（[`OrderStore`]）的原生 PostgreSQL 实现。
//!
//! 与 [`crate::store::FileStore`] 逐语义对齐（表结构见 M036
//! `schema/proposals/G07/0001_catalog_orders.sql`）：
//!
//! * **报价**：`catalog_quotes` 一行一单，`insert_quote` 整行 UPSERT（与 FileStore
//!   原子覆盖写一致）；`get_quote` 读不到返回 `Expired`；`purge_expired` 按
//!   `expires_at_ms <= now` 批量删除，返回删除行数（DB 故障按 FileStore 口径吞成 0）。
//! * **订单**：`catalog_orders` 以 `order_id` 为主键，`save_order` 整行 UPSERT 做
//!   状态机覆盖写（`state` 带十态 CHECK，`events` 为 OrderEvent 历史 JSON 文本）；
//!   `get_order` / `find_order_by_quote` / `list_orders`（actor 隔离、updated_at 倒序）
//!   与 FileStore 同口径。
//! * **幂等**：`catalog_idem_records.idem_key` 主键是并发唯一赢的数据库兜底。
//!   `reserve_idem` 先 `INSERT ... ON CONFLICT DO NOTHING`：影响 1 行＝本次抢到执行权
//!   （`Ok(None)`）；影响 0 行＝抢输，在同一事务内 `SELECT ... FOR UPDATE` 读既有行——
//!   同键同请求且已定稿（`done_order_id` 非空）回放 `Ok(Some(order_id))`，换参或同键
//!   在途一律 `Conflict`，与 FileStore `reuse_idem_record` 判定完全一致。
//!   `commit_idem` UPSERT 定稿，`abort_idem` 幂等删除。
//!
//! ## 异步约束（#684 3B-3e 硬要求）
//!
//! 本模块是**纯 async sqlx 仓储**：server async 路径直接 `.await`，不引入
//! `block_on`、不创建独立 Tokio Runtime、不使用 `spawn_blocking`。
//! [`OrderStore`] trait 本身已是 `#[async_trait]`，无需同步桥。
//! [`crate::store::MemoryStore`] / [`crate::store::FileStore`] 保留给单元测试与
//! 本地文件后端，零回归。

use std::sync::Arc;

use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use sqlx::postgres::PgPool;
use sqlx::Row;

use crate::catalog::ServiceType;
use crate::error::{Result, ServiceError, ServiceErrorCode as Code};
use crate::order::{Order, OrderEvent, OrderState};
use crate::payment::RefundReceipt;
use crate::provider::ProviderReceipt;
use crate::quote::Quote;
use crate::store::OrderStore;

/// PG 订单仓储（多节点共享、崩溃恢复、幂等并发唯一赢）。
///
/// `Clone` 廉价（内部是 [`PgPool`] 连接池句柄）；server 组合根以
/// `Arc<PgOrderStore>` 注入 [`OrderStore`] trait 对象。
#[derive(Clone)]
pub struct PgOrderStore {
    pool: PgPool,
    _shared: Option<wxlike_pg_runtime::SharedPg>,
}

impl PgOrderStore {
    /// 连接 PG 并做一次 `SELECT 1` 探活；迁移由 `scripts/pg_apply_root_migrations.sh`
    /// （M036）与 CI 负责，仓储本身不内嵌迁移 runner（与 `PgOfflineStore` 同风格）。
    pub async fn open(url: &str) -> Result<Arc<Self>> {
        let shared = wxlike_pg_runtime::SharedPg::connect(url)
            .await
            .map_err(pg_err)?;
        Ok(Self::from_shared(shared))
    }

    /// 从组合根显式注入的共享句柄构造（同时持有运行时生命周期）。
    pub fn from_shared(shared: wxlike_pg_runtime::SharedPg) -> Arc<Self> {
        let pool = shared.pool().clone();
        Arc::new(Self {
            pool,
            _shared: Some(shared),
        })
    }

    /// 从已有连接池构造（调用方负责持有池所属的共享句柄/运行时）。
    pub fn from_pool(pool: PgPool) -> Arc<Self> {
        Arc::new(Self {
            pool,
            _shared: None,
        })
    }

    /// 连接池句柄（集成测试做直连播种/断言时使用；生产路径不需要）。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

#[async_trait]
impl OrderStore for PgOrderStore {
    async fn insert_quote(&self, quote: &Quote) -> Result<()> {
        let params = serde_json::to_string(&quote.params)
            .map_err(|_| internal_err("quote params encode"))?;
        sqlx::query(
            "INSERT INTO catalog_quotes \
             (quote_id, actor, service_id, kind, provider, region, params, quantity, \
              amount_minor, currency, terms_version, card_revision, created_at_ms, expires_at_ms) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) \
             ON CONFLICT (quote_id) DO UPDATE SET \
               actor = EXCLUDED.actor, service_id = EXCLUDED.service_id, kind = EXCLUDED.kind, \
               provider = EXCLUDED.provider, region = EXCLUDED.region, params = EXCLUDED.params, \
               quantity = EXCLUDED.quantity, amount_minor = EXCLUDED.amount_minor, \
               currency = EXCLUDED.currency, terms_version = EXCLUDED.terms_version, \
               card_revision = EXCLUDED.card_revision, created_at_ms = EXCLUDED.created_at_ms, \
               expires_at_ms = EXCLUDED.expires_at_ms",
        )
        .bind(&quote.quote_id)
        .bind(&quote.actor)
        .bind(&quote.service_id)
        .bind(service_kind_str(quote.kind))
        .bind(&quote.provider)
        .bind(&quote.region)
        .bind(params)
        .bind(quote.quantity as i64)
        .bind(quote.amount_minor)
        .bind(&quote.currency)
        .bind(&quote.terms_version)
        .bind(quote.card_revision as i64)
        .bind(quote.created_at_ms)
        .bind(quote.expires_at_ms)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(())
    }

    async fn get_quote(&self, quote_id: &str) -> Result<Quote> {
        let row = sqlx::query(
            "SELECT quote_id, actor, service_id, kind, provider, region, params, quantity, \
                    amount_minor, currency, terms_version, card_revision, created_at_ms, expires_at_ms \
               FROM catalog_quotes WHERE quote_id = $1",
        )
        .bind(quote_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(pg_err)?;
        match row {
            Some(row) => map_quote(&row),
            None => Err(ServiceError::new(
                Code::Expired,
                "quote not found or expired",
            )),
        }
    }

    async fn purge_expired(&self, now_ms: i64) -> usize {
        // 与 FileStore 一致：清扫失败不阻断服务（返回 0），下一轮再试。
        match sqlx::query("DELETE FROM catalog_quotes WHERE expires_at_ms <= $1")
            .bind(now_ms)
            .execute(&self.pool)
            .await
        {
            Ok(result) => usize::try_from(result.rows_affected()).unwrap_or(usize::MAX),
            Err(_) => 0,
        }
    }

    async fn save_order(&self, order: &Order) -> Result<()> {
        let receipt = encode_optional(&order.receipt)?;
        let refund = encode_optional(&order.refund)?;
        let events = serde_json::to_string(&order.events)
            .map_err(|_| internal_err("order events encode"))?;
        sqlx::query(
            "INSERT INTO catalog_orders \
             (order_id, actor, quote_id, service_id, kind, provider, provider_order_id, \
              amount_minor, currency, state, receipt, payment_id, refund, support_ticket, \
              events, created_at_ms, updated_at_ms) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17) \
             ON CONFLICT (order_id) DO UPDATE SET \
               actor = EXCLUDED.actor, quote_id = EXCLUDED.quote_id, service_id = EXCLUDED.service_id, \
               kind = EXCLUDED.kind, provider = EXCLUDED.provider, provider_order_id = EXCLUDED.provider_order_id, \
               amount_minor = EXCLUDED.amount_minor, currency = EXCLUDED.currency, state = EXCLUDED.state, \
               receipt = EXCLUDED.receipt, payment_id = EXCLUDED.payment_id, refund = EXCLUDED.refund, \
               support_ticket = EXCLUDED.support_ticket, events = EXCLUDED.events, \
               created_at_ms = EXCLUDED.created_at_ms, updated_at_ms = EXCLUDED.updated_at_ms",
        )
        .bind(&order.order_id)
        .bind(&order.actor)
        .bind(&order.quote_id)
        .bind(&order.service_id)
        .bind(service_kind_str(order.kind))
        .bind(&order.provider)
        .bind(&order.provider_order_id)
        .bind(order.amount_minor)
        .bind(&order.currency)
        .bind(order.state.as_str())
        .bind(receipt)
        .bind(&order.payment_id)
        .bind(refund)
        .bind(&order.support_ticket)
        .bind(events)
        .bind(order.created_at_ms)
        .bind(order.updated_at_ms)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(())
    }

    async fn get_order(&self, order_id: &str) -> Result<Option<Order>> {
        let row = sqlx::query(
            "SELECT order_id, actor, quote_id, service_id, kind, provider, provider_order_id, \
                    amount_minor, currency, state, receipt, payment_id, refund, support_ticket, \
                    events, created_at_ms, updated_at_ms \
               FROM catalog_orders WHERE order_id = $1",
        )
        .bind(order_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(pg_err)?;
        row.map(|row| map_order(&row)).transpose()
    }

    async fn find_order_by_quote(&self, actor: &str, quote_id: &str) -> Result<Option<Order>> {
        let row = sqlx::query(
            "SELECT order_id, actor, quote_id, service_id, kind, provider, provider_order_id, \
                    amount_minor, currency, state, receipt, payment_id, refund, support_ticket, \
                    events, created_at_ms, updated_at_ms \
               FROM catalog_orders WHERE actor = $1 AND quote_id = $2 \
               ORDER BY updated_at_ms DESC, order_id DESC LIMIT 1",
        )
        .bind(actor)
        .bind(quote_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(pg_err)?;
        row.map(|row| map_order(&row)).transpose()
    }

    async fn list_orders(&self, actor: &str) -> Result<Vec<Order>> {
        let rows = sqlx::query(
            "SELECT order_id, actor, quote_id, service_id, kind, provider, provider_order_id, \
                    amount_minor, currency, state, receipt, payment_id, refund, support_ticket, \
                    events, created_at_ms, updated_at_ms \
               FROM catalog_orders WHERE actor = $1 \
               ORDER BY updated_at_ms DESC, order_id DESC",
        )
        .bind(actor)
        .fetch_all(&self.pool)
        .await
        .map_err(pg_err)?;
        rows.iter().map(map_order).collect()
    }

    async fn reserve_idem(&self, key: &str, hash: &str) -> Result<Option<String>> {
        let now = now_ms();
        let mut tx = self.pool.begin().await.map_err(pg_err)?;
        // 并发唯一赢：主键冲突时 ON CONFLICT DO NOTHING 让输家影响 0 行；
        // 冲突事务未提交时这里会等待其提交/回滚，回滚则本 INSERT 成功（赢家）。
        let inserted = sqlx::query(
            "INSERT INTO catalog_idem_records \
             (idem_key, request_hash, done_order_id, created_at_ms, updated_at_ms) \
             VALUES ($1, $2, NULL, $3, $3) ON CONFLICT (idem_key) DO NOTHING",
        )
        .bind(key)
        .bind(hash)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(pg_err)?;
        if inserted.rows_affected() == 1 {
            tx.commit().await.map_err(pg_err)?;
            return Ok(None);
        }
        // 抢输：同事务 FOR UPDATE 锁定既有行，做回放/冲突判定（与 FileStore 一致）。
        let existing = sqlx::query(
            "SELECT request_hash, done_order_id FROM catalog_idem_records \
              WHERE idem_key = $1 FOR UPDATE",
        )
        .bind(key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(pg_err)?;
        tx.commit().await.map_err(pg_err)?;
        let Some(row) = existing else {
            // 唯一约束下 insert 0 行却读不到：只可能是并发 abort 刚删除；按内部错误
            // 让调用方重试，绝不假装抢到执行权（避免重复下单）。
            return Err(internal_err("idem record vanished"));
        };
        let existing_hash: String = row.get("request_hash");
        let done_order_id: Option<String> = row.get("done_order_id");
        if existing_hash != hash {
            return Err(conflict_err("idempotency key reused"));
        }
        match done_order_id {
            Some(order_id) => Ok(Some(order_id)),
            // 同键同请求但还没定稿＝有并发请求在途，按冲突处理（FileStore 同口径）。
            None => Err(conflict_err("idempotency key reused")),
        }
    }

    async fn commit_idem(&self, key: &str, hash: &str, order_id: &str) -> Result<()> {
        let now = now_ms();
        // 定稿覆盖在途记录：幂等定稿必须先于任何读取方看到结果（UPSERT 原子）。
        sqlx::query(
            "INSERT INTO catalog_idem_records \
             (idem_key, request_hash, done_order_id, created_at_ms, updated_at_ms) \
             VALUES ($1, $2, $3, $4, $4) \
             ON CONFLICT (idem_key) DO UPDATE SET \
               request_hash = EXCLUDED.request_hash, \
               done_order_id = EXCLUDED.done_order_id, \
               updated_at_ms = EXCLUDED.updated_at_ms",
        )
        .bind(key)
        .bind(hash)
        .bind(order_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(pg_err)?;
        Ok(())
    }

    async fn abort_idem(&self, key: &str) -> Result<()> {
        // 幂等删除：行不存在也算成功（与 FileStore remove_file NotFound 一致）。
        sqlx::query("DELETE FROM catalog_idem_records WHERE idem_key = $1")
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(pg_err)?;
        Ok(())
    }
}

// ---------------------------------------------------------------- 行映射

fn map_quote(row: &sqlx::postgres::PgRow) -> Result<Quote> {
    let kind = parse_service_kind(&row.get::<String, _>("kind"))?;
    let params_raw: String = row.get("params");
    let params: Value =
        serde_json::from_str(&params_raw).map_err(|_| internal_err("quote params corrupt"))?;
    Ok(Quote {
        quote_id: row.get("quote_id"),
        actor: row.get("actor"),
        service_id: row.get("service_id"),
        kind,
        provider: row.get("provider"),
        region: row.get("region"),
        params,
        quantity: i64_to_u32(row.get::<i64, _>("quantity"), "quote quantity overflow")?,
        amount_minor: row.get("amount_minor"),
        currency: row.get("currency"),
        terms_version: row.get("terms_version"),
        card_revision: i64_to_u64(
            row.get::<i64, _>("card_revision"),
            "quote revision overflow",
        )?,
        created_at_ms: row.get("created_at_ms"),
        expires_at_ms: row.get("expires_at_ms"),
    })
}

fn map_order(row: &sqlx::postgres::PgRow) -> Result<Order> {
    let kind = parse_service_kind(&row.get::<String, _>("kind"))?;
    let state = parse_order_state(&row.get::<String, _>("state"))?;
    let events_raw: String = row.get("events");
    let events: Vec<OrderEvent> =
        serde_json::from_str(&events_raw).map_err(|_| internal_err("order events corrupt"))?;
    let receipt = decode_optional::<ProviderReceipt>(row.get("receipt"), "order receipt corrupt")?;
    let refund = decode_optional::<RefundReceipt>(row.get("refund"), "order refund corrupt")?;
    Ok(Order {
        order_id: row.get("order_id"),
        actor: row.get("actor"),
        quote_id: row.get("quote_id"),
        service_id: row.get("service_id"),
        kind,
        provider: row.get("provider"),
        provider_order_id: row.get("provider_order_id"),
        amount_minor: row.get("amount_minor"),
        currency: row.get("currency"),
        state,
        receipt,
        payment_id: row.get("payment_id"),
        refund,
        support_ticket: row.get("support_ticket"),
        events,
        created_at_ms: row.get("created_at_ms"),
        updated_at_ms: row.get("updated_at_ms"),
    })
}

fn encode_optional<T: Serialize>(value: &Option<T>) -> Result<Option<String>> {
    match value {
        Some(inner) => Ok(Some(
            serde_json::to_string(inner).map_err(|_| internal_err("json encode"))?,
        )),
        None => Ok(None),
    }
}

fn decode_optional<T: DeserializeOwned>(raw: Option<String>, what: &str) -> Result<Option<T>> {
    match raw {
        Some(text) => Ok(Some(
            serde_json::from_str(&text).map_err(|_| internal_err(what))?,
        )),
        None => Ok(None),
    }
}

fn i64_to_u32(value: i64, what: &str) -> Result<u32> {
    u32::try_from(value).map_err(|_| internal_err(what))
}

fn i64_to_u64(value: i64, what: &str) -> Result<u64> {
    u64::try_from(value).map_err(|_| internal_err(what))
}

fn service_kind_str(kind: ServiceType) -> &'static str {
    match kind {
        ServiceType::MobileTopup => "mobile_topup",
        ServiceType::UtilityBill => "utility_bill",
        ServiceType::Donation => "donation",
        ServiceType::Travel => "travel",
        ServiceType::Hotel => "hotel",
        ServiceType::Movie => "movie",
        ServiceType::Medical => "medical",
        ServiceType::Retail => "retail",
        ServiceType::Game => "game",
    }
}

fn parse_service_kind(value: &str) -> Result<ServiceType> {
    Ok(match value {
        "mobile_topup" => ServiceType::MobileTopup,
        "utility_bill" => ServiceType::UtilityBill,
        "donation" => ServiceType::Donation,
        "travel" => ServiceType::Travel,
        "hotel" => ServiceType::Hotel,
        "movie" => ServiceType::Movie,
        "medical" => ServiceType::Medical,
        "retail" => ServiceType::Retail,
        "game" => ServiceType::Game,
        _ => return Err(internal_err("invalid service kind")),
    })
}

fn parse_order_state(value: &str) -> Result<OrderState> {
    Ok(match value {
        "created" => OrderState::Created,
        "paid" => OrderState::Paid,
        "fulfilling" => OrderState::Fulfilling,
        "fulfilled" => OrderState::Fulfilled,
        "cancelling" => OrderState::Cancelling,
        "cancelled" => OrderState::Cancelled,
        "refunding" => OrderState::Refunding,
        "refunded" => OrderState::Refunded,
        "failed" => OrderState::Failed,
        "pending_reconciliation" => OrderState::PendingReconciliation,
        _ => return Err(internal_err("invalid order state")),
    })
}

fn pg_err(err: sqlx::Error) -> ServiceError {
    ServiceError::new(
        Code::DependencyUnavailable,
        format!("catalog pg store: {err}"),
    )
}

fn internal_err(what: &str) -> ServiceError {
    ServiceError::new(Code::Internal, what)
}

fn conflict_err(what: &str) -> ServiceError {
    ServiceError::new(Code::Conflict, what)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    // 生产模块不内嵌 PG 集成测试：env-gated 真实 PG 测试位于
    // `server/tests/postgres_catalog_pg.rs`（由 pg_platform_tests.sh 的 server 段
    // 自动发现），避免 wxlike-service-catalog 测试目标在无 PG 环境下误连。
    #[test]
    fn store_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<super::PgOrderStore>();
    }
}
