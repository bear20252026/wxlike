//! 退款：冻结收款方余额 → 供应商退款 → 成功才入账；含可退资格校验。

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use wxlike_ledger::{Currency, Money, PostingLine, PostingRequest};

use crate::error::{CommerceError, Result};
use crate::payments::{IntentDirection, IntentStatus};
use crate::ports::map_provider;
use crate::store;
use crate::Commerce;

use super::record::{money_from_row, scan_settlement_row, SettlementRow};
use super::{Refund, RefundStatus};

impl Commerce {
    /// 发起退款：冻结收款方余额 → 供应商退款 → 成功才入账。
    ///
    /// # Errors
    /// 意图不可退、金额超可退额、余额不足、供应商失败或存储失败。
    pub async fn request_refund(
        &self,
        actor: &str,
        intent_id: &str,
        amount: Money,
        business_key: &str,
    ) -> Result<Refund> {
        store::validate_id("actor", actor)?;
        store::validate_id("intent", intent_id)?;
        store::validate_key(business_key)?;
        store::check_limit(amount, self.config.max_payment_minor)?;
        if let Some(pg) = &self.pg {
            return pg
                .refund_request(self, actor, intent_id, amount, business_key)
                .await;
        }
        let digest = refund_digest(intent_id, actor, amount.minor(), amount.currency().as_str());
        let now = self.now();
        let (refund, created) = self
            .insert_refund(intent_id, business_key, &digest, actor, amount, now)
            .await?;
        if !created {
            // 同参重放只回放现状；供应商退款由 refresh_refund 显式重试。
            return Ok(refund);
        }
        self.dispatch_refund(&refund).await
    }

    /// 幂等创建退款单：冻结收款方钱包，同事务提交业务记录与 hold。
    /// 返回 `(退款单, 是否本次新建)`：重放时不该再碰供应商。
    async fn insert_refund(
        &self,
        intent_id: &str,
        business_key: &str,
        digest: &str,
        actor: &str,
        amount: Money,
        now: i64,
    ) -> Result<(Refund, bool)> {
        let intent_id = intent_id.to_string();
        let business_key = business_key.to_string();
        let digest = digest.to_string();
        let actor = actor.to_string();
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(existing) = store::replay(load_refund_by_key(&tx, &business_key)?, &digest)?
            {
                return Ok((existing, false));
            }
            let intent = load_intent_row(&tx, &intent_id)?.ok_or(CommerceError::NotFound)?;
            // 在途（processing）退款行已冻结收款方余额但尚未计入 refunded_minor，
            // 必须与已成功退款一起占用额度，否则不同 business_key 的并发退款会双双
            // 通过额度检查、重复外部退款。
            let processing = processing_refunded(&tx, &intent_id)?;
            ensure_refundable(&intent, &actor, amount, processing)?;
            let id = store::new_id(ctx.entropy());
            let hold_key = format!("refund:{id}:hold");
            let wallet = store::ensure_wallet(
                &tx,
                &intent.payee_id,
                amount.currency(),
                ctx.fund_class,
                now,
            )?;
            wxlike_ledger::hold_in(&tx, &hold_key, &wallet, amount, now)
                .map_err(store::map_ledger)?;
            tx.execute(
                "INSERT INTO commerce_refunds
                    (id, business_key, intent_id, actor_id, amount_minor, currency, status,
                     hold_key, provider_ref, created_at, updated_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, 'processing', ?7, NULL, ?8, ?8)",
                params![
                    id,
                    business_key,
                    &intent_id,
                    actor,
                    amount.minor(),
                    amount.currency().as_str(),
                    hold_key,
                    now
                ],
            )?;
            let refund = load_refund(&tx, &id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok((refund, true))
        })
        .await
    }

    /// 用同一幂等键重试供应商退款。
    ///
    /// # Errors
    /// 不存在或供应商失败。
    pub async fn refresh_refund(&self, actor: &str, refund_id: &str) -> Result<Refund> {
        if let Some(pg) = &self.pg {
            return pg.refund_refresh(self, actor, refund_id).await;
        }
        let current = {
            let actor = actor.to_string();
            let refund_id = refund_id.to_string();
            self.with_sqlite(move |conn| {
                let refund = load_refund(conn, &refund_id)?.ok_or(CommerceError::NotFound)?;
                if refund.actor_id != actor {
                    return Err(CommerceError::Forbidden);
                }
                Ok(refund)
            })
            .await?
        };
        if current.status != RefundStatus::Processing {
            return Ok(current);
        }
        self.dispatch_refund(&current).await
    }

    async fn dispatch_refund(&self, refund: &Refund) -> Result<Refund> {
        let intent_id = refund.intent_id.clone();
        let intent = self
            .with_sqlite(move |conn| {
                load_intent_row(conn, &intent_id)?.ok_or(CommerceError::NotFound)
            })
            .await?;
        let Some(provider_ref) = intent.provider_ref else {
            return Err(CommerceError::ProviderNotConfigured);
        };
        let request = crate::ports::ProviderRefundRequest {
            idempotency_key: format!("refund:{}", refund.id),
            provider_ref,
            amount: refund.amount,
        };
        match self.ports.provider.refund(&request) {
            Ok(result) => {
                if result.refunded != refund.amount {
                    return Err(CommerceError::BadInput(
                        "provider refunded amount mismatch".into(),
                    ));
                }
                self.apply_refund(&refund.id).await
            }
            Err(error) => {
                if error == crate::ProviderError::Rejected {
                    // 退款单状态更新与账本冻结释放必须在同一事务内提交（#669 #18）：
                    // 旧实现先释放账本、再单独 UPDATE 退款单，后者失败/进程崩溃会留下
                    // "冻结已释放但退款单仍 processing" 的部分成功。
                    let refund_id = refund.id.clone();
                    let now = self.now();
                    self.with_sqlite(move |conn| {
                        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                        release_refund_hold(&tx, &refund_id, now)?;
                        tx.commit()?;
                        Ok::<_, CommerceError>(())
                    })
                    .await?;
                }
                Err(map_provider(error))
            }
        }
    }

    async fn apply_refund(&self, refund_id: &str) -> Result<Refund> {
        let now = self.now();
        let refund_id = refund_id.to_string();
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let refund = load_refund(&tx, &refund_id)?.ok_or(CommerceError::NotFound)?;
            if refund.status == RefundStatus::Succeeded {
                return Ok(refund);
            }
            if refund.status != RefundStatus::Processing {
                // 失败/其它终态的退款单不能被外部成功回调重新翻成 succeeded。
                return Err(CommerceError::IllegalTransition(
                    "refund is not processing".into(),
                ));
            }
            let intent = load_intent_row(&tx, &refund.intent_id)?.ok_or(CommerceError::NotFound)?;
            let Some(provider_ref) = intent.provider_ref.clone() else {
                return Err(CommerceError::ProviderNotConfigured);
            };
            capture_refund(&tx, &ctx, &refund, &intent, &provider_ref, now)?;
            update_intent_after_refund(&tx, &intent, refund.amount.minor(), now)?;
            store::emit(
                &tx,
                ctx.entropy(),
                "payment.refunded",
                &intent.id,
                &serde_json::json!({
                    "intent_id": intent.id,
                    "refund_id": refund_id,
                    "amount_minor": refund.amount.minor().to_string(),
                }),
                now,
            )?;
            let updated = load_refund(&tx, &refund_id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok(updated)
        })
        .await
    }
}

/// 退款单幂等摘要：写入与重放读取共用同一套字段与顺序，避免同键重放误判。
fn refund_digest(intent_id: &str, actor: &str, amount_minor: i64, currency: &str) -> String {
    store::digest_hex(&[intent_id, actor, &amount_minor.to_string(), currency])
}

/// 汇总某意图下仍在途（processing）的退款金额；逐行 checked 求和，避免
/// SQLite `SUM` 整数溢出退化为 REAL。
fn processing_refunded(conn: &Connection, intent_id: &str) -> Result<i64> {
    let mut stmt = conn.prepare(
        "SELECT amount_minor FROM commerce_refunds
         WHERE intent_id = ?1 AND status = 'processing'",
    )?;
    let rows = stmt.query_map(params![intent_id], |r| r.get::<_, i64>(0))?;
    let mut total = 0i64;
    for row in rows {
        total = total
            .checked_add(row?)
            .ok_or(CommerceError::AmountTooLarge)?;
    }
    Ok(total)
}

/// 退款成功后原子条件递增意图已退金额（CAS）：`refunded_minor + 本次 <= amount`
/// 才放行；并发超额时 `changes()==0` 报错回滚（含 capture 的冻结捕获）。
fn update_intent_after_refund(
    conn: &Connection,
    intent: &IntentRow,
    refund_minor: i64,
    now: i64,
) -> Result<()> {
    let new_refunded = intent
        .refunded_minor
        .checked_add(refund_minor)
        .ok_or(CommerceError::AmountTooLarge)?;
    let status = if new_refunded >= intent.amount.minor() {
        IntentStatus::Refunded
    } else {
        IntentStatus::PartiallyRefunded
    };
    let changed = conn.execute(
        "UPDATE commerce_payment_intents
         SET refunded_minor = refunded_minor + ?1, status = ?2, updated_at = ?3,
             version = version + 1
         WHERE id = ?4 AND refunded_minor + ?1 <= amount_minor",
        params![refund_minor, status.as_str(), now, intent.id],
    )?;
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "refund exceeds the intent amount".into(),
        ));
    }
    Ok(())
}

/// 退款资格：金额不超可退（已成功退款 + 在途 processing 预占）、币种一致、
/// 意图已成功，且操作方是收款方（充值单退款则允许付款人本人）。
fn ensure_refundable(
    intent: &IntentRow,
    actor: &str,
    amount: Money,
    processing_minor: i64,
) -> Result<()> {
    let reserved = intent
        .refunded_minor
        .checked_add(processing_minor)
        .ok_or(CommerceError::AmountTooLarge)?;
    let refundable = intent
        .amount
        .minor()
        .checked_sub(reserved)
        .ok_or(CommerceError::AmountTooLarge)?;
    if refundable <= 0 || amount.minor() > refundable {
        return Err(CommerceError::BadInput(
            "refund exceeds the refundable amount".into(),
        ));
    }
    if amount.currency() != intent.amount.currency() {
        return Err(CommerceError::BadInput("refund currency mismatch".into()));
    }
    if !matches!(
        intent.status,
        IntentStatus::Succeeded | IntentStatus::PartiallyRefunded
    ) {
        return Err(CommerceError::IllegalTransition(
            "intent is not refundable".into(),
        ));
    }
    let authorized = actor == intent.payee_id
        || (intent.direction == IntentDirection::Topup && actor == intent.actor_id);
    if !authorized {
        return Err(CommerceError::Forbidden);
    }
    Ok(())
}

/// 退款到账：capture hold 成正式分录（借记收款钱包、贷记外部世界）。
fn capture_refund(
    conn: &Connection,
    ctx: &store::SqliteCtx,
    refund: &Refund,
    intent: &IntentRow,
    provider_ref: &str,
    now: i64,
) -> Result<()> {
    let external = store::ensure_external(
        conn,
        ctx.provider,
        refund.amount.currency(),
        ctx.fund_class,
        now,
    )?;
    let wallet = store::wallet_account(&intent.payee_id, refund.amount.currency());
    let request = PostingRequest::new(
        format!("refund:{}:settled", refund.id),
        "payment.refunded",
        refund.amount.currency(),
        vec![
            PostingLine::debit(wallet, refund.amount.minor()),
            PostingLine::credit(external, refund.amount.minor()),
        ],
    )
    .with_memo("refund settled");
    let hold_key = format!("refund:{}:hold", refund.id);
    wxlike_ledger::capture_hold_in(conn, &hold_key, &request, now).map_err(store::map_ledger)?;
    // 仅 processing → succeeded；并发已终态时 changes()==0，报错回滚本次捕获。
    let changed = conn.execute(
        "UPDATE commerce_refunds
         SET status = 'succeeded', provider_ref = ?1, updated_at = ?2
         WHERE id = ?3 AND status = 'processing'",
        params![provider_ref, now, refund.id],
    )?;
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "refund is no longer processing".into(),
        ));
    }
    Ok(())
}

/// 供应商拒绝后的回滚：在调用方事务内把退款单 `processing -> failed` 并释放
/// 预占冻结（#669 #18）。两条写操作共享同一事务，任一失败整体回滚，杜绝
/// "账本冻结已释放、退款单仍 processing" 的部分成功。
///
/// 条件 UPDATE 是权威认领：影响 0 行说明退款已被并发成功捕获（hold 已
/// `captured`）或已终态，此时**绝不**再释放账本冻结（否则会把已 capture 的
/// 冻结额重复释放），直接幂等返回。
fn release_refund_hold(conn: &Connection, refund_id: &str, now: i64) -> Result<()> {
    let changed = conn.execute(
        "UPDATE commerce_refunds SET status = 'failed', updated_at = ?1
         WHERE id = ?2 AND status = 'processing'",
        params![now, refund_id],
    )?;
    if changed != 1 {
        // 已 succeeded/failed：hold 要么已 capture（成功入账），要么已释放，
        // 不再触碰账本；0 行是幂等重放的正常结果。
        return Ok(());
    }
    wxlike_ledger::release_hold_in(conn, &format!("refund:{refund_id}:hold"), now)
        .map_err(store::map_ledger)?;
    Ok(())
}

struct IntentRow {
    id: String,
    direction: IntentDirection,
    actor_id: String,
    payee_id: String,
    amount: Money,
    status: IntentStatus,
    provider_ref: Option<String>,
    refunded_minor: i64,
}

struct RawIntentCore {
    direction: String,
    actor_id: String,
    payee_id: String,
    amount_minor: i64,
    currency: String,
    status: String,
    provider_ref: Option<String>,
    refunded_minor: i64,
}

fn load_intent_row(conn: &Connection, id: &str) -> Result<Option<IntentRow>> {
    let raw: Option<RawIntentCore> = conn
        .query_row(
            "SELECT id, direction, actor_id, payee_id, amount_minor, currency, status,
                    provider_ref, refunded_minor
             FROM commerce_payment_intents WHERE id = ?1",
            params![id],
            |r| {
                Ok(RawIntentCore {
                    direction: r.get(1)?,
                    actor_id: r.get(2)?,
                    payee_id: r.get(3)?,
                    amount_minor: r.get(4)?,
                    currency: r.get(5)?,
                    status: r.get(6)?,
                    provider_ref: r.get(7)?,
                    refunded_minor: r.get(8)?,
                })
            },
        )
        .optional()?;
    raw.map(|raw| {
        Ok(IntentRow {
            id: id.to_string(),
            direction: IntentDirection::parse(&raw.direction)
                .ok_or_else(|| CommerceError::BadInput("stored intent direction".into()))?,
            actor_id: raw.actor_id,
            payee_id: raw.payee_id,
            amount: Money::from_minor(raw.amount_minor, Currency::parse(&raw.currency)?),
            status: IntentStatus::parse(&raw.status)
                .ok_or_else(|| CommerceError::BadInput("stored intent status".into()))?,
            provider_ref: raw.provider_ref,
            refunded_minor: raw.refunded_minor,
        })
    })
    .transpose()
}

fn load_refund(conn: &Connection, id: &str) -> Result<Option<Refund>> {
    let raw = conn
        .query_row(
            "SELECT id, intent_id, actor_id, amount_minor, currency, status, provider_ref,
                    created_at, updated_at
             FROM commerce_refunds WHERE id = ?1",
            params![id],
            scan_settlement_row,
        )
        .optional()?;
    raw.map(build_refund).transpose()
}

fn load_refund_by_key(conn: &Connection, key: &str) -> Result<Option<(String, Refund)>> {
    let raw = conn
        .query_row(
            "SELECT id, intent_id, actor_id, amount_minor, currency, status, provider_ref,
                    created_at, updated_at
             FROM commerce_refunds WHERE business_key = ?1",
            params![key],
            scan_settlement_row,
        )
        .optional()?;
    raw.map(|raw| {
        let digest = refund_digest(
            &raw.intent_id,
            &raw.actor_id,
            raw.amount_minor,
            &raw.currency,
        );
        Ok((digest, build_refund(raw)?))
    })
    .transpose()
}

fn build_refund(raw: SettlementRow) -> Result<Refund> {
    let amount = money_from_row(&raw)?;
    Ok(Refund {
        id: raw.id,
        intent_id: raw.intent_id,
        actor_id: raw.actor_id,
        amount,
        status: RefundStatus::parse(&raw.status)?,
        provider_ref: raw.provider_ref,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::infrastructure::sandbox::SandboxProvider;
    use crate::ports::ProviderError;
    use crate::testkit::{FixedEntropy, ManualClock, StaticMembership};
    use crate::{Commerce, CommerceConfig, Ports};

    use super::*;

    fn commerce_with(
        provider: SandboxProvider,
    ) -> (Commerce, crate::infrastructure::sandbox::SandboxHandle) {
        let handle = provider.handle();
        let ports = Ports::new(Arc::new(provider), Arc::new(StaticMembership::new()))
            .with_clock_entropy(
                Arc::new(ManualClock::new(1_700_000_000_000)),
                Arc::new(FixedEntropy::default()),
            );
        let commerce = Commerce::in_memory(CommerceConfig::sandbox(b"secret".to_vec()), ports)
            .expect("commerce");
        (commerce, handle)
    }

    async fn pay_intent(c: &Commerce, key: &str, minor: i64) -> String {
        let (intent, _) = c
            .create_payment_intent(
                IntentDirection::Order,
                "buyer",
                "seller",
                Money::from_minor(minor, Currency::CNY),
                key,
            )
            .await
            .expect("intent");
        c.pay_payment_intent("buyer", &intent.id)
            .await
            .expect("pay");
        intent.id
    }

    async fn refund_row(c: &Commerce, business_key: &str) -> (String, String) {
        let business_key = business_key.to_string();
        c.with_sqlite(move |conn| {
            Ok(conn.query_row(
                "SELECT id, status FROM commerce_refunds WHERE business_key = ?1",
                params![business_key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )?)
        })
        .await
        .expect("refund row")
    }

    async fn hold_status(c: &Commerce, refund_id: &str) -> String {
        let refund_id = refund_id.to_string();
        c.with_sqlite(move |conn| {
            Ok(conn.query_row(
                "SELECT status FROM ledger_holds WHERE business_key = ?1",
                params![format!("refund:{refund_id}:hold")],
                |r| r.get::<_, String>(0),
            )?)
        })
        .await
        .expect("hold row")
    }

    /// #669 #18：供应商明确拒绝时，退款单 processing -> failed 与账本冻结释放
    /// 必须在同一事务内一起提交，拒绝后卖家可用余额恢复。
    #[tokio::test]
    async fn rejected_refund_releases_hold_and_marks_failed_atomically() {
        let (c, handle) = commerce_with(SandboxProvider::new());
        let intent_id = pay_intent(&c, "refund-rej", 10_000).await;
        handle.fail_next_refund(ProviderError::Rejected);
        let err = c
            .request_refund(
                "seller",
                &intent_id,
                Money::from_minor(3_000, Currency::CNY),
                "refund-rej-1",
            )
            .await
            .unwrap_err();
        assert!(matches!(err, CommerceError::ProviderRejected), "{err:?}");

        let (rid, status) = refund_row(&c, "refund-rej-1").await;
        assert_eq!(status, "failed");
        assert_eq!(hold_status(&c, &rid).await, "released");
        let balance = c
            .wallet_balance("seller", Currency::CNY)
            .await
            .expect("balance");
        assert_eq!(balance.available_minor, 10_000, "拒绝后冻结必须释放");
    }

    /// #669 #18 回归：账本释放失败时，同一事务里的退款单状态更新必须回滚，
    /// 不得留下"账本未释放但退款单已 failed"的部分成功。
    #[tokio::test]
    async fn release_refund_hold_rolls_back_status_when_ledger_release_fails() {
        let (c, handle) = commerce_with(SandboxProvider::new());
        let intent_id = pay_intent(&c, "refund-timeout", 10_000).await;
        // 非 Rejected 错误：dispatch 不释放冻结，退款单保持 processing、hold 仍 held。
        handle.fail_next_refund(ProviderError::Timeout);
        assert!(c
            .request_refund(
                "seller",
                &intent_id,
                Money::from_minor(3_000, Currency::CNY),
                "refund-timeout-1",
            )
            .await
            .is_err());
        let (rid, status) = refund_row(&c, "refund-timeout-1").await;
        assert_eq!(status, "processing");
        assert_eq!(hold_status(&c, &rid).await, "held");

        // 删掉账本冻结行，让 release_hold_in 以 UnknownHold 失败。
        c.with_sqlite({
            let rid = rid.clone();
            move |conn| {
                Ok(conn.execute(
                    "DELETE FROM ledger_holds WHERE business_key = ?1",
                    params![format!("refund:{rid}:hold")],
                )?)
            }
        })
        .await
        .expect("delete hold");

        let now = c.now();
        let rid_for_release = rid.clone();
        let result = c
            .with_sqlite(move |conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .expect("tx");
                let result = release_refund_hold(&tx, &rid_for_release, now);
                tx.rollback().expect("rollback");
                result
            })
            .await;
        assert!(result.is_err(), "账本释放失败必须传播错误");

        let status: String = c
            .with_sqlite(move |conn| {
                Ok(conn.query_row(
                    "SELECT status FROM commerce_refunds WHERE id = ?1",
                    params![rid],
                    |r| r.get(0),
                )?)
            })
            .await
            .expect("refund status");
        assert_eq!(status, "processing", "账本失败时退款单状态必须随事务回滚");
    }

    /// #669 #18：退款单已被并发成功捕获（succeeded + hold captured）时，
    /// 拒绝回滚路径的条件 UPDATE 影响 0 行，绝不能再释放已捕获的冻结。
    #[tokio::test]
    async fn release_refund_hold_does_not_release_captured_hold_for_terminal_refund() {
        let (c, handle) = commerce_with(SandboxProvider::new());
        let intent_id = pay_intent(&c, "refund-won", 10_000).await;
        handle.fail_next_refund(ProviderError::Timeout);
        assert!(c
            .request_refund(
                "seller",
                &intent_id,
                Money::from_minor(3_000, Currency::CNY),
                "refund-won-1",
            )
            .await
            .is_err());
        let (rid, _) = refund_row(&c, "refund-won-1").await;
        // 模拟并发成功：退款单 succeeded、hold 已 captured。
        c.with_sqlite({
            let rid = rid.clone();
            move |conn| {
                Ok(conn.execute(
                    "UPDATE commerce_refunds SET status = 'succeeded' WHERE id = ?1",
                    params![rid],
                )?)
            }
        })
        .await
        .expect("mark succeeded");
        c.with_sqlite({
            let rid = rid.clone();
            move |conn| {
                Ok(conn.execute(
                    "UPDATE ledger_holds SET status = 'captured' WHERE business_key = ?1",
                    params![format!("refund:{rid}:hold")],
                )?)
            }
        })
        .await
        .expect("mark captured");

        let now = c.now();
        let rid_for_release = rid.clone();
        c.with_sqlite(move |conn| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .expect("tx");
            release_refund_hold(&tx, &rid_for_release, now)?;
            tx.commit().expect("commit");
            Ok::<_, CommerceError>(())
        })
        .await
        .expect("terminal refund is idempotent no-op");
        assert_eq!(
            hold_status(&c, &rid).await,
            "captured",
            "已捕获冻结不得被重复释放"
        );
    }
}
