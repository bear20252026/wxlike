//! 充值单：创建（内部生成收款意图）、查询与按意图真实状态刷新。

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use wxlike_ledger::{Currency, Money};

use crate::error::{CommerceError, Result};
use crate::payments::{IntentDirection, IntentStatus, PaymentTicket};
use crate::store;
use crate::Commerce;

use super::{Topup, TopupStatus};

impl Commerce {
    /// 创建充值单：内部是一张对本人收款的支付意图。
    ///
    /// # Errors
    /// 参数非法、金额超限或供应商失败。
    pub fn create_topup(
        &self,
        actor: &str,
        amount: Money,
        business_key: &str,
    ) -> Result<(Topup, PaymentTicket)> {
        store::validate_id("actor", actor)?;
        store::validate_key(business_key)?;
        store::check_limit(amount, self.config.max_payment_minor)?;
        let intent_key = format!("topup:{business_key}");
        let (intent, ticket) =
            self.create_payment_intent(IntentDirection::Topup, actor, actor, amount, &intent_key)?;
        let digest = store::digest_hex(&[
            actor,
            &amount.minor().to_string(),
            amount.currency().as_str(),
            &intent.id,
        ]);
        let scoped_key = format!("topup:{business_key}");
        let now = self.now();
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(existing) = load_topup_by_key(&tx, &scoped_key)? {
            if existing.0 != digest {
                return Err(CommerceError::IdempotencyConflict);
            }
            return Ok((existing.1, ticket));
        }
        let id = store::new_id(self.entropy());
        let status = map_intent_status(intent.status);
        tx.execute(
            "INSERT INTO commerce_topups
                (id, business_key, actor_id, intent_id, amount_minor, currency, status,
                 provider_ref, created_at, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![
                id,
                scoped_key,
                actor,
                intent.id,
                amount.minor(),
                amount.currency().as_str(),
                status.as_str(),
                intent.provider_ref,
                now
            ],
        )?;
        let topup = load_topup(&tx, &id)?.ok_or(CommerceError::NotFound)?;
        tx.commit()?;
        Ok((topup, ticket))
    }

    /// 查充值单。
    ///
    /// # Errors
    /// 不存在或无权查看。
    pub fn topup(&self, actor: &str, topup_id: &str) -> Result<Topup> {
        store::validate_id("actor", actor)?;
        let conn = self.lock();
        let topup = load_topup(&conn, topup_id)?.ok_or(CommerceError::NotFound)?;
        if topup.actor_id != actor {
            return Err(CommerceError::Forbidden);
        }
        Ok(topup)
    }

    /// 以支付意图的真实状态刷新充值单。
    ///
    /// # Errors
    /// 不存在、无权查看或存储失败。
    pub fn confirm_topup(&self, actor: &str, topup_id: &str) -> Result<Topup> {
        store::validate_id("actor", actor)?;
        let topup = {
            let conn = self.lock();
            load_topup(&conn, topup_id)?.ok_or(CommerceError::NotFound)?
        };
        if topup.actor_id != actor {
            return Err(CommerceError::Forbidden);
        }
        let intent = self.payment_intent(actor, &topup.intent_id)?;
        let status = map_intent_status(intent.status);
        let now = self.now();
        let conn = self.lock();
        conn.execute(
            "UPDATE commerce_topups
             SET status = ?1, provider_ref = COALESCE(?2, provider_ref), updated_at = ?3
             WHERE id = ?4",
            params![status.as_str(), intent.provider_ref, now, topup_id],
        )?;
        load_topup(&conn, topup_id)?.ok_or(CommerceError::NotFound)
    }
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
            scan_topup,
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
            scan_topup,
        )
        .optional()?;
    raw.map(|raw| {
        let digest = store::digest_hex(&[
            &raw.actor_id,
            &raw.amount_minor.to_string(),
            &raw.currency,
            &raw.intent_id,
        ]);
        Ok((digest, build_topup(raw)?))
    })
    .transpose()
}

struct RawTopup {
    id: String,
    actor_id: String,
    intent_id: String,
    amount_minor: i64,
    currency: String,
    status: String,
    provider_ref: Option<String>,
    created_at: i64,
    updated_at: i64,
}

fn scan_topup(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawTopup> {
    Ok(RawTopup {
        id: r.get(0)?,
        actor_id: r.get(1)?,
        intent_id: r.get(2)?,
        amount_minor: r.get(3)?,
        currency: r.get(4)?,
        status: r.get(5)?,
        provider_ref: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

fn build_topup(raw: RawTopup) -> Result<Topup> {
    Ok(Topup {
        id: raw.id,
        actor_id: raw.actor_id,
        intent_id: raw.intent_id,
        amount: Money::from_minor(raw.amount_minor, Currency::parse(&raw.currency)?),
        status: parse_topup_status(&raw.status)?,
        provider_ref: raw.provider_ref,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
    })
}
