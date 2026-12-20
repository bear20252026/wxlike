//! 订单：支付成功与交付成功是两个状态，不互相代签。

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use wxlike_ledger::{Currency, Money};

use crate::error::{CommerceError, Result};
use crate::payments::{IntentDirection, IntentStatus, PaymentIntent};
use crate::store;
use crate::Commerce;

/// 订单状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderStatus {
    Created,
    Paid,
    Fulfilled,
    Cancelled,
}

impl OrderStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Paid => "paid",
            Self::Fulfilled => "fulfilled",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "created" => Ok(Self::Created),
            "paid" => Ok(Self::Paid),
            "fulfilled" => Ok(Self::Fulfilled),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(CommerceError::BadInput("stored order status".into())),
        }
    }
}

/// 订单。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub id: String,
    pub actor_id: String,
    pub payee_id: String,
    pub quote_ref: String,
    pub amount: Money,
    pub status: OrderStatus,
    pub payment_intent_id: Option<String>,
    pub provider_order_ref: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Commerce {
    /// 创建订单。订单本身不动钱。
    ///
    /// # Errors
    /// 参数非法、金额超限、幂等键冲突或存储失败。
    pub fn create_order(
        &self,
        actor: &str,
        payee: &str,
        quote_ref: &str,
        amount: Money,
        business_key: &str,
    ) -> Result<Order> {
        store::validate_id("actor", actor)?;
        store::validate_id("payee", payee)?;
        store::validate_id("quote", quote_ref)?;
        store::validate_key(business_key)?;
        store::check_limit(amount, self.config.max_payment_minor)?;
        if actor == payee {
            return Err(CommerceError::BadInput(
                "buyer and merchant must differ".into(),
            ));
        }
        let digest = store::digest_hex(&[
            actor,
            payee,
            quote_ref,
            &amount.minor().to_string(),
            amount.currency().as_str(),
        ]);
        let scoped_key = format!("order:{business_key}");
        let now = self.now();
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(existing) = store::replay(load_by_key(&tx, &scoped_key)?, &digest)? {
            return Ok(existing);
        }
        let id = store::new_id(self.entropy());
        insert_order(
            &tx,
            self,
            &InsertOrderInput {
                id: &id,
                scoped_key: &scoped_key,
                actor,
                payee,
                quote_ref,
                amount,
                now,
            },
        )?;
        let order = load(&tx, &id)?.ok_or(CommerceError::NotFound)?;
        tx.commit()?;
        Ok(order)
    }

    /// 支付订单。支付成功只把订单推进到 `paid`，不代替交付。
    ///
    /// # Errors
    /// 无权支付、订单已取消或供应商失败。
    pub fn pay_order(&self, actor: &str, order_id: &str, business_key: &str) -> Result<Order> {
        store::validate_key(business_key)?;
        let order = {
            let conn = self.lock();
            load(&conn, order_id)?.ok_or(CommerceError::NotFound)?
        };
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
        // 意图 business_key 按订单确定性派生（不再用调用方传入的一次性 key 拼接）：
        // 并发支付同一订单时，create_payment_intent 的 `intent:{key}` 幂等重放会
        // 收敛到同一意图，避免不同 business_key 各建一张重复支付单。
        let intent = match order.payment_intent_id.as_deref() {
            Some(intent_id) => self.payment_intent(actor, intent_id)?,
            None => {
                let (intent, _) = self.create_payment_intent(
                    IntentDirection::Order,
                    actor,
                    &order.payee_id,
                    order.amount,
                    &format!("order:{}:pay", order.id),
                )?;
                intent
            }
        };
        let intent = self.pay_payment_intent(actor, &intent.id)?;
        if intent.status != IntentStatus::Succeeded {
            return Ok(order);
        }
        let now = self.now();
        self.confirm_order_paid(order_id, &intent.id, now)
    }

    /// 支付成功后把订单 CAS 推进到 `paid`。并发已推进到 paid/fulfilled 时幂等
    /// 返回；订单已被取消等其它终态则显式冲突，不把取消单静默当已支付返回。
    fn confirm_order_paid(&self, order_id: &str, intent_id: &str, now: i64) -> Result<Order> {
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE commerce_orders
             SET status = 'paid', payment_intent_id = ?1, updated_at = ?2,
                 version = version + 1
             WHERE id = ?3 AND status = 'created'",
            params![intent_id, now, order_id],
        )?;
        let updated = load(&tx, order_id)?.ok_or(CommerceError::NotFound)?;
        if changed != 1 {
            if matches!(updated.status, OrderStatus::Paid | OrderStatus::Fulfilled) {
                tx.commit()?;
                return Ok(updated);
            }
            return Err(CommerceError::Conflict(
                "order state changed before payment confirmation".into(),
            ));
        }
        tx.commit()?;
        Ok(updated)
    }

    /// 服务方确认交付完成。
    ///
    /// # Errors
    /// 无权操作、订单未支付、单号非法或状态不允许。
    pub fn fulfil_order(
        &self,
        operator: &str,
        order_id: &str,
        provider_order_ref: &str,
    ) -> Result<Order> {
        store::validate_id("operator", operator)?;
        store::validate_id("provider_ref", provider_order_ref)?;
        let now = self.now();
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let order = load(&tx, order_id)?.ok_or(CommerceError::NotFound)?;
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
        tx.execute(
            "UPDATE commerce_orders
             SET status = 'fulfilled', provider_order_ref = ?1, updated_at = ?2,
                 version = version + 1
             WHERE id = ?3 AND status = 'paid'",
            params![provider_order_ref, now, order_id],
        )?;
        store::emit(
            &tx,
            self.entropy(),
            "order.fulfilled",
            order_id,
            &serde_json::json!({ "order_id": order_id }),
            now,
        )?;
        let updated = load(&tx, order_id)?.ok_or(CommerceError::NotFound)?;
        tx.commit()?;
        Ok(updated)
    }

    /// 取消未支付订单；已支付订单走退款流程。
    ///
    /// 状态迁移是原子条件更新（#669 #17）：`created -> cancelled` 带
    /// `WHERE status='created'` 并校验影响行数。并发支付/交付/另一路取消抢先
    /// 推进时，0 行更新按回读终态分类——已取消幂等返回，已支付/已交付报
    /// `IllegalTransition`，绝不把 0 行更新当成功再回读返回（旧实现会把并发
    /// 已支付的订单静默当成取消成功）。
    ///
    /// # Errors
    /// 无权取消、订单已支付/已交付或状态竞争失败。
    pub fn cancel_order(&self, actor: &str, order_id: &str) -> Result<Order> {
        let now = self.now();
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let order = load(&tx, order_id)?.ok_or(CommerceError::NotFound)?;
        if order.actor_id != actor {
            return Err(CommerceError::Forbidden);
        }
        let changed = tx.execute(
            "UPDATE commerce_orders
             SET status = 'cancelled', updated_at = ?1, version = version + 1
             WHERE id = ?2 AND status = 'created'",
            params![now, order_id],
        )?;
        let updated = load(&tx, order_id)?.ok_or(CommerceError::NotFound)?;
        if changed == 1 {
            tx.commit()?;
            return Ok(updated);
        }
        match updated.status {
            OrderStatus::Cancelled => {
                // 并发取消已赢：幂等返回当前单。
                tx.commit()?;
                Ok(updated)
            }
            OrderStatus::Paid | OrderStatus::Fulfilled => Err(CommerceError::IllegalTransition(
                "paid or fulfilled orders must be refunded".into(),
            )),
            OrderStatus::Created => Err(CommerceError::Conflict(
                "order state changed before cancellation".into(),
            )),
        }
    }

    /// 查询订单（买卖双方可见）。
    ///
    /// # Errors
    /// 不存在或无权查看。
    pub fn order(&self, viewer: &str, order_id: &str) -> Result<Order> {
        store::validate_id("viewer", viewer)?;
        let conn = self.lock();
        let order = load(&conn, order_id)?.ok_or(CommerceError::NotFound)?;
        if order.actor_id != viewer && order.payee_id != viewer {
            return Err(CommerceError::Forbidden);
        }
        Ok(order)
    }

    /// 订单对应的支付意图（用于补偿/查账）。
    ///
    /// # Errors
    /// 不存在或无权查看。
    pub fn order_payment(&self, viewer: &str, order_id: &str) -> Result<Option<PaymentIntent>> {
        let order = self.order(viewer, order_id)?;
        match order.payment_intent_id {
            Some(intent_id) => self.payment_intent(viewer, &intent_id).map(Some),
            None => Ok(None),
        }
    }
}

fn load(conn: &Connection, id: &str) -> Result<Option<Order>> {
    let raw = conn
        .query_row(
            "SELECT id, actor_id, payee_id, quote_ref, amount_minor, currency, status,
                    payment_intent_id, provider_order_ref, created_at, updated_at
             FROM commerce_orders WHERE id = ?1",
            params![id],
            scan,
        )
        .optional()?;
    raw.map(build).transpose()
}

fn load_by_key(conn: &Connection, key: &str) -> Result<Option<(String, Order)>> {
    let raw = conn
        .query_row(
            "SELECT id, actor_id, payee_id, quote_ref, amount_minor, currency, status,
                    payment_intent_id, provider_order_ref, created_at, updated_at
             FROM commerce_orders WHERE business_key = ?1",
            params![key],
            scan,
        )
        .optional()?;
    raw.map(|raw| {
        let digest = store::digest_hex(&[
            &raw.actor_id,
            &raw.payee_id,
            &raw.quote_ref,
            &raw.amount_minor.to_string(),
            &raw.currency,
        ]);
        Ok((digest, build(raw)?))
    })
    .transpose()
}

/// 落订单并发 created 事件；订单本身不动钱。
struct InsertOrderInput<'a> {
    id: &'a str,
    scoped_key: &'a str,
    actor: &'a str,
    payee: &'a str,
    quote_ref: &'a str,
    amount: Money,
    now: i64,
}

fn insert_order(
    conn: &Connection,
    commerce: &Commerce,
    input: &InsertOrderInput<'_>,
) -> Result<()> {
    let InsertOrderInput {
        id,
        scoped_key,
        actor,
        payee,
        quote_ref,
        amount,
        now,
    } = *input;
    conn.execute(
        "INSERT INTO commerce_orders
            (id, business_key, actor_id, payee_id, quote_ref, amount_minor, currency,
             status, created_at, updated_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, 'created', ?8, ?8)",
        params![
            id,
            scoped_key,
            actor,
            payee,
            quote_ref,
            amount.minor(),
            amount.currency().as_str(),
            now
        ],
    )?;
    store::emit(
        conn,
        commerce.entropy(),
        "order.created",
        id,
        &serde_json::json!({ "order_id": id, "quote_ref": quote_ref }),
        now,
    )?;
    Ok(())
}

struct RawOrder {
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

fn scan(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawOrder> {
    Ok(RawOrder {
        id: r.get(0)?,
        actor_id: r.get(1)?,
        payee_id: r.get(2)?,
        quote_ref: r.get(3)?,
        amount_minor: r.get(4)?,
        currency: r.get(5)?,
        status: r.get(6)?,
        payment_intent_id: r.get(7)?,
        provider_order_ref: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

fn build(raw: RawOrder) -> Result<Order> {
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::infrastructure::sandbox::SandboxProvider;
    use crate::testkit::{FixedEntropy, ManualClock, StaticMembership};
    use crate::{Commerce, CommerceConfig, Ports};

    use super::*;

    fn commerce() -> Commerce {
        let ports = Ports::new(
            Arc::new(SandboxProvider::new()),
            Arc::new(StaticMembership::new()),
        )
        .with_clock_entropy(
            Arc::new(ManualClock::new(1_700_000_000_000)),
            Arc::new(FixedEntropy::default()),
        );
        Commerce::in_memory(CommerceConfig::sandbox(b"secret".to_vec()), ports).expect("commerce")
    }

    fn create_test_order(c: &Commerce, key: &str) -> String {
        c.create_order(
            "buyer",
            "seller",
            "quote-1",
            Money::from_minor(1_000, Currency::CNY),
            key,
        )
        .expect("create order")
        .id
    }

    /// #669 #17：created -> cancelled 原子条件迁移成功，重复取消幂等。
    #[test]
    fn cancel_order_cas_transitions_created_and_is_idempotent() {
        let c = commerce();
        let id = create_test_order(&c, "cancel-ok");
        let cancelled = c.cancel_order("buyer", &id).expect("cancel created order");
        assert_eq!(cancelled.status, OrderStatus::Cancelled);
        let again = c.cancel_order("buyer", &id).expect("idempotent cancel");
        assert_eq!(again.status, OrderStatus::Cancelled);
    }

    /// #669 #17 回归：并发支付赢家已把订单推进到 paid 时，取消的条件 UPDATE
    /// 影响 0 行，输者必须按终态报 IllegalTransition 且不得覆盖赢家状态。
    /// 旧实现不校验影响行数，会在回读时把 paid 单静默当取消成功返回。
    #[test]
    fn cancel_order_cas_loser_paid_order_is_rejected_and_unchanged() {
        let c = commerce();
        let id = create_test_order(&c, "cancel-paid");
        {
            let conn = c.lock();
            conn.execute(
                "UPDATE commerce_orders SET status = 'paid' WHERE id = ?1",
                params![id],
            )
            .expect("simulate concurrent pay winner");
        }
        let err = c.cancel_order("buyer", &id).unwrap_err();
        assert!(
            matches!(err, CommerceError::IllegalTransition(_)),
            "{err:?}"
        );
        let stored = c.order("buyer", &id).expect("order");
        assert_eq!(stored.status, OrderStatus::Paid, "输者不得覆盖赢家状态");
    }

    /// #669 #17：支付确认 CAS 的输者分类——已 paid 幂等返回；已 cancelled
    /// 报 Conflict，不得把取消单静默当已支付返回。
    #[test]
    fn confirm_order_paid_cas_loser_classifies_terminal_states() {
        let c = commerce();
        let id = create_test_order(&c, "pay-idem");
        let paid = c
            .confirm_order_paid(&id, "intent-1", 1_700_000_000_000)
            .expect("first confirm");
        assert_eq!(paid.status, OrderStatus::Paid);
        let again = c
            .confirm_order_paid(&id, "intent-1", 1_700_000_000_000)
            .expect("idempotent confirm");
        assert_eq!(again.status, OrderStatus::Paid);

        let id2 = create_test_order(&c, "pay-cancel");
        c.cancel_order("buyer", &id2).expect("cancel");
        let err = c
            .confirm_order_paid(&id2, "intent-2", 1_700_000_000_000)
            .unwrap_err();
        assert!(matches!(err, CommerceError::Conflict(_)), "{err:?}");
    }
}
