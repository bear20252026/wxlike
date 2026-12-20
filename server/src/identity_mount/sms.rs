//! 短信登录预认证面：登录方式清单、验证码挑战/校验/重发，以及设备密钥轮换占位。
//!
//! 公开路由路径、错误码与鉴权行为与拆分前 `identity_mount.rs` 完全一致。

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use wxlike_api::client_ip::TrustedClientIp;
use wxlike_identity::login_challenge::{self, DEFAULT_LIMITS};
use wxlike_identity::sms_channel::{self, SmsPurpose, UnconfiguredSmsSender};
use wxlike_platform::{AccountSessions, PlatformError, SessionPair};

use crate::mount_common::{actor_or_response, err_response, parse_json};

use super::qr::json_ok;
use super::support::{
    db_value, id_error_response, identity_pepper, now_ms, platform_call, require_str,
    sms_resend_allowed, valid_default_cc, IdentityState,
};

// ---------------------------------------------------------------------------
// 登录方式
// ---------------------------------------------------------------------------

/// `GET /api/login/methods`：当前构建可用的登录方式。短信通道未配置时如实标
/// `available:false`，不假装可发短信；密码登录走平台既有 `/api/login`。
pub(super) async fn login_methods() -> Response {
    Json(json!({
        "methods": [
            {"id": "password", "available": true, "label": "账号密码"},
            {"id": "qr", "available": true, "label": "扫码登录"},
            {"id": "sms", "available": false, "label": "短信验证码",
             "reason": "SMS_CHANNEL_NOT_CONFIGURED"}
        ],
        "sms_configured": false,
        "qr_configured": true
    }))
    .into_response()
}

// ---------------------------------------------------------------------------
// 短信登录挑战 / 校验 / 重发
// ---------------------------------------------------------------------------

/// `POST /api/login/challenge`（公开）：校验手机号与用途后走域状态机；短信供应商
/// 缺失时域内 fail-closed 返回投递失败，这里映射为 501，绝不回显验证码。
/// 挑战请求参数（已校验、已转 owned，供阻塞闭包捕获）。
struct ChallengeParams {
    phone: String,
    default_cc: String,
    purpose: SmsPurpose,
    device_id: String,
}

/// 解析并校验 `/api/login/challenge` 请求体；失败统一回 400。
///
/// 注意：客户端自报的 `ip` 字段**不被信任**（#636 P1：可伪造绕过 IP 限流），
/// 来源 IP 由 `TrustedClientIp` 提取器从 TCP 对端 / 受信代理 XFF 最右段解析，
/// 由 handler 注入。
fn parse_challenge_params(payload: &serde_json::Value) -> Result<ChallengeParams, Response> {
    let Some(phone) = require_str(payload, "phone") else {
        return Err(err_response(StatusCode::BAD_REQUEST, "BAD_INPUT"));
    };
    let purpose_raw = payload
        .get("purpose")
        .and_then(|v| v.as_str())
        .unwrap_or("login");
    let Some(purpose) = SmsPurpose::parse(purpose_raw) else {
        return Err(err_response(StatusCode::BAD_REQUEST, "BAD_INPUT"));
    };
    // 契约 challenge.default_cc：`+` 开头 1–3 位数字；缺省 +86。
    let default_cc = payload
        .get("default_cc")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("+86");
    if !valid_default_cc(default_cc) {
        return Err(err_response(StatusCode::BAD_REQUEST, "BAD_INPUT"));
    }
    let device_id = payload
        .get("device_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    Ok(ChallengeParams {
        phone: phone.to_string(),
        default_cc: default_cc.to_string(),
        purpose,
        device_id: device_id.to_string(),
    })
}

/// 挑战签发成功响应（不回显验证码）。
fn challenge_issue_response(issued: &login_challenge::ChallengeIssued, default_cc: &str) -> Value {
    json!({
        "challenge_id": issued.id,
        "expires_at": issued.expires_at,
        "expires_at_ms": issued.expires_at,
        "resend_after_ms": issued.resend_after,
        "default_cc": default_cc,
        "delivery": "sms",
        "delivered": true
    })
}

/// 短信投递/挑战域错误 → 冻结状态码与分类码。
fn map_challenge_issue_error(e: sms_channel::SmsIssueError) -> Response {
    match e {
        sms_channel::SmsIssueError::Delivery { source, .. } => match source {
            sms_channel::SmsSendError::NotConfigured(_) => {
                err_response(StatusCode::NOT_IMPLEMENTED, "SMS_CHANNEL_NOT_CONFIGURED")
            }
            sms_channel::SmsSendError::RateLimited { .. } => {
                err_response(StatusCode::TOO_MANY_REQUESTS, "SMS_RATE_LIMITED")
            }
            sms_channel::SmsSendError::Provider { .. } => {
                err_response(StatusCode::BAD_GATEWAY, "SMS_PROVIDER_ERROR")
            }
        },
        sms_channel::SmsIssueError::Challenge(e) => id_error_response(&e),
    }
}

pub(super) async fn login_challenge(
    State(s): State<IdentityState>,
    TrustedClientIp(client_ip): TrustedClientIp,
    body: Bytes,
) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let params = match parse_challenge_params(&payload) {
        Ok(p) => p,
        Err(r) => return r,
    };
    // 来源 IP 由 TrustedClientIp 解析：默认取 TCP 对端；仅在显式开启且 peer
    // 命中受信 CIDR 时取 XFF 最右段。请求体 ip 字段已在解析层丢弃。
    let ip = client_ip.map(|ip| ip.to_string()).unwrap_or_default();
    let pepper = identity_pepper(&s.pepper);
    let result = db_value(&s.platform, move |exec| {
        let issued = sms_channel::issue_and_deliver_with(
            exec,
            &UnconfiguredSmsSender,
            &sms_channel::IssueAndDeliverInput {
                phone_raw: &params.phone,
                default_cc: &params.default_cc,
                purpose: params.purpose,
                device_id: &params.device_id,
                ip: &ip,
                pepper: &pepper,
                limits: DEFAULT_LIMITS,
                now: now_ms(),
            },
        );
        match issued {
            Ok(issued) => Ok(challenge_issue_response(&issued, &params.default_cc)),
            Err(e) => Err(map_challenge_issue_error(e)),
        }
    })
    .await;
    json_ok(result)
}

/// `POST /api/login/verify`（公开）：校验验证码状态机；通过后经平台会话门面签发
/// 真实 Bearer token（不绕过鉴权中间件）。短信未配置时该路径在默认构建不可达。
/// 校验短信验证码并取出 E.164 手机号；空手机号按内部错误处理（不回显）。
async fn verify_login_phone(
    s: &IdentityState,
    challenge_id: String,
    code: String,
) -> Result<String, Response> {
    let pepper = identity_pepper(&s.pepper);
    let verified = db_value(&s.platform, move |exec| match login_challenge::verify_with(
        exec,
        &challenge_id,
        &code,
        &pepper,
        now_ms(),
    ) {
        Ok(verified) => Ok(json!({ "phone_e164": verified.phone_e164 })),
        Err(e) => Err(id_error_response(&e)),
    })
    .await?;
    let phone = verified["phone_e164"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if phone.is_empty() {
        return Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"));
    }
    Ok(phone)
}

/// 短信登录成功响应：session pair 字段 + 桌面桥兼容旧字段（token/expires_in）。
fn login_verify_response(pair: &SessionPair, ttl_ms: u64) -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "sid": pair.sid,
            "access_token": pair.access_token,
            "refresh_token": pair.refresh_token,
            "expires_at": pair.expires_at,
            "audience": pair.audience,
            "user_id": pair.user_id,
            // 兼容桌面桥旧字段。
            "token": pair.access_token,
            "expires_in": ttl_ms / 1000
        })),
    )
        .into_response()
}

pub(super) async fn login_verify(State(s): State<IdentityState>, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(challenge_id) = require_str(&payload, "challenge_id") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(code) = require_str(&payload, "code") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let challenge_id = challenge_id.to_string();
    let code = code.to_string();
    let phone = match verify_login_phone(&s, challenge_id, code).await {
        Ok(phone) => phone,
        Err(r) => return r,
    };
    // 经公开门面签发平台 session pair：access 落平台 sessions 表，refresh 走
    // identity_refresh 链（独立随机值，与 access 不同），同一 sid 归组。
    // #636 P1：不能把 E.164 手机号直接当 user_id——必须先解析到已注册账号；
    // 未注册/已注销手机号 fail-closed 回 401，不自动建号、不签发会话。
    let ttl_ms = s.platform.options().session_ttl_ms;
    let pair = match platform_call(&s.platform, move |p| {
        let user_id = p
            .find_user_id_by_phone(&phone)?
            .ok_or(PlatformError::Unauthorized)?;
        p.issue_session_pair(&user_id, "user", ttl_ms)
    })
    .await
    {
        Ok(pair) => pair,
        Err(PlatformError::Unauthorized) => {
            return err_response(StatusCode::UNAUTHORIZED, "LOGIN_FAILED");
        }
        Err(err) => {
            tracing::warn!(%err, "login verify 签发平台会话失败");
            return err_response(StatusCode::INTERNAL_SERVER_ERROR, "SESSION_ISSUANCE_FAILED");
        }
    };
    if pair.access_token == pair.refresh_token {
        tracing::error!("login verify 签发的 access/refresh 相同，拒绝返回");
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "SESSION_ISSUANCE_FAILED");
    }
    login_verify_response(&pair, ttl_ms)
}

/// `POST /api/login/resend`（公开；mobile 契约路径 `/api/v1/identity/login/resend`
/// 共用本 handler）：按同一 challenge 重发语义实现。
///
/// * 限流：先按 `challenge_id` 确认挑战存在并取其已规范化手机号，冷却键统一为
///   `phone:<e164>`（请求体原始 phone / 任意 challenge_id 均不能直接当键），60s 内
///   只发一次，超出回 429 `SMS_RESEND_TOO_SOON`；挑战不存在回 404 且不写冷却行；
/// * 短信供应商缺失：通过限流与参数校验后诚实回 501 `SMS_CHANNEL_NOT_CONFIGURED`，
///   不生成/回显验证码。
pub(super) async fn login_resend(State(s): State<IdentityState>, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(challenge_id) = require_str(&payload, "challenge_id") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let purpose_raw = payload
        .get("purpose")
        .and_then(|v| v.as_str())
        .unwrap_or("login");
    if SmsPurpose::parse(purpose_raw).is_none() {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    let challenge_id = challenge_id.to_string();
    // 冷却键先归一化并确认挑战存在（#636 P1）：请求体原始 phone 未做 E.164 归一化、
    // 任意 challenge_id 都不能直接当键（否则可绕过 60s 冷却并写入垃圾冷却行）。
    // 统一以挑战行内已规范化的手机号作为 `phone:<e164>` 键；挑战不存在直接 404，
    // 不写任何冷却行。
    let challenge_phone = match db_value(&s.platform, {
        let cid = challenge_id.clone();
        move |exec| {
            login_challenge::challenge_phone_with(exec, &cid)
                .map_err(|e| id_error_response(&e))
                .and_then(|opt| match opt {
                    Some(phone) => Ok(json!(phone)),
                    None => Err(err_response(StatusCode::NOT_FOUND, "CHALLENGE_NOT_FOUND")),
                })
        }
    })
    .await
    {
        Ok(v) => v.as_str().unwrap_or_default().to_string(),
        Err(r) => return r,
    };
    if challenge_phone.is_empty() {
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL");
    }
    let key = format!("phone:{challenge_phone}");
    let now = now_ms();
    // 冷却判定走共享表（SQLite/PG 同一实现，经后端无关执行器），多实例安全；
    // DB 错误由助手映射 500，窗口内返回 429 SMS_RESEND_TOO_SOON。
    match sms_resend_allowed(&s.platform, key, now).await {
        Ok(true) => {}
        Ok(false) => {
            return err_response(StatusCode::TOO_MANY_REQUESTS, "SMS_RESEND_TOO_SOON");
        }
        Err(response) => return response,
    }
    // 本构建未接短信供应商：fail-closed 501（与 challenge 同口径）。
    err_response(StatusCode::NOT_IMPLEMENTED, "SMS_CHANNEL_NOT_CONFIGURED")
}

// ---------------------------------------------------------------------------
// 设备密钥轮换
// ---------------------------------------------------------------------------

/// `POST /api/keys/rotate`（会话鉴权）：校验 actor 与请求形状；服务端密钥库装配
/// 补齐前诚实 501，不伪造轮换代次。
pub(super) async fn keys_rotate(
    State(s): State<IdentityState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let actor = match actor_or_response(&s.platform, &headers) {
        Ok(actor) => actor,
        Err(response) => return *response,
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    if require_str(&payload, "device_id").is_none() || require_str(&payload, "reason").is_none() {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    let Some(bundle) = payload.get("bundle") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    if !bundle.is_object() {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    let _ = actor;
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(json!({
            "error": "KEY_ROTATION_NOT_CONFIGURED",
            "message": "服务端设备密钥轮换装配未就绪（security_device_key 迁移/PreKeyBundle 验签）；未执行任何轮换"
        })),
    )
        .into_response()
}
