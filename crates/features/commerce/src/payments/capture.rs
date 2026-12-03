//! 成功支付入账：外部世界 → 收款钱包的复式分录（业务键幂等）。

use rusqlite::{params, Connection};

use wxlike_ledger::{Currency, PostingLine, PostingRequest};

use crate::error::{CommerceError, Result};
use crate::store;
use crate::Commerce;

use super::store::load_intent;
use super::IntentStatus;

/// 成功入账：外部世界 → 收款钱包。业务键保证重复回调只入账一次。
pub(super) fn apply_success(
    conn: &Connection,
    commerce: &Commerce,
    intent_id: &str,
    provider_ref: &str,
    now: i64,
) -> Result<()> {
    let row = load_intent(conn, intent_id)?.ok_or(CommerceError::NotFound)?;
    if row.intent.status == IntentStatus::Succeeded {
        return Ok(());
    }
    if !matches!(
        row.intent.status,
        IntentStatus::Created | IntentStatus::Pending
    ) {
        return Err(CommerceError::IllegalTransition(format!(
            "cannot settle intent in state {}",
            row.intent.status.as_str()
        )));
    }
    let currency = row.intent.amount.currency();
    post_capture(
        conn,
        commerce,
        intent_id,
        &row.intent.payee_id,
        row.intent.amount.minor(),
        currency,
        now,
    )?;
    conn.execute(
        "UPDATE commerce_payment_intents
         SET status = 'succeeded',
             provider_ref = COALESCE(provider_ref, ?1),
             updated_at = ?2,
             version = version + 1
         WHERE id = ?3 AND status IN ('created', 'pending')",
        params![provider_ref, now, intent_id],
    )?;
    store::emit(
        conn,
        commerce.entropy(),
        "payment.succeeded",
        intent_id,
        &serde_json::json!({
            "intent_id": intent_id,
            "amount_minor": row.intent.amount.minor().to_string(),
            "currency": currency.as_str(),
        }),
        now,
    )?;
    Ok(())
}

/// 把一笔成功的支付记成复式分录：借记外部世界、贷记收款钱包。
fn post_capture(
    conn: &Connection,
    commerce: &Commerce,
    intent_id: &str,
    payee_id: &str,
    amount_minor: i64,
    currency: Currency,
    now: i64,
) -> Result<()> {
    let payee = commerce.ensure_wallet_conn(conn, payee_id, currency, now)?;
    let external = store::ensure_external(
        conn,
        commerce.provider_name(),
        currency,
        commerce.config.fund_class,
        now,
    )?;
    let request = PostingRequest::new(
        format!("intent:{intent_id}:success"),
        "payment.succeeded",
        currency,
        vec![
            PostingLine::debit(external, amount_minor),
            PostingLine::credit(payee, amount_minor),
        ],
    )
    .with_memo("payment captured");
    wxlike_ledger::post_in(conn, &request, now)?;
    Ok(())
}
