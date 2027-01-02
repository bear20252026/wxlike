//! 充值单：创建（内部生成收款意图）、查询与按意图真实状态刷新。

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use wxlike_ledger::Money;

use crate::error::{CommerceError, Result};
use crate::payments::{IntentDirection, IntentStatus, PaymentTicket};
use crate::store;
use crate::Commerce;

use super::record::{money_from_row, scan_settlement_row, SettlementRow};
use super::{Topup, TopupStatus};

impl Commerce {
    /// 创建充值单：内部是一张对本人收款的支付意图。
    ///
    /// # Errors
    /// 参数非法、金额超限或供应商失败。
    pub async fn create_topup(
        &self,
        actor: &str,
        amount: Money,
        business_key: &str,
    ) -> Result<(Topup, PaymentTicket)> {
        store::validate_id("actor", actor)?;
        store::validate_key(business_key)?;
        store::check_limit(amount, self.config.max_payment_minor)?;
        if let Some(pg) = &self.pg {
            return pg.topup_create(self, actor, amount, business_key).await;
        }
        let intent_key = format!("topup:{business_key}");
        let (intent, ticket) = self
            .create_payment_intent(IntentDirection::Topup, actor, actor, amount, &intent_key)
            .await?;
        let digest = topup_digest(
            actor,
            amount.minor(),
            amount.currency().as_str(),
            &intent.id,
        );
        let scoped_key = format!("topup:{business_key}");
        let now = self.now();
        let actor = actor.to_string();
        let intent_id = intent.id.clone();
        let provider_ref = intent.provider_ref.clone();
        let status = map_intent_status(intent.status);
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(existing) = load_topup_by_key(&tx, &scoped_key)? {
                if existing.0 != digest {
                    return Err(CommerceError::IdempotencyConflict);
                }
                return Ok((existing.1, ticket));
            }
            let id = store::new_id(ctx.entropy());
            tx.execute(
                "INSERT INTO commerce_topups
                    (id, business_key, actor_id, intent_id, amount_minor, currency, status,
                     provider_ref, created_at, updated_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    id,
                    scoped_key,
                    actor,
                    intent_id,
                    amount.minor(),
                    amount.currency().as_str(),
                    status.as_str(),
                    provider_ref,
                    now
                ],
            )?;
            let topup = load_topup(&tx, &id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok((topup, ticket))
        })
        .await
    }

    /// 查充值单。
    ///
    /// # Errors
    /// 不存在或无权查看。
    pub async fn topup(&self, actor: &str, topup_id: &str) -> Result<Topup> {
        store::validate_id("actor", actor)?;
        if let Some(pg) = &self.pg {
            return pg.topup_get(actor, topup_id).await;
        }
        let actor = actor.to_string();
        let topup_id = topup_id.to_string();
        self.with_sqlite(move |conn| {
            let topup = load_topup(conn, &topup_id)?.ok_or(CommerceError::NotFound)?;
            if topup.actor_id != actor {
                return Err(CommerceError::Forbidden);
            }
            Ok(topup)
        })
        .await
    }

    /// 以支付意图的真实状态刷新充值单。
    ///
    /// # Errors
    /// 不存在、无权查看或存储失败。
    pub async fn confirm_topup(&self, actor: &str, topup_id: &str) -> Result<Topup> {
        store::validate_id("actor", actor)?;
        if let Some(pg) = &self.pg {
            return pg.topup_confirm(self, actor, topup_id).await;
        }
        let topup_id = topup_id.to_string();
        let topup_id_read = topup_id.clone();
        let topup = self
            .with_sqlite(move |conn| {
                load_topup(conn, &topup_id_read)?.ok_or(CommerceError::NotFound)
            })
            .await?;
        if topup.actor_id != actor {
            return Err(CommerceError::Forbidden);
        }
        let intent = self.payment_intent(actor, &topup.intent_id).await?;
        let status = map_intent_status(intent.status);
        let now = self.now();
        let provider_ref = intent.provider_ref.clone();
        self.with_sqlite(move |conn| {
            conn.execute(
                "UPDATE commerce_topups
                 SET status = ?1, provider_ref = COALESCE(?2, provider_ref), updated_at = ?3
                 WHERE id = ?4",
                params![status.as_str(), provider_ref, now, topup_id],
            )?;
            load_topup(conn, &topup_id)?.ok_or(CommerceError::NotFound)
        })
        .await
    }
}

/// 充值单幂等摘要：写入与重放读取必须共用同一套字段与顺序，
/// 否则同键重放会因摘要不一致被误判为幂等冲突。
fn topup_digest(actor: &str, amount_minor: i64, currency: &str, intent_id: &str) -> String {
    store::digest_hex(&[actor, &amount_minor.to_string(), currency, intent_id])
}

fn map_intent_status(status: IntentStatus) -> TopupStatus {
    match status {
        IntentStatus::PartiallyRefunded | IntentStatus::Refunded => IntentStatus::Succeeded,
        other => other,
    }
}

fn parse_topup_status(raw: &str) -> Result<TopupStatus> {
    IntentStatus::parse(raw).ok_or_else(|| CommerceError::BadInput("stored topup status".into()))
}

fn load_topup(conn: &Connection, id: &str) -> Result<Option<Topup>> {
    let raw = conn
        .query_row(
            "SELECT id, actor_id, intent_id, amount_minor, currency, status, provider_ref,
                    created_at, updated_at
             FROM commerce_topups WHERE id = ?1",
            params![id],
            scan_settlement_row,
        )
        .optional()?;
    raw.map(build_topup).transpose()
}

fn load_topup_by_key(conn: &Connection, key: &str) -> Result<Option<(String, Topup)>> {
    let raw = conn
        .query_row(
            "SELECT id, actor_id, intent_id, amount_minor, currency, status, provider_ref,
                    created_at, updated_at
             FROM commerce_topups WHERE business_key = ?1",
            params![key],
            scan_settlement_row,
        )
        .optional()?;
    raw.map(|raw| {
        let digest = topup_digest(
            &raw.actor_id,
            raw.amount_minor,
            &raw.currency,
            &raw.intent_id,
        );
        Ok((digest, build_topup(raw)?))
    })
    .transpose()
}

fn build_topup(raw: SettlementRow) -> Result<Topup> {
    let amount = money_from_row(&raw)?;
    Ok(Topup {
        id: raw.id,
        actor_id: raw.actor_id,
        intent_id: raw.intent_id,
        amount,
        status: parse_topup_status(&raw.status)?,
        provider_ref: raw.provider_ref,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
    })
}
