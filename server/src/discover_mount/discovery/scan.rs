//! 扫码 / 二维码扫描入口与二次确认（G07-01）。

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::Value;
use wxlike_discovery::crypto::NonceStore;
use wxlike_discovery::qr::{QrScanner, ScanAction};
use wxlike_discovery::DiscoveryError;

use crate::mount_common::{authed_json, err_response};

use super::common::{classify, join_reply};
use super::DiscoveryState;

/// `POST /api/v1/scan`：扫码入口。JSON `{"text": "..."}` 或
/// `{"image_base64": "..."}`。解码结果只是待确认动作，不自动执行。
pub(super) async fn scan_payload(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body).await {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let scanner = Arc::clone(&state.scanner);
    let now_ms = wxlike_core::types::now_ms() as i64;
    // CPU 密集的解码/验签整段进阻塞池，不占 async worker。
    let ran =
        tokio::task::spawn_blocking(move || scan_dispatch(&scanner, &actor, &payload, now_ms))
            .await;
    match ran {
        Ok(Ok(result)) => match scan_json(&result) {
            Ok(value) => (StatusCode::OK, Json(value)).into_response(),
            Err(err) => {
                tracing::error!(%err, "discovery 扫码结果序列化失败");
                err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")
            }
        },
        Ok(Err(err)) => {
            let (status, label) = classify(&err);
            err_response(status, label)
        }
        Err(err) => {
            tracing::error!(%err, "discovery 扫码阻塞任务异常结束");
            err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")
        }
    }
}

fn scan_dispatch(
    scanner: &QrScanner<Arc<dyn NonceStore>>,
    actor: &str,
    payload: &serde_json::Value,
    now_ms: i64,
) -> wxlike_discovery::Result<wxlike_discovery::qr::ScanResult> {
    if let Some(text) = payload["text"].as_str() {
        return scanner.scan_text(actor, text, now_ms);
    }
    if let Some(encoded) = payload["image_base64"].as_str() {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| DiscoveryError::InvalidArgument("image base64"))?;
        return scanner.scan_image(actor, &bytes, now_ms);
    }
    Err(DiscoveryError::InvalidArgument("scan payload"))
}

fn scan_json(
    result: &wxlike_discovery::qr::ScanResult,
) -> std::result::Result<serde_json::Value, serde_json::Error> {
    let action = match &result.action {
        ScanAction::Signed(target) => {
            serde_json::json!({"type": "signed", "target": serde_json::to_value(target)?})
        }
        ScanAction::Payment {
            intent_id,
            amount_minor,
            currency,
            payee_id,
            confirm_token,
            confirm_expires_at_ms,
        } => {
            serde_json::json!({
                "type": "payment", "intent_id": intent_id, "amount_minor": amount_minor,
                "currency": currency, "payee_id": payee_id,
                "confirm_token": confirm_token, "confirm_expires_at_ms": confirm_expires_at_ms,
            })
        }
        ScanAction::External { url, host } => {
            serde_json::json!({"type": "external", "url": url, "host": host})
        }
        ScanAction::Text { text } => serde_json::json!({"type": "text", "text": text}),
    };
    Ok(serde_json::json!({
        "action": action,
        "requires_confirmation": result.requires_confirmation,
        "elapsed_ms": result.stats.elapsed_ms,
    }))
}

/// `POST /api/v1/scan/confirm`：用户确认后的二次入口。`{"url": ...}` 走外链
/// 白名单复核；支付字段组校验确认令牌与金额/收款人绑定。
pub(super) async fn scan_confirm(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body).await {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    // 签名业务动作（好友/群/小程序）：scan 只产出 pending action，confirm 执行面尚未
    // 装配，这里显式 501 fail-closed，绝不自动加好友/入群/打开小程序。外部链接与支付
    // 仍走下方真实 confirm 分支（白名单 + 一次性支付令牌）。
    if is_signed_action_confirm(&payload) {
        return signed_action_not_configured(&payload);
    }
    let scanner = Arc::clone(&state.scanner);
    let now_ms = wxlike_core::types::now_ms() as i64;
    let ran =
        tokio::task::spawn_blocking(move || confirm_dispatch(&scanner, &actor, &payload, now_ms))
            .await;
    join_reply(ran, "扫码确认")
}

fn confirm_dispatch(
    scanner: &QrScanner<Arc<dyn NonceStore>>,
    actor: &str,
    payload: &serde_json::Value,
    now_ms: i64,
) -> wxlike_discovery::Result<serde_json::Value> {
    if let Some(url) = payload["url"].as_str() {
        return Ok(serde_json::json!({"url": scanner.execute_external(url)?}));
    }
    let approval = scanner.approve_payment(
        actor,
        payload["intent_id"].as_str().unwrap_or_default(),
        payload["amount_minor"].as_i64().unwrap_or_default(),
        payload["currency"].as_str().unwrap_or_default(),
        payload["payee_id"].as_str().unwrap_or_default(),
        payload["confirm_token"].as_str().unwrap_or_default(),
        now_ms,
    )?;
    Ok(serde_json::json!({
        "intent_id": approval.intent_id, "amount_minor": approval.amount_minor,
        "currency": approval.currency, "payee_id": approval.payee_id,
        "approved_at_ms": approval.approved_at_ms,
    }))
}

/// 判断 `/api/v1/scan/confirm` 是否在确认一个**签名业务动作**（好友/群/小程序）。
/// 这类动作的确认执行面尚未装配，必须显式 fail-closed，不能静默 no-op 或自动执行。
fn is_signed_action_confirm(payload: &Value) -> bool {
    if payload
        .get("target")
        .map(|t| t.is_object())
        .unwrap_or(false)
    {
        return true;
    }
    payload
        .get("action")
        .and_then(|a| a.get("type"))
        .and_then(Value::as_str)
        .map(|t| t == "signed")
        .unwrap_or(false)
}

/// 签名业务动作 confirm 的诚实拒绝：`executed:false`，不写任何关系/跳转。
fn signed_action_not_configured(payload: &Value) -> Response {
    let kind = payload
        .get("target")
        .and_then(|t| t.get("kind"))
        .and_then(Value::as_str)
        .or_else(|| {
            payload
                .get("action")
                .and_then(|a| a.get("target"))
                .and_then(|t| t.get("kind"))
                .and_then(Value::as_str)
        })
        .unwrap_or("unknown");
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "error": "SCAN_SIGNED_ACTION_NOT_CONFIGURED",
            "target_kind": kind,
            "executed": false,
            "message": "好友/群/小程序扫码动作的确认执行面尚未装配；scan 仅返回 pending action，未自动执行"
        })),
    )
        .into_response()
}
