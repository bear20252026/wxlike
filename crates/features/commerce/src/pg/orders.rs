//! PostgreSQL 域实现（#684 3B-1d）：订单。
//!
//! 与 SQLite 版 [`crate::orders`] 逐方法等价：订单状态机、扣款前条件认领
//! CAS、支付互斥锁与幂等重放保持同一顺序；`commerce_orders` 与
//! `commerce_outbox` 写入在同一个 PG 事务内提交。
//!
//! 订单域本身不直接写 `ledger_*` 分录：`pay_order` 的资金动作委托 payments
//! 域（`create_payment_intent` / `pay_payment_intent`），与 SQLite 路径一致。

use std::sync::PoisonError;

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use wxlike_ledger::{Currency, Money};

use crate::orders::{Order, OrderStatus};
use crate::payments::{IntentDirection, IntentStatus, PaymentIntent};
use crate::Commerce;

use super::*;

const ORDER_SELECT_BY_ID: &str =
    "SELECT id, actor_id, payee_id, quote_ref, amount_minor, currency, status,
       payment_intent_id, provider_order_ref, created_at, updated_at
FROM commerce_orders WHERE id = $1";

const ORDER_SELECT_BY_KEY: &str =
    "SELECT id, actor_id, payee_id, quote_ref, amount_minor, currency, status,
       payment_intent_id, provider_order_ref, created_at, updated_at
FROM commerce_orders WHERE business_key = $1";

/// `commerce_orders` 行的 PG 解码结构（列顺序与 SQLite `scan` 一致）。
struct PgRawOrder {
    id: String,
    actor_id: String,
    payee_id: String,
    quote_ref: String,
    amount_minor: i64,
    currency: String,
    status: String,
    payment_intent_id: Option<String>,
    provider_order_ref: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl PgRawOrder {
    fn from_row(row: &PgRow) -> Result<Self> {
        Ok(Self {
            id: row.get("id"),
            actor_id: row.get("actor_id"),
            payee_id: row.get("payee_id"),
            quote_ref: row.get("quote_ref"),
            amount_minor: row.get("amount_minor"),
            currency: row.get("currency"),
            status: row.get("status"),
            payment_intent_id: row.get("payment_intent_id"),
            provider_order_ref: row.get("provider_order_ref"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
    }
}

fn pg_build(raw: PgRawOrder) -> Result<Order> {
    Ok(Order {
        id: raw.id,
        actor_id: raw.actor_id,
        payee_id: raw.payee_id,
        quote_ref: raw.quote_ref,
        amount: Money::from_minor(raw.amount_minor, Currency::parse(&raw.currency)?),
        status: OrderStatus::parse(&raw.status)?,
        payment_intent_id: raw.payment_intent_id,
        provider_order_ref: raw.provider_order_ref,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
    })
}

async fn pg_load(conn: &mut PgConnection, id: &str) -> Result<Option<Order>> {
    let row = sqlx::query(ORDER_SELECT_BY_ID)
        .bind(id)
        .fetch_optional(conn)
        .await?;
    row.map(|row| pg_build(PgRawOrder::from_row(&row)?))
        .transpose()
}

async fn pg_load_by_key(conn: &mut PgConnection, key: &str) -> Result<Option<(String, Order)>> {
    let row = sqlx::query(ORDER_SELECT_BY_KEY)
        .bind(key)
        .fetch_optional(conn)
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let raw = PgRawOrder::from_row(&row)?;
    let digest = store::digest_hex(&[
        &raw.actor_id,
        &raw.payee_id,
        &raw.quote_ref,
        &raw.amount_minor.to_string(),
        &raw.currency,
    ]);
    let order = pg_build(raw)?;
    Ok(Some((digest, order)))
}

/// 写 outbox 事件（与 SQLite `store::emit` 同 SQL，`?N` 改 `$N`）。
async fn pg_emit(
    conn: &mut PgConnection,
    entropy: &dyn crate::Entropy,
    event_type: &str,
    aggregate_id: &str,
    payload: &serde_json::Value,
    now: i64,
) -> Result<String> {
    let event_id = store::new_id(entropy);
    sqlx::query(
        "INSERT INTO commerce_outbox
            (event_id, aggregate_id, event_type, payload_json, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&event_id)
    .bind(aggregate_id)
    .bind(event_type)
    .bind(payload.to_string())
    .bind(now)
    .execute(conn)
    .await?;
    Ok(event_id)
}

impl PgBackend {
    /// 创建订单。订单本身不动钱。
    pub(crate) fn order_create(
        &self,
        commerce: &Commerce,
        actor: &str,
        payee: &str,
        quote_ref: &str,
        amount: Money,
        business_key: &str,
    ) -> Result<Order> {
        let digest = store::digest_hex(&[
            actor,
            payee,
            quote_ref,
            &amount.minor().to_string(),
            amount.currency().as_str(),
        ]);
        let scoped_key = format!("order:{business_key}");
        let now = commerce.now();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let loaded = pg_load_by_key(&mut *tx, &scoped_key).await?;
            if let Some(existing) = store::replay(loaded, &digest)? {
                return Ok(existing);
            }
            let id = store::new_id(commerce.entropy());
            sqlx::query(
                "INSERT INTO commerce_orders
                    (id, business_key, actor_id, payee_id, quote_ref, amount_minor, currency,
                     status, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, 'created', $8, $8)",
            )
            .bind(&id)
            .bind(&scoped_key)
            .bind(actor)
            .bind(payee)
            .bind(quote_ref)
            .bind(amount.minor())
            .bind(amount.currency().as_str())
            .bind(now)
            .execute(&mut *tx)
            .await?;
            pg_emit(
                &mut *tx,
                commerce.entropy(),
                "order.created",
                &id,
                &serde_json::json!({ "order_id": id, "quote_ref": quote_ref }),
                now,
            )
            .await?;
            let order = pg_load(&mut *tx, &id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(order)
        })
    }

    /// 支付订单。支付成功只把订单推进到 `paid`，不代替交付。
    pub(crate) fn order_pay(
        &self,
        commerce: &Commerce,
        actor: &str,
        order_id: &str,
        _business_key: &str,
    ) -> Result<Order> {
        // 与 SQLite 一致：进程内订单互斥锁在 block_on 之外获取，持锁顺序
        // order_payment_locks -> payments 域调用；不把 std 锁带进 async 块。
        let order_lock = commerce.order_payment_lock(order_id);
        let _serial = order_lock.lock().unwrap_or_else(PoisonError::into_inner);
        let order = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            pg_load(&mut conn, order_id)
                .await?
                .ok_or(CommerceError::NotFound)
        })?;
        if order.actor_id != actor {
            return Err(CommerceError::Forbidden);
        }
        match order.status {
            OrderStatus::Paid | OrderStatus::Fulfilled => return Ok(order),
            OrderStatus::Cancelled => {
                return Err(CommerceError::IllegalTransition(
                    "order is cancelled".into(),
                ))
            }
            OrderStatus::Created => {}
        }
        // 意图 business_key 按订单确定性派生（与 SQLite 相同）。
        let intent = match order.payment_intent_id.as_deref() {
            Some(intent_id) => commerce.payment_intent(actor, intent_id)?,
            None => {
                let (intent, _) = commerce.create_payment_intent(
                    IntentDirection::Order,
                    actor,
                    &order.payee_id,
                    order.amount,
                    &format!("order:{}:pay", order.id),
                )?;
                intent
            }
        };
        // 扣款前原子认领：若取消在此期间已提交，这里看到 cancelled 并直接报错，
        // 绝不调用 pay_payment_intent。
        if let Some(settled) = self.order_claim_payment(order_id, &intent.id, commerce.now())? {
            return Ok(settled);
        }
        let paid_intent = match commerce.pay_payment_intent(actor, &intent.id) {
            Ok(paid) => paid,
            Err(err) => {
                // 供应商失败/超时：释放预留回到可取消的 created，再原样上抛错误。
                self.order_release_claim(order_id, &intent.id, commerce.now())?;
                return Err(err);
            }
        };
        if paid_intent.status != IntentStatus::Succeeded {
            self.order_release_claim(order_id, &intent.id, commerce.now())?;
            let order = self.block_on(async {
                let mut conn = self.pool.acquire().await?;
                pg_load(&mut conn, order_id)
                    .await?
                    .ok_or(CommerceError::NotFound)
            })?;
            return Ok(order);
        }
        let now = commerce.now();
        self.order_confirm_paid(order_id, &intent.id, now)
    }

    /// 扣款前原子预留：把订单绑定到确定性支付意图（`payment_intent_id`），
    /// 使 `cancel_order` 的条件 UPDATE 失败。返回 `Some(order)` 表示订单已被
    /// 并发支付推进到 `paid`/`fulfilled`，本次无需再扣款。
    pub(crate) fn order_claim_payment(
        &self,
        order_id: &str,
        intent_id: &str,
        now: i64,
    ) -> Result<Option<Order>> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let order = pg_load(&mut *tx, order_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            match order.status {
                OrderStatus::Paid | OrderStatus::Fulfilled => {
                    tx.commit().await?;
                    return Ok(Some(order));
                }
                OrderStatus::Cancelled => {
                    return Err(CommerceError::IllegalTransition(
                        "order is cancelled".into(),
                    ));
                }
                OrderStatus::Created => {}
            }
            match order.payment_intent_id.as_deref() {
                Some(existing) if existing == intent_id => {
                    tx.commit().await?;
                    return Ok(None);
                }
                Some(_) => {
                    return Err(CommerceError::Conflict(
                        "order already has another payment intent".into(),
                    ));
                }
                None => {}
            }
            let changed = sqlx::query(
                "UPDATE commerce_orders
                 SET payment_intent_id = $1, updated_at = $2, version = version + 1
                 WHERE id = $3 AND status = 'created' AND payment_intent_id IS NULL",
            )
            .bind(intent_id)
            .bind(now)
            .bind(order_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if changed != 1 {
                let updated = pg_load(&mut *tx, order_id)
                    .await?
                    .ok_or(CommerceError::NotFound)?;
                if matches!(updated.status, OrderStatus::Paid | OrderStatus::Fulfilled) {
                    tx.commit().await?;
                    return Ok(Some(updated));
                }
                if updated.status == OrderStatus::Cancelled {
                    return Err(CommerceError::IllegalTransition(
                        "order is cancelled".into(),
                    ));
                }
                return Err(CommerceError::Conflict(
                    "order payment claim raced with another writer".into(),
                ));
            }
            tx.commit().await?;
            Ok(None)
        })
    }

    /// 支付未成功时释放本次预留：仅清空仍为 `created` 且绑定同一意图的订单，
    /// 绝不覆盖并发赢家。
    pub(crate) fn order_release_claim(
        &self,
        order_id: &str,
        intent_id: &str,
        now: i64,
    ) -> Result<()> {
        self.block_on(async {
            sqlx::query(
                "UPDATE commerce_orders
                 SET payment_intent_id = NULL, updated_at = $1, version = version + 1
                 WHERE id = $2 AND status = 'created' AND payment_intent_id = $3",
            )
            .bind(now)
            .bind(order_id)
            .bind(intent_id)
            .execute(&self.pool)
            .await?;
            Ok(())
        })
    }

    /// 支付成功后把订单 CAS 推进到 `paid`。并发已推进到 paid/fulfilled 时幂等
    /// 返回；订单已被取消等其它终态则显式冲突，不把取消单静默当已支付返回。
    pub(crate) fn order_confirm_paid(
        &self,
        order_id: &str,
        intent_id: &str,
        now: i64,
    ) -> Result<Order> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let changed = sqlx::query(
                "UPDATE commerce_orders
                 SET status = 'paid', payment_intent_id = $1, updated_at = $2,
                     version = version + 1
                 WHERE id = $3 AND status = 'created'
                   AND (payment_intent_id IS NULL OR payment_intent_id = $1)",
            )
            .bind(intent_id)
            .bind(now)
            .bind(order_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            let updated = pg_load(&mut *tx, order_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if changed != 1 {
                if matches!(updated.status, OrderStatus::Paid | OrderStatus::Fulfilled) {
                    tx.commit().await?;
                    return Ok(updated);
                }
                return Err(CommerceError::Conflict(
                    "order state changed before payment confirmation".into(),
                ));
            }
            tx.commit().await?;
            Ok(updated)
        })
    }

    /// 服务方确认交付完成。
    pub(crate) fn order_fulfil(
        &self,
        commerce: &Commerce,
        operator: &str,
        order_id: &str,
        provider_order_ref: &str,
    ) -> Result<Order> {
        let now = commerce.now();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let order = pg_load(&mut *tx, order_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if order.payee_id != operator {
                return Err(CommerceError::Forbidden);
            }
            match order.status {
                OrderStatus::Fulfilled => {
                    if order.provider_order_ref.as_deref() == Some(provider_order_ref) {
                        return Ok(order);
                    }
                    return Err(CommerceError::Conflict(
                        "order already fulfilled with another reference".into(),
                    ));
                }
                OrderStatus::Paid => {}
                _ => return Err(CommerceError::IllegalTransition("order is not paid".into())),
            }
            sqlx::query(
                "UPDATE commerce_orders
                 SET status = 'fulfilled', provider_order_ref = $1, updated_at = $2,
                     version = version + 1
                 WHERE id = $3 AND status = 'paid'",
            )
            .bind(provider_order_ref)
            .bind(now)
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
            pg_emit(
                &mut *tx,
                commerce.entropy(),
                "order.fulfilled",
                order_id,
                &serde_json::json!({ "order_id": order_id }),
                now,
            )
            .await?;
            let updated = pg_load(&mut *tx, order_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }

    /// 取消未支付订单；已支付订单走退款流程。
    pub(crate) fn order_cancel(
        &self,
        commerce: &Commerce,
        actor: &str,
        order_id: &str,
    ) -> Result<Order> {
        let now = commerce.now();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let order = pg_load(&mut *tx, order_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if order.actor_id != actor {
                return Err(CommerceError::Forbidden);
            }
            let changed = sqlx::query(
                "UPDATE commerce_orders
                 SET status = 'cancelled', updated_at = $1, version = version + 1
                 WHERE id = $2 AND status = 'created' AND payment_intent_id IS NULL",
            )
            .bind(now)
            .bind(order_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            let updated = pg_load(&mut *tx, order_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if changed == 1 {
                tx.commit().await?;
                return Ok(updated);
            }
            match updated.status {
                OrderStatus::Cancelled => {
                    // 并发取消已赢：幂等返回当前单。
                    tx.commit().await?;
                    Ok(updated)
                }
                OrderStatus::Paid | OrderStatus::Fulfilled => {
                    Err(CommerceError::IllegalTransition(
                        "paid or fulfilled orders must be refunded".into(),
                    ))
                }
                OrderStatus::Created if updated.payment_intent_id.is_some() => Err(
                    CommerceError::IllegalTransition("order payment is in progress".into()),
                ),
                OrderStatus::Created => Err(CommerceError::Conflict(
                    "order state changed before cancellation".into(),
                )),
            }
        })
    }

    /// 查询订单（买卖双方可见）。
    pub(crate) fn order_get(&self, viewer: &str, order_id: &str) -> Result<Order> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let order = pg_load(&mut conn, order_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if order.actor_id != viewer && order.payee_id != viewer {
                return Err(CommerceError::Forbidden);
            }
            Ok(order)
        })
    }

    /// 订单对应的支付意图（用于补偿/查账）。
    pub(crate) fn order_payment_get(
        &self,
        commerce: &Commerce,
        viewer: &str,
        order_id: &str,
    ) -> Result<Option<PaymentIntent>> {
        let order = commerce.order(viewer, order_id)?;
        match order.payment_intent_id {
            Some(intent_id) => commerce.payment_intent(viewer, &intent_id).map(Some),
            None => Ok(None),
        }
    }
}
