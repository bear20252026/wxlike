//! 命令面 DTO/分发。
//!
//! 这里只做参数解析、鉴权主体透传与稳定 JSON 形状；HTTP 路由、鉴权中间件
//! 与 OpenAPI 由 G00 组合根挂载。金额一律用字符串最小单位输出，避免
//! JavaScript 超过 2^53 后丢精度。

use serde_json::{json, Value};
use wxlike_ledger::{Currency, Money};

use crate::cards::{CardInput, CardStatus};
use crate::entitlements::EntitlementKind;
use crate::error::{CommerceError, Result};
use crate::payments::{IntentDirection, PaymentIntent};
use crate::store;
use crate::transfers::TransferDraft;
use crate::Commerce;

/// 分发表。
///
/// # Errors
/// 未知动作、参数非法、权限不足或领域错误。
pub async fn dispatch(
    commerce: &Commerce,
    actor: &str,
    action: &str,
    payload: &Value,
) -> Result<Value> {
    store::validate_id("actor", actor)?;
    match action {
        "balance.get" => balance_get(commerce, actor, payload).await,
        "statement.page" => statement_page(commerce, actor, payload).await,
        "payment.create" => payment_create(commerce, actor, payload).await,
        "payment.pay" => payment_pay(commerce, actor, payload).await,
        "payment.get" => payment_get(commerce, actor, payload).await,
        "payment.qr.pay" => payment_qr_pay(commerce, actor, payload).await,
        "payment.refresh" => payment_refresh(commerce, actor, payload).await,
        "card.bind" => card_bind(commerce, actor, payload).await,
        "card.list" => card_list(commerce, actor).await,
        "card.unbind" => card_unbind(commerce, actor, payload).await,
        "topup.create" => topup_create(commerce, actor, payload).await,
        "topup.get" => topup_get(commerce, actor, payload).await,
        "topup.confirm" => topup_confirm(commerce, actor, payload).await,
        "withdrawal.create" => withdrawal_create(commerce, actor, payload).await,
        "withdrawal.get" => withdrawal_get(commerce, actor, payload).await,
        "withdrawal.refresh" => withdrawal_refresh(commerce, actor, payload).await,
        "refund.create" => refund_create(commerce, actor, payload).await,
        "refund.refresh" => refund_refresh(commerce, actor, payload).await,
        "reconcile.run" => reconcile_run(commerce).await,
        "reconcile.list" => reconcile_list(commerce, payload).await,
        "reconcile.resolve" => reconcile_resolve(commerce, actor, payload).await,
        "transfer.prepare" => transfer_prepare(commerce, actor, payload).await,
        "transfer.create" => transfer_create(commerce, actor, payload).await,
        "transfer.accept" => transfer_accept(commerce, actor, payload).await,
        "transfer.reject" => transfer_reject(commerce, actor, payload).await,
        "transfer.expire" => transfer_expire(commerce, actor, payload).await,
        "transfer.get" => transfer_get(commerce, actor, payload).await,
        "redpacket.create" => redpacket_create(commerce, actor, payload).await,
        "redpacket.claim" => redpacket_claim(commerce, actor, payload).await,
        "redpacket.expire" => redpacket_expire(commerce, actor, payload).await,
        "redpacket.get" => redpacket_get(commerce, actor, payload).await,
        "entitlement.rule.publish" => rule_publish(commerce, actor, payload).await,
        "entitlement.issue" => entitlement_issue(commerce, actor, payload).await,
        "entitlement.claim" => entitlement_claim(commerce, actor, payload).await,
        "entitlement.get" => entitlement_get(commerce, actor, payload).await,
        "entitlement.token" => entitlement_token(commerce, actor, payload).await,
        "entitlement.redeem" => entitlement_redeem(commerce, actor, payload).await,
        "entitlement.barcode" => entitlement_barcode(commerce, actor, payload).await,
        "order.create" => order_create(commerce, actor, payload).await,
        "order.pay" => order_pay(commerce, actor, payload).await,
        "order.fulfil" => order_fulfil(commerce, actor, payload).await,
        "order.cancel" => order_cancel(commerce, actor, payload).await,
        "order.get" => order_get(commerce, actor, payload).await,
        "order.payment" => order_payment(commerce, actor, payload).await,
        other => Err(CommerceError::BadInput(format!("unknown action {other}"))),
    }
}

/// 回调入口（不经过 actor 鉴权，靠签名）。
///
/// # Errors
/// 签名、时间窗、金额或状态错误。
pub async fn webhook(commerce: &Commerce, raw_body: &str, signature: &str) -> Result<Value> {
    let outcome = commerce.handle_webhook(raw_body, signature).await?;
    Ok(json!({
        "event_id": outcome.event_id,
        "applied": outcome.applied,
        "status": outcome.status.as_str(),
    }))
}

/// 供应商回调端点（`POST /api/payment/callback` 的领域实现）。
///
/// 与 [`webhook`] 的区别是契约里必须带 `operation_id`：它是平台统一的长操作
/// 把手，也是本端点的幂等键。供应商对同一次结果的所有重试都必须复用同一个
/// `operation_id`，重投返回首次结果且 `replayed = true`、零副作用。
///
/// 鉴权方式与 [`webhook`] 相同：只信对原始 body 的 HMAC 签名，不依赖 actor
/// 会话。路由挂载与鉴权中间件由 G00 组合根负责（见
/// `integration-requests/G06/`）。
///
/// # Errors
/// 签名错误、时间窗外、参数非法、幂等冲突、事件重复或领域错误。
pub async fn provider_callback(
    commerce: &Commerce,
    raw_body: &str,
    signature: &str,
) -> Result<Value> {
    let outcome = commerce
        .handle_provider_callback(raw_body, signature)
        .await?;
    Ok(json!({
        "operation_id": outcome.operation_id,
        "event_id": outcome.event_id,
        "intent_id": outcome.intent_id,
        "kind": outcome.kind,
        "applied": outcome.applied,
        "replayed": outcome.replayed,
        "status": outcome.status,
        "reason": outcome.reason,
    }))
}

/// 回调台账查询（值班排障用；只回业务标识与首次结果，不含密钥/原始报文）。
///
/// # Errors
/// 参数非法或存储失败。
pub async fn provider_callback_get(commerce: &Commerce, operation_id: &str) -> Result<Value> {
    let record = commerce.provider_callback(operation_id).await?;
    let Some(record) = record else {
        return Err(CommerceError::NotFound);
    };
    let outcome = record.outcome;
    Ok(json!({
        "operation_id": outcome.operation_id,
        "event_id": outcome.event_id,
        "intent_id": outcome.intent_id,
        "kind": outcome.kind,
        "applied": outcome.applied,
        "replayed": outcome.replayed,
        "status": outcome.status,
        "reason": outcome.reason,
        "received_at": record.received_at.to_string(),
    }))
}

fn money(payload: &Value, max_minor: i64) -> Result<Money> {
    // 两种输入形状：小数字符串（首次请求，"30.00"），或 prepare 草稿的规范
    // 输出对象 `{"minor","currency"}` 原样回灌（transfer/redpacket 的
    // prepare→create 往返）。对象分支直接按 minor 构造——"3000" 走小数解析
    // 会变成 3000.00 元（差百倍），确认令牌的 HMAC 因此对不上。
    let amount = payload
        .get("amount")
        .ok_or_else(|| CommerceError::BadInput("amount is required".into()))?;
    match amount {
        Value::Object(_) => {
            let minor = amount
                .get("minor")
                .and_then(Value::as_str)
                .and_then(|s| s.trim().parse::<i64>().ok())
                .filter(|m| *m >= 0)
                .ok_or_else(|| {
                    CommerceError::BadInput("amount.minor must be a non-negative integer".into())
                })?;
            if minor > max_minor {
                return Err(CommerceError::AmountTooLarge);
            }
            let currency = Currency::parse(
                amount
                    .get("currency")
                    .and_then(Value::as_str)
                    .unwrap_or("CNY"),
            )?;
            Ok(Money::from_minor(minor, currency))
        }
        _ => {
            let currency = Currency::parse(
                payload
                    .get("currency")
                    .and_then(Value::as_str)
                    .unwrap_or("CNY"),
            )?;
            let raw = amount
                .as_str()
                .ok_or_else(|| CommerceError::BadInput("amount must be a decimal string".into()))?;
            let minor = store::parse_decimal_minor(raw, max_minor)?;
            Ok(Money::from_minor(minor, currency))
        }
    }
}

fn text<'a>(payload: &'a Value, key: &str) -> Result<&'a str> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| CommerceError::BadInput(format!("{key} is required")))
}

fn key(payload: &Value) -> Result<&str> {
    text(payload, "idempotency_key")
}

fn number(payload: &Value, key: &str) -> Result<u32> {
    payload
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| CommerceError::BadInput(format!("{key} must be a positive integer")))
}

fn currency(payload: &Value) -> Result<Currency> {
    Ok(Currency::parse(
        payload
            .get("currency")
            .and_then(Value::as_str)
            .unwrap_or("CNY"),
    )?)
}

fn money_json(amount: Money) -> Value {
    json!({ "minor": amount.minor().to_string(), "currency": amount.currency().as_str() })
}

fn intent_json(intent: &PaymentIntent) -> Value {
    json!({
        "intent_id": intent.id,
        "direction": intent.direction.as_str(),
        "actor_id": intent.actor_id,
        "payee_id": intent.payee_id,
        "amount": money_json(intent.amount),
        "status": intent.status.as_str(),
        "provider_ref": intent.provider_ref,
        "refunded": money_json(intent.refundable()),
        "expires_at": intent.expires_at,
    })
}

async fn balance_get(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let balance = commerce.wallet_balance(actor, currency(payload)?).await?;
    Ok(json!({
        "currency": balance.currency.as_str(),
        "total": money_json(balance.total()),
        "available": money_json(balance.available()),
        "locked": money_json(balance.locked()),
    }))
}

async fn statement_page(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let cursor = payload.get("cursor").and_then(Value::as_i64);
    let limit = payload
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(wxlike_limits::DEFAULT_PAGE_LIMIT) as u32;
    let page = commerce
        .wallet_statement(actor, currency(payload)?, cursor, limit)
        .await?;
    let items: Vec<Value> = page
        .items
        .iter()
        .map(|entry| {
            json!({
                "entry_id": entry.id.to_string(),
                "journal_id": entry.journal_id,
                "amount": money_json(Money::from_minor(entry.amount, entry.currency)),
                "memo": entry.memo,
                "created_at": entry.created_at,
            })
        })
        .collect();
    Ok(json!({
        "items": items,
        "next_cursor": page.next_cursor.map(|cursor| cursor.to_string()),
        "has_more": page.has_more,
    }))
}

async fn payment_create(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let direction = match payload
        .get("direction")
        .and_then(Value::as_str)
        .unwrap_or("order")
    {
        "topup" => IntentDirection::Topup,
        "order" => IntentDirection::Order,
        other => {
            return Err(CommerceError::BadInput(format!(
                "unknown direction {other}"
            )))
        }
    };
    let payee = payload
        .get("payee_id")
        .and_then(Value::as_str)
        .unwrap_or(actor);
    let amount = money(payload, commerce.config().max_payment_minor)?;
    let (intent, ticket) = commerce
        .create_payment_intent(direction, actor, payee, amount, key(payload)?)
        .await?;
    Ok(json!({
        "intent": intent_json(&intent),
        "ticket": ticket.token,
    }))
}

async fn payment_pay(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let intent = commerce
        .pay_payment_intent(actor, text(payload, "intent_id")?)
        .await?;
    Ok(json!({ "intent": intent_json(&intent) }))
}

async fn payment_get(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let intent = commerce
        .payment_intent(actor, text(payload, "intent_id")?)
        .await?;
    Ok(json!({ "intent": intent_json(&intent) }))
}

async fn payment_qr_pay(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let intent = commerce
        .pay_with_ticket(actor, text(payload, "ticket")?)
        .await?;
    Ok(json!({ "intent": intent_json(&intent) }))
}

/// 用供应商查询解决未知状态（响应丢失/超时后的对客与服务端自愈入口）。
async fn payment_refresh(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let intent = commerce
        .refresh_payment_intent(actor, text(payload, "intent_id")?)
        .await?;
    Ok(json!({ "intent": intent_json(&intent) }))
}

async fn card_bind(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let pan = text(payload, "pan")?;
    let cvv = text(payload, "cvv")?;
    let brand = text(payload, "brand")?;
    let exp_month = number(payload, "exp_month")?;
    let exp_year = number(payload, "exp_year")?;
    let card = commerce
        .bind_card(
            actor,
            &CardInput {
                pan,
                cvv,
                brand,
                exp_month,
                exp_year,
            },
            key(payload)?,
        )
        .await?;
    Ok(json!({
        "card_id": card.id,
        "brand": card.brand,
        "last4": card.last4,
        "exp_month": card.exp_month,
        "exp_year": card.exp_year,
        "status": card.status.as_str(),
    }))
}

async fn card_list(commerce: &Commerce, actor: &str) -> Result<Value> {
    let cards: Vec<Value> = commerce
        .list_cards(actor)
        .await?
        .into_iter()
        .map(|card| {
            json!({
                "card_id": card.id,
                "brand": card.brand,
                "last4": card.last4,
                "exp_month": card.exp_month,
                "exp_year": card.exp_year,
                "status": match card.status {
                    CardStatus::Active => "active",
                    CardStatus::Unbound => "unbound",
                },
            })
        })
        .collect();
    Ok(json!({ "cards": cards }))
}

async fn card_unbind(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    commerce
        .unbind_card(actor, text(payload, "card_id")?)
        .await?;
    Ok(json!({ "ok": true }))
}

async fn topup_create(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let amount = money(payload, commerce.config().max_payment_minor)?;
    let (topup, ticket) = commerce.create_topup(actor, amount, key(payload)?).await?;
    Ok(json!({
        "topup_id": topup.id,
        "intent_id": topup.intent_id,
        "amount": money_json(topup.amount),
        "status": topup.status.as_str(),
        "ticket": ticket.token,
    }))
}

async fn topup_get(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let topup = commerce.topup(actor, text(payload, "topup_id")?).await?;
    Ok(json!({
        "topup_id": topup.id,
        "intent_id": topup.intent_id,
        "amount": money_json(topup.amount),
        "status": topup.status.as_str(),
    }))
}

async fn topup_confirm(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let topup = commerce
        .confirm_topup(actor, text(payload, "topup_id")?)
        .await?;
    Ok(json!({
        "topup_id": topup.id,
        "status": topup.status.as_str(),
    }))
}

async fn withdrawal_create(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let amount = money(payload, commerce.config().max_transfer_minor)?;
    let withdrawal = commerce
        .request_withdrawal(actor, amount, text(payload, "account_ref")?, key(payload)?)
        .await?;
    Ok(json!({
        "withdrawal_id": withdrawal.id,
        "amount": money_json(withdrawal.amount),
        "status": withdrawal.status.as_str(),
        "provider_ref": withdrawal.provider_ref,
    }))
}

async fn withdrawal_get(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let withdrawal = commerce
        .withdrawal(actor, text(payload, "withdrawal_id")?)
        .await?;
    Ok(json!({
        "withdrawal_id": withdrawal.id,
        "amount": money_json(withdrawal.amount),
        "status": withdrawal.status.as_str(),
    }))
}

async fn withdrawal_refresh(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let withdrawal = commerce
        .refresh_withdrawal(actor, text(payload, "withdrawal_id")?)
        .await?;
    Ok(json!({
        "withdrawal_id": withdrawal.id,
        "status": withdrawal.status.as_str(),
    }))
}

async fn refund_create(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let amount = money(payload, commerce.config().max_payment_minor)?;
    let refund = commerce
        .request_refund(actor, text(payload, "intent_id")?, amount, key(payload)?)
        .await?;
    Ok(json!({
        "refund_id": refund.id,
        "intent_id": refund.intent_id,
        "amount": money_json(refund.amount),
        "status": refund.status.as_str(),
    }))
}

async fn refund_refresh(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let refund = commerce
        .refresh_refund(actor, text(payload, "refund_id")?)
        .await?;
    Ok(json!({
        "refund_id": refund.id,
        "status": refund.status.as_str(),
    }))
}

async fn reconcile_run(commerce: &Commerce) -> Result<Value> {
    let report = commerce.run_reconciliation().await?;
    Ok(json!({
        "run_id": report.run_id,
        "checked": report.checked,
        "exceptions": report.exceptions.iter().map(exception_json).collect::<Vec<_>>(),
    }))
}

async fn reconcile_list(commerce: &Commerce, payload: &Value) -> Result<Value> {
    let items = commerce
        .reconciliation_exceptions(text(payload, "run_id")?)
        .await?;
    Ok(json!({
        "items": items.iter().map(exception_json).collect::<Vec<_>>(),
    }))
}

async fn reconcile_resolve(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let item = commerce
        .resolve_exception(
            actor,
            text(payload, "exception_id")?,
            text(payload, "approval_ref")?,
            key(payload)?,
        )
        .await?;
    Ok(json!({ "exception": exception_json(&item) }))
}

fn exception_json(item: &crate::settlement::ReconciliationException) -> Value {
    json!({
        "exception_id": item.id,
        "run_id": item.run_id,
        "provider_ref": item.provider_ref,
        "kind": item.local_kind,
        "local_id": item.local_id,
        "amount": money_json(item.amount),
        "reason": item.reason,
        "status": item.status,
        "resolved_by": item.resolved_by,
        "approval_ref": item.approval_ref,
        "journal_key": item.journal_key,
    })
}

async fn transfer_prepare(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let amount = money(payload, commerce.config().max_transfer_minor)?;
    let memo = payload.get("memo").and_then(Value::as_str).unwrap_or("");
    let draft = commerce
        .prepare_transfer(actor, text(payload, "payee_id")?, amount, memo)
        .await?;
    Ok(json!({ "draft": draft_json(&draft) }))
}

async fn transfer_create(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let draft = draft_from(payload)?;
    let transfer = commerce
        .create_transfer(
            actor,
            &draft,
            text(payload, "confirmation_token")?,
            key(payload)?,
        )
        .await?;
    Ok(json!({ "transfer": transfer_json(&transfer) }))
}

fn draft_json(draft: &TransferDraft) -> Value {
    json!({
        "sender_id": draft.sender_id,
        "payee_id": draft.payee_id,
        "amount": money_json(draft.amount),
        "memo": draft.memo,
        "nonce": draft.nonce,
        "expires_at": draft.expires_at,
        "confirmation_token": draft.confirmation_token,
    })
}

fn draft_from(payload: &Value) -> Result<TransferDraft> {
    let draft = payload
        .get("draft")
        .ok_or_else(|| CommerceError::BadInput("draft is required".into()))?;
    let sender = text(draft, "sender_id")?;
    let payee = text(draft, "payee_id")?;
    let amount = money(draft, i64::MAX / 200)?;
    let memo = text(draft, "memo")?;
    let nonce = text(draft, "nonce")?;
    let expires_at = draft
        .get("expires_at")
        .and_then(Value::as_i64)
        .ok_or_else(|| CommerceError::BadInput("draft expires_at is required".into()))?;
    let confirmation_token = text(draft, "confirmation_token")?;
    Ok(TransferDraft {
        sender_id: sender.to_string(),
        payee_id: payee.to_string(),
        amount,
        memo: memo.to_string(),
        nonce: nonce.to_string(),
        expires_at,
        confirmation_token: confirmation_token.to_string(),
    })
}

fn transfer_json(transfer: &crate::transfers::Transfer) -> Value {
    json!({
        "transfer_id": transfer.id,
        "sender_id": transfer.sender_id,
        "payee_id": transfer.payee_id,
        "amount": money_json(transfer.amount),
        "memo": transfer.memo,
        "status": transfer.status.as_str(),
        "expires_at": transfer.expires_at,
    })
}

async fn transfer_accept(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    // 收款方确认；actor 即收款人。
    let transfer = commerce
        .accept_transfer(actor, text(payload, "transfer_id")?)
        .await?;
    Ok(json!({ "transfer": transfer_json(&transfer) }))
}

async fn transfer_reject(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let transfer = commerce
        .reject_transfer(actor, text(payload, "transfer_id")?)
        .await?;
    Ok(json!({ "transfer": transfer_json(&transfer) }))
}

async fn transfer_expire(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let transfer = commerce
        .expire_transfer(actor, text(payload, "transfer_id")?)
        .await?;
    Ok(json!({ "transfer": transfer_json(&transfer) }))
}

async fn transfer_get(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let transfer = commerce
        .transfer(actor, text(payload, "transfer_id")?)
        .await?;
    Ok(json!({ "transfer": transfer_json(&transfer) }))
}

async fn redpacket_create(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let total = money(payload, commerce.config().max_transfer_minor)?;
    let count = number(payload, "count")?;
    let memo = payload.get("memo").and_then(Value::as_str).unwrap_or("");
    // 只接受白名单封面 id；未知值由域层拒绝（400 BAD_INPUT）。不读取任何
    // cover_url/image_url 字段——用户图片 URL 不允许直接跨端展示。
    let cover_id = payload
        .get("cover_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let packet = commerce
        .create_red_packet(
            actor,
            text(payload, "conversation_id")?,
            total,
            count,
            memo,
            cover_id,
            key(payload)?,
        )
        .await?;
    Ok(json!({
        "packet_id": packet.id,
        "sender_id": packet.sender_id,
        "total": money_json(packet.total),
        "count": packet.count,
        "status": packet.status.as_str(),
        "cover_id": packet.cover_id,
        "expires_at": packet.expires_at,
    }))
}

async fn redpacket_claim(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let claim = commerce
        .claim_red_packet(actor, text(payload, "packet_id")?)
        .await?;
    Ok(json!({
        "packet_id": claim.packet_id,
        "amount": money_json(claim.amount),
        "claimed_at": claim.claimed_at,
    }))
}

async fn redpacket_expire(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let packet = commerce
        .expire_red_packet(actor, text(payload, "packet_id")?)
        .await?;
    Ok(json!({
        "packet_id": packet.id,
        "status": packet.status.as_str(),
    }))
}

async fn redpacket_get(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let view = commerce
        .red_packet(actor, text(payload, "packet_id")?)
        .await?;
    Ok(json!({
        "packet_id": view.packet.id,
        "sender_id": view.packet.sender_id,
        "total": money_json(view.packet.total),
        "count": view.packet.count,
        "status": view.packet.status.as_str(),
        "cover_id": view.packet.cover_id,
        "claims": view.claims.iter().map(|claim| json!({
            "user_id": claim.user_id,
            "amount": money_json(claim.amount),
            "claimed_at": claim.claimed_at,
        })).collect::<Vec<_>>(),
    }))
}

async fn rule_publish(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let kind = EntitlementKind::parse(text(payload, "kind")?)?;
    let rule = payload
        .get("rule")
        .ok_or_else(|| CommerceError::BadInput("rule is required".into()))?;
    let rule = commerce.publish_entitlement_rule(actor, kind, rule).await?;
    Ok(json!({
        "issuer_id": rule.issuer_id,
        "kind": rule.kind.as_str(),
        "version": rule.version.to_string(),
        "digest": rule.digest,
    }))
}

async fn entitlement_issue(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let kind = EntitlementKind::parse(text(payload, "kind")?)?;
    let owner = payload.get("owner_id").and_then(Value::as_str);
    let body = payload
        .get("payload")
        .ok_or_else(|| CommerceError::BadInput("payload is required".into()))?;
    let entitlement = commerce
        .issue_entitlement(actor, owner, kind, body, key(payload)?)
        .await?;
    Ok(json!({
        "entitlement_id": entitlement.id,
        "kind": entitlement.kind.as_str(),
        "status": entitlement.status_name(),
        "valid_to": entitlement.valid_to,
    }))
}

async fn entitlement_claim(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let entitlement = commerce
        .claim_entitlement(actor, text(payload, "entitlement_id")?)
        .await?;
    Ok(json!({
        "entitlement_id": entitlement.id,
        "status": entitlement.status_name(),
    }))
}

async fn entitlement_get(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let entitlement = commerce
        .entitlement(actor, text(payload, "entitlement_id")?)
        .await?;
    Ok(json!({
        "entitlement_id": entitlement.id,
        "issuer_id": entitlement.issuer_id,
        "kind": entitlement.kind.as_str(),
        "rule_version": entitlement.rule_version.to_string(),
        "status": entitlement.status_name(),
        "valid_from": entitlement.valid_from,
        "valid_to": entitlement.valid_to,
        "payload": entitlement.payload,
    }))
}

async fn entitlement_token(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let token = commerce
        .request_redemption_token(actor, text(payload, "entitlement_id")?)
        .await?;
    Ok(json!({
        "token": token.token,
        "expires_at": token.expires_at,
    }))
}

async fn entitlement_redeem(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let redemption = commerce
        .redeem_entitlement(actor, text(payload, "token")?, key(payload)?)
        .await?;
    Ok(json!({
        "redemption_id": redemption.id,
        "entitlement_id": redemption.entitlement_id,
        "redeemed_at": redemption.redeemed_at,
    }))
}

async fn entitlement_barcode(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let barcode = commerce
        .ticket_barcode(actor, text(payload, "entitlement_id")?)
        .await?;
    Ok(json!({
        "format": barcode.format,
        "value": barcode.value,
    }))
}

async fn order_create(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let amount = money(payload, commerce.config().max_payment_minor)?;
    let order = commerce
        .create_order(
            actor,
            text(payload, "payee_id")?,
            text(payload, "quote_ref")?,
            amount,
            key(payload)?,
        )
        .await?;
    Ok(json!({ "order": order_json(&order) }))
}

async fn order_pay(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let order = commerce
        .pay_order(actor, text(payload, "order_id")?, key(payload)?)
        .await?;
    Ok(json!({ "order": order_json(&order) }))
}

async fn order_fulfil(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let order = commerce
        .fulfil_order(
            actor,
            text(payload, "order_id")?,
            text(payload, "provider_order_ref")?,
        )
        .await?;
    Ok(json!({ "order": order_json(&order) }))
}

async fn order_cancel(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let order = commerce
        .cancel_order(actor, text(payload, "order_id")?)
        .await?;
    Ok(json!({ "order": order_json(&order) }))
}

async fn order_get(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let order = commerce.order(actor, text(payload, "order_id")?).await?;
    Ok(json!({ "order": order_json(&order) }))
}

async fn order_payment(commerce: &Commerce, actor: &str, payload: &Value) -> Result<Value> {
    let intent = commerce
        .order_payment(actor, text(payload, "order_id")?)
        .await?;
    Ok(json!({ "intent": intent.as_ref().map(intent_json) }))
}

fn order_json(order: &crate::orders::Order) -> Value {
    json!({
        "order_id": order.id,
        "actor_id": order.actor_id,
        "payee_id": order.payee_id,
        "quote_ref": order.quote_ref,
        "amount": money_json(order.amount),
        "status": order.status.as_str(),
        "payment_intent_id": order.payment_intent_id,
        "provider_order_ref": order.provider_order_ref,
    })
}
