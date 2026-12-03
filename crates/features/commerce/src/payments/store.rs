//! 支付意图行映射：SQL 行 → 领域对象（含请求摘要与 nonce 哈希）。

use rusqlite::{params, Connection, OptionalExtension};

use wxlike_ledger::{Currency, Money};

use crate::error::{CommerceError, Result};

use super::{IntentDirection, IntentRow, IntentStatus, PaymentIntent};

pub(super) fn load_intent(conn: &Connection, id: &str) -> Result<Option<IntentRow>> {
    let row = conn
        .query_row(
            "SELECT id, business_key, direction, actor_id, payee_id, amount_minor, currency,
                    status, provider_ref, nonce_hash, refunded_minor, expires_at,
                    created_at, updated_at, request_digest
             FROM commerce_payment_intents WHERE id = ?1",
            params![id],
            scan_row,
        )
        .optional()?;
    row.map(build_row).transpose()
}

pub(super) fn load_by_business_key(
    conn: &Connection,
    key: &str,
) -> Result<Option<(String, IntentRow)>> {
    let row = conn
        .query_row(
            "SELECT id, business_key, direction, actor_id, payee_id, amount_minor, currency,
                    status, provider_ref, nonce_hash, refunded_minor, expires_at,
                    created_at, updated_at, request_digest
             FROM commerce_payment_intents WHERE business_key = ?1",
            params![key],
            scan_row,
        )
        .optional()?;
    row.map(|raw| Ok((raw.digest.clone(), build_row(raw)?)))
        .transpose()
}

struct RawIntent {
    id: String,
    direction: String,
    actor_id: String,
    payee_id: String,
    amount_minor: i64,
    currency: String,
    status: String,
    provider_ref: Option<String>,
    nonce_hash: String,
    refunded_minor: i64,
    expires_at: i64,
    created_at: i64,
    updated_at: i64,
    digest: String,
}

fn scan_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawIntent> {
    Ok(RawIntent {
        id: r.get("id")?,
        direction: r.get("direction")?,
        actor_id: r.get("actor_id")?,
        payee_id: r.get("payee_id")?,
        amount_minor: r.get("amount_minor")?,
        currency: r.get("currency")?,
        status: r.get("status")?,
        provider_ref: r.get("provider_ref")?,
        nonce_hash: r.get("nonce_hash")?,
        refunded_minor: r.get("refunded_minor")?,
        expires_at: r.get("expires_at")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
        digest: r.get("request_digest")?,
    })
}

fn build_row(raw: RawIntent) -> Result<IntentRow> {
    let direction = IntentDirection::parse(&raw.direction)
        .ok_or_else(|| CommerceError::BadInput("stored intent direction".into()))?;
    let status = IntentStatus::parse(&raw.status)
        .ok_or_else(|| CommerceError::BadInput("stored intent status".into()))?;
    let currency = Currency::parse(&raw.currency)?;
    Ok(IntentRow {
        intent: PaymentIntent {
            id: raw.id,
            direction,
            actor_id: raw.actor_id,
            payee_id: raw.payee_id,
            amount: Money::from_minor(raw.amount_minor, currency),
            status,
            provider_ref: raw.provider_ref,
            refunded_minor: raw.refunded_minor,
            expires_at: raw.expires_at,
            created_at: raw.created_at,
            updated_at: raw.updated_at,
        },
        nonce_hash: raw.nonce_hash,
    })
}
