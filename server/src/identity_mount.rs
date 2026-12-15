//! G02 身份域服务端挂载：登录挑战/校验/重发、登录方式、设备密钥轮换、
//! 桌面扫码登录（bind/refresh/scan/approve/reject/poll）与隐私策略评估。
//!
//! 口径（与 `mount_common` / `commerce_mount` 一致）：
//! * actor 只来自平台 sessions 表（`actor_of`），不信请求体自报；公开的登录/扫码
//!   预认证面用域内 PKCE/验证码状态机做凭据，不绕过平台鉴权中间件。
//! * 短信通道在本构建未接供应商：`UnconfiguredSmsSender` fail-closed，挑战/重发
//!   一律 501 `SMS_CHANNEL_NOT_CONFIGURED`，**绝不回显/伪造验证码**。
//! * 错误只回稳定分类码（`{"error":"CODE"}`），不回显内部细节。
//! * 同步 rusqlite 段整段进 `spawn_blocking`（ADR-28），async handler 不持连接锁。
//!
//! 说明：`/api/keys/rotate` 的域实现（`wxlike_security::device_keys::rotate`）已存在，
//! 但服务端尚未装配 `security_device_key` 迁移与 `PreKeyBundle` 反序列化/验签，
//! 且轮换要求设备已有密钥行；在该装配补齐前，路由真实存在、先做鉴权与参数校验，
//! 再诚实回 501 `KEY_ROTATION_NOT_CONFIGURED`，不伪造轮换成功。

// axum `Response` 本体超过 clippy `result_large_err` 的 128 字节阈值；本模块的
// 阻塞 DB 辅助函数/闭包以 `Result<_, Response>` 为既有错误形状，错误只在鉴权/坏输入
// 冷路径构造（与 `mount_common.rs` 装箱理由一致）。模块级定向豁免该 lint，不影响其它
// clippy 规则，也不改运行时类型/行为。
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use wxlike_identity::login_challenge::{self, DEFAULT_LIMITS};
use wxlike_identity::qr_login::{self, PollState};
use wxlike_identity::qr_rate;
use wxlike_identity::sms_channel::{self, SmsPurpose, UnconfiguredSmsSender};
use wxlike_identity::sqlport::SqliteExec;
use wxlike_identity::IdError;
use wxlike_platform::{AccountSessions, PlatformState, SessionDevice};
use wxlike_security::privacy::{self, MapPrefs, NotifyKind, PrivacyPrefs, SearchKey, Viewer};

use crate::mount_common::{actor_of, err_response, parse_json};

/// 身份域共享状态：平台会话校验 + 会话签发门面 + 重发限流表。
#[derive(Clone)]
struct IdentityState {
    platform: PlatformState,
    /// 短信重发进程内限流：键（手机号或 challenge_id）→ 上次发送毫秒时间戳。
    /// 单进程 server 足够；多实例部署时应由 G00 落到共享存储（见汇报缺口）。
    resend_cooldown: Arc<Mutex<HashMap<String, i64>>>,
}

/// 重发冷却窗口：同手机号/挑战 60s 内只允许一次。
const RESEND_COOLDOWN_MS: i64 = 60_000;
/// 扫码建票默认有效期 120s；可用环境变量 `WXLIKE_QR_TTL_MS` 覆盖（正数生效）。
/// 限流阈值/窗口/清理参数在 `wxlike_identity::qr_rate`（共享库计数，多实例安全）。
const QR_CREATE_DEFAULT_TTL_MS: i64 = 120_000;

/// 装配 G02 身份路由。幂等：`wxlike_identity::migrate` 在平台库上建身份表
/// （`identity_challenge`/`identity_qr`/`identity_job`/consent 等），`IF NOT EXISTS`。
pub fn assemble(platform: &PlatformState) -> anyhow::Result<Router> {
    // 启动时把身份域表打到平台同一个 SQLite 库（与 platform sessions 同库，
    // 扫码兑换/会话审计可在同一连接内完成）。失败不阻断进程启动之外的语义：
    // 这里直接返回错误，让组合根显式暴露迁移问题，而不是带着缺表跑。
    {
        let conn = platform
            .db()
            .lock()
            .map_err(|e| anyhow::anyhow!("identity db lock: {e}"))?;
        wxlike_identity::migrate(&conn).map_err(|e| anyhow::anyhow!("identity migrate: {e}"))?;
    }

    // 建票计数表后台低频清理（45s 一轮，限量删过期桶）；多实例各自运行也幂等安全。
    spawn_qr_counter_sweeper(platform.clone());

    let state = IdentityState {
        platform: platform.clone(),
        resend_cooldown: Arc::new(Mutex::new(HashMap::new())),
    };
    let router = Router::new()
        // 登录方式清单（公开，供登录页渲染）。
        .route("/api/login/methods", get(login_methods))
        // 短信验证码挑战 / 校验 / 重发（公开预认证面）。
        // 桌面桥历史路径 `/api/login/*` 与 mobile FFI 契约路径
        // `/api/v1/identity/login/*` 共用同一 handler，不复制逻辑。
        .route("/api/login/challenge", post(login_challenge))
        .route("/api/v1/identity/login/challenge", post(login_challenge))
        .route("/api/login/verify", post(login_verify))
        .route("/api/v1/identity/login/verify", post(login_verify))
        .route("/api/login/resend", post(login_resend))
        .route("/api/v1/identity/login/resend", post(login_resend))
        // 设备密钥轮换（会话鉴权）。
        .route("/api/keys/rotate", post(keys_rotate))
        // 桌面扫码登录：建票（PKCE 流入口）+ 桥碎片实际使用的带 challenge_id 路径。
        .route("/api/qr/login", post(qr_create))
        .route("/api/qr/login/scan", post(qr_scan))
        .route("/api/qr/login/bind", post(qr_bind_shorthand))
        .route("/api/qr/login/refresh", post(qr_refresh_shorthand))
        .route("/api/qr/login/{challenge_id}/approve", post(qr_approve))
        .route("/api/qr/login/{challenge_id}/reject", post(qr_reject))
        .route("/api/qr/login/{challenge_id}/bind", post(qr_bind))
        .route("/api/qr/login/{challenge_id}/refresh", post(qr_refresh))
        .route("/api/qr/login/{challenge_id}/exchange", post(qr_exchange))
        .route("/api/qr/login/{challenge_id}", get(qr_poll))
        // 刷新令牌旋转（公开）：旧 refresh 一次性失效，签发新 access+refresh。
        .route("/api/auth/refresh", post(auth_refresh))
        // 隐私策略评估（会话鉴权，纯函数判定）。
        .route("/api/privacy/evaluate", post(privacy_evaluate))
        .with_state(state);
    Ok(router)
}

/// 建票计数表后台低频清理：45s 一轮，每轮限量删除过期桶（≤100 行），
/// 避免 `identity_qr_create_counter` 随时间膨胀。多实例各自运行也安全：
/// DELETE 按 `expires_at` 条件幂等，且与建票路径的顺带清理同语义。
fn spawn_qr_counter_sweeper(platform: PlatformState) {
    tokio::spawn(async move {
        let mut ticker =
            tokio::time::interval(Duration::from_secs(qr_rate::QR_CREATE_SWEEP_INTERVAL_SECS));
        // 跳过启动后的首次立即 tick，避免与启动迁移抢同一把库锁。
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let p = platform.clone();
            let ran = tokio::task::spawn_blocking(move || {
                let Ok(conn) = p.db().lock() else {
                    return;
                };
                let exec = SqliteExec(&conn);
                let _ =
                    qr_rate::sweep_expired_with(&exec, now_ms(), qr_rate::QR_CREATE_SWEEP_LIMIT);
            })
            .await;
            if let Err(join_err) = ran {
                tracing::warn!(%join_err, "qr counter sweeper blocking task failed");
            }
        }
    });
}

/// 身份挑战码哈希 pepper：优先环境变量，缺省用开发固定值（仅本地/CI；生产由
/// `check_secrets` 与部署注入稳定密钥）。pepper 只用于服务端哈希，绝不回传。
fn identity_pepper() -> Vec<u8> {
    crate::non_empty_env("WXLIKE_IDENTITY_PEPPER")
        .map(|s| s.into_bytes())
        .unwrap_or_else(|| b"wxlike-dev-identity-pepper-change-me".to_vec())
}

fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

/// 阻塞池内执行的同步 DB 段：持连接锁跑 `f`，锁中毒映射成 500。
///
/// 必须是**同步 `fn`**：ADR-28 静态守卫只扫描 `async fn` 函数体的文本形状，
/// `db().lock()` 即使写在 `spawn_blocking` 闭包里也会被判违规；把锁下沉到同步
/// 辅助函数后，async 侧只负责 `spawn_blocking` 调度，与文件内其它阻塞段一致。
fn db_value_blocking<F>(platform: &PlatformState, f: F) -> Result<Value, Response>
where
    F: FnOnce(&rusqlite::Connection) -> Result<Value, Response> + Send + 'static,
{
    let conn = match platform.db().lock() {
        Ok(c) => c,
        Err(_) => return Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")),
    };
    f(&conn)
}

/// 同步 DB 段进阻塞池；闭包返回 `Result<Value, Response>`，错误已映射成 HTTP 响应。
async fn db_value<F>(platform: &PlatformState, f: F) -> Result<Value, Response>
where
    F: FnOnce(&rusqlite::Connection) -> Result<Value, Response> + Send + 'static,
{
    let p = platform.clone();
    let ran = tokio::task::spawn_blocking(move || db_value_blocking(&p, f)).await;
    match ran {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(r)) => Err(r),
        Err(_) => Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")),
    }
}

/// 同步平台门面调用（session pair 签发/旋转）进阻塞池（ADR-28）：
/// 门面内部走 rusqlite 与事务，async handler 不持连接锁跨 await。
async fn platform_call<T, F>(
    platform: &PlatformState,
    f: F,
) -> Result<T, wxlike_platform::PlatformError>
where
    T: Send + 'static,
    F: FnOnce(&wxlike_platform::Platform) -> Result<T, wxlike_platform::PlatformError>
        + Send
        + 'static,
{
    let p = platform.clone();
    tokio::task::spawn_blocking(move || f(&p))
        .await
        .map_err(|join_err| {
            wxlike_platform::PlatformError::Internal(format!("platform blocking task: {join_err}"))
        })?
}

/// identity 域错误 → 稳定 HTTP 状态码 + 分类码。
fn id_error_response(e: &IdError) -> Response {
    let (status, code) = match e {
        IdError::BadInput(_) => (StatusCode::BAD_REQUEST, "BAD_INPUT"),
        IdError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "LOGIN_CHALLENGE_INVALID"),
        IdError::Forbidden(_) => (StatusCode::FORBIDDEN, "FORBIDDEN"),
        IdError::NotFound(_) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
        IdError::Conflict(_) => (StatusCode::CONFLICT, "CONFLICT"),
        IdError::Expired => (StatusCode::GONE, "EXPIRED"),
        IdError::RateLimited { .. } => (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED"),
        IdError::Corrupt(_) | IdError::Db(_) | IdError::Storage(_) | IdError::Json(_) => {
            (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")
        }
    };
    err_response(status, code)
}

fn require_str<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}

/// 契约 `default_cc`：`+` 后 1–3 位数字（`^\+[0-9]{1,3}$`）。
fn valid_default_cc(cc: &str) -> bool {
    cc.starts_with('+')
        && (2..=4).contains(&cc.len())
        && cc[1..].chars().all(|c| c.is_ascii_digit())
}

// ---------------------------------------------------------------------------
// 登录方式
// ---------------------------------------------------------------------------

/// `GET /api/login/methods`：当前构建可用的登录方式。短信通道未配置时如实标
/// `available:false`，不假装可发短信；密码登录走平台既有 `/api/login`。
async fn login_methods() -> Response {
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
async fn login_challenge(State(s): State<IdentityState>, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(phone) = require_str(&payload, "phone") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let purpose_raw = payload
        .get("purpose")
        .and_then(|v| v.as_str())
        .unwrap_or("login");
    let Some(purpose) = SmsPurpose::parse(purpose_raw) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    // 契约 challenge.default_cc：`+` 开头 1–3 位数字；缺省 +86。
    let default_cc = payload
        .get("default_cc")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("+86");
    if !valid_default_cc(default_cc) {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    let device_id = payload
        .get("device_id")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let ip = payload.get("ip").and_then(|v| v.as_str()).unwrap_or("");
    let phone = phone.to_string();
    let default_cc = default_cc.to_string();
    let device_id = device_id.to_string();
    let ip = ip.to_string();

    let result = db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        let issued = sms_channel::issue_and_deliver_with(
            &exec,
            &UnconfiguredSmsSender,
            &sms_channel::IssueAndDeliverInput {
                phone_raw: &phone,
                default_cc: &default_cc,
                purpose,
                device_id: &device_id,
                ip: &ip,
                pepper: &identity_pepper(),
                limits: DEFAULT_LIMITS,
                now: now_ms(),
            },
        );
        match issued {
            Ok(issued) => Ok(json!({
                "challenge_id": issued.id,
                "expires_at": issued.expires_at,
                "expires_at_ms": issued.expires_at,
                "resend_after_ms": issued.resend_after,
                "default_cc": default_cc,
                "delivery": "sms",
                "delivered": true
            })),
            Err(sms_channel::SmsIssueError::Delivery { source, .. }) => match source {
                sms_channel::SmsSendError::NotConfigured(_) => Err(err_response(
                    StatusCode::NOT_IMPLEMENTED,
                    "SMS_CHANNEL_NOT_CONFIGURED",
                )),
                sms_channel::SmsSendError::RateLimited { .. } => Err(err_response(
                    StatusCode::TOO_MANY_REQUESTS,
                    "SMS_RATE_LIMITED",
                )),
                sms_channel::SmsSendError::Provider { .. } => {
                    Err(err_response(StatusCode::BAD_GATEWAY, "SMS_PROVIDER_ERROR"))
                }
            },
            Err(sms_channel::SmsIssueError::Challenge(e)) => Err(id_error_response(&e)),
        }
    })
    .await;

    match result {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(r) => r,
    }
}

/// `POST /api/login/verify`（公开）：校验验证码状态机；通过后经平台会话门面签发
/// 真实 Bearer token（不绕过鉴权中间件）。短信未配置时该路径在默认构建不可达。
async fn login_verify(State(s): State<IdentityState>, body: Bytes) -> Response {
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

    let verified = db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        match login_challenge::verify_with(
            &exec,
            &challenge_id,
            &code,
            &identity_pepper(),
            now_ms(),
        ) {
            Ok(verified) => Ok(json!({ "phone_e164": verified.phone_e164 })),
            Err(e) => Err(id_error_response(&e)),
        }
    })
    .await;

    let phone = match verified {
        Ok(v) => v["phone_e164"].as_str().unwrap_or_default().to_string(),
        Err(r) => return r,
    };
    if phone.is_empty() {
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL");
    }
    // 经公开门面签发平台 session pair：access 落平台 sessions 表，refresh 走
    // identity_refresh 链（独立随机值，与 access 不同），同一 sid 归组。
    let ttl_ms = s.platform.options().session_ttl_ms;
    let pair = match platform_call(&s.platform, move |p| {
        p.issue_session_pair(&phone, "user", ttl_ms)
    })
    .await
    {
        Ok(pair) => pair,
        Err(err) => {
            tracing::warn!(%err, "login verify 签发平台会话失败");
            return err_response(StatusCode::INTERNAL_SERVER_ERROR, "SESSION_ISSUANCE_FAILED");
        }
    };
    if pair.access_token == pair.refresh_token {
        tracing::error!("login verify 签发的 access/refresh 相同，拒绝返回");
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "SESSION_ISSUANCE_FAILED");
    }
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

/// `POST /api/login/resend`（公开；mobile 契约路径 `/api/v1/identity/login/resend`
/// 共用本 handler）：按同一 challenge 重发语义实现。
///
/// * 限流：同手机号（mobile 重发常不带 phone，则退化为按 challenge_id）60s 内只发
///   一次，超出回 429 `SMS_RESEND_TOO_SOON`；
/// * 短信供应商缺失：通过限流与参数校验后诚实回 501 `SMS_CHANNEL_NOT_CONFIGURED`，
///   不生成/回显验证码。
async fn login_resend(State(s): State<IdentityState>, body: Bytes) -> Response {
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
    let phone = payload
        .get("phone")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|p| !p.is_empty());
    // 限流键：优先手机号；mobile 控制器重发时未保留 phone，按 challenge_id 关联。
    let key = match phone {
        Some(p) => format!("phone:{p}"),
        None => format!("cid:{challenge_id}"),
    };
    let now = now_ms();
    {
        let mut cooldown = s
            .resend_cooldown
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(last) = cooldown.get(&key) {
            if now - last < RESEND_COOLDOWN_MS {
                return err_response(StatusCode::TOO_MANY_REQUESTS, "SMS_RESEND_TOO_SOON");
            }
        }
        cooldown.insert(key, now);
    }
    // 本构建未接短信供应商：fail-closed 501（与 challenge 同口径）。
    err_response(StatusCode::NOT_IMPLEMENTED, "SMS_CHANNEL_NOT_CONFIGURED")
}

// ---------------------------------------------------------------------------
// 设备密钥轮换
// ---------------------------------------------------------------------------

/// `POST /api/keys/rotate`（会话鉴权）：校验 actor 与请求形状；服务端密钥库装配
/// 补齐前诚实 501，不伪造轮换代次。
async fn keys_rotate(State(s): State<IdentityState>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(actor) = actor_of(&s.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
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

// ---------------------------------------------------------------------------
// 扫码登录（G02-07）
// ---------------------------------------------------------------------------

fn qr_state_json(state: PollState) -> Value {
    let s = match state {
        PollState::Pending => "pending",
        PollState::Scanned => "scanned",
        PollState::Approved => "approved",
        PollState::Rejected => "rejected",
        PollState::Expired => "expired",
    };
    json!({ "state": s })
}

/// `POST /api/qr/login` 成功响应的唯一组装点。
///
/// * `qr_content` 是桌面端扫码用的统一串（`wxlike://login?qr_id=...&secret=...`），
///   桌面端不再自行拼接；
/// * `secret` 一次性，只在本次 create 响应返回，poll/scan/approve/exchange 不回传；
/// * 保留 `qr_id`/`ticket`/`expires_at`/`poll_interval_ms` 等既有字段兼容旧客户端
///   （`ticket` 与 `qr_id` 同值，是旧桥字段别名）。
fn qr_create_response(t: &qr_login::Ticket) -> Value {
    json!({
        "qr_id": t.id,
        "ticket": t.id,
        "secret": t.secret,
        "qr_content": qr_login::login_qr_content(&t.id, &t.secret),
        "expires_at": t.expires_at,
        "poll_interval_ms": t.poll_interval_ms,
        "verifier_required": true,
        "bind_endpoint": format!("/api/qr/login/{}/bind", t.id),
    })
}

/// `POST /api/qr/login/{id}/refresh` 成功响应：刷新产生**新票**，新 secret 与
/// `qr_content` 同样只在本次响应返回一次；旧票已被域内作废旧。
fn qr_refresh_response(t: &qr_login::Ticket) -> Value {
    json!({
        "challenge_id": t.id,
        "qr_id": t.id,
        "ticket": t.id,
        "secret": t.secret,
        "qr_content": qr_login::login_qr_content(&t.id, &t.secret),
        "expires_at": t.expires_at,
        "poll_interval_ms": t.poll_interval_ms,
    })
}

/// `POST /api/qr/login`（公开）：PKCE 扫码流建票入口。
///
/// 建票落 `identity_qr`（pending，只存 secret 摘要），返回一次性扫码 secret 与
/// 过期时间；桌面端随后自行生成 PKCE verifier 调 `/api/qr/login/{id}/bind`。
/// 限流走共享库 `identity_qr_create_counter`（固定 60s 对齐桶，原子 UPSERT）：
/// 同一 device_id（请求体可选，键前缀 `device:`）或客户端 IP（`ip:`）每桶最多 10 张，
/// 超限 429 `QR_RATE_LIMITED` 并带 `retry_after_ms`；计数存储失败 fail-closed 回
/// 503 `RATE_LIMIT_UNAVAILABLE`，不回退内存表。TTL 默认 120s，可用
/// `WXLIKE_QR_TTL_MS` 覆盖。
async fn qr_create(
    State(s): State<IdentityState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    // 请求体可空（桌面端也可不带 device_id）；但非空且非法 JSON 仍 400。
    let payload = if body.is_empty() {
        Value::Object(Default::default())
    } else {
        match parse_json(&body) {
            Some(v) => v,
            None => return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT"),
        }
    };
    let device_id = payload
        .get("device_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let ip = peer.ip().to_string();
    // 共享库计数键：device_id 优先（加前缀防与 IP 撞桶），否则归一化客户端 IP。
    let rate_key = qr_rate::normalize_key(device_id.as_deref(), &ip);
    let now = now_ms();
    // 多实例共享存储原子计数（UPSERT ... RETURNING count）。计数写/读失败
    // fail-closed 回 503 RATE_LIMIT_UNAVAILABLE：绝不退化为内存表或静默放行。
    let quota = match db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        // 建票路径顺带限量清理过期桶（≤100 行）；清理失败不阻断，计数本身失败会 503。
        let _ = qr_rate::sweep_expired_with(&exec, now, qr_rate::QR_CREATE_SWEEP_LIMIT);
        qr_rate::count_and_check_with(
            &exec,
            &rate_key,
            now,
            qr_rate::QR_CREATE_LIMIT,
            qr_rate::QR_CREATE_WINDOW_MS,
        )
        .map(|q| {
            json!({
                "count": q.count,
                "limit": q.limit,
                "retry_after_ms": q.retry_after_ms,
                "bucket_start": q.bucket_start,
                "expires_at": q.expires_at,
            })
        })
        .map_err(|e| {
            tracing::warn!(%e, "qr create rate counter unavailable");
            err_response(StatusCode::SERVICE_UNAVAILABLE, "RATE_LIMIT_UNAVAILABLE")
        })
    })
    .await
    {
        Ok(v) => v,
        Err(r) => return r,
    };
    let count = quota["count"].as_i64().unwrap_or(0);
    let limit = quota["limit"].as_i64().unwrap_or(qr_rate::QR_CREATE_LIMIT);
    let retry_after_ms = quota["retry_after_ms"]
        .as_i64()
        .unwrap_or(qr_rate::QR_CREATE_WINDOW_MS);
    if count > limit {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": "QR_RATE_LIMITED",
                "retry_after_ms": retry_after_ms,
                "limit": limit,
                "window_ms": qr_rate::QR_CREATE_WINDOW_MS,
            })),
        )
            .into_response();
    }
    let ttl_ms = std::env::var("WXLIKE_QR_TTL_MS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(QR_CREATE_DEFAULT_TTL_MS);
    let ticket = match db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        qr_login::create_with_ttl(&exec, now, ttl_ms)
            .map(|t| qr_create_response(&t))
            .map_err(|e| id_error_response(&e))
    })
    .await
    {
        Ok(v) => v,
        Err(r) => return r,
    };
    (StatusCode::OK, Json(ticket)).into_response()
}

/// `POST /api/qr/login/scan`（公开，二维码 secret 即能力凭据；若带会话则记录扫描者）。
async fn qr_scan(State(s): State<IdentityState>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(secret) = require_str(&payload, "secret") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let scanner = actor_of(&s.platform, &headers).unwrap_or_default();
    let secret = secret.to_string();
    let result = db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        match qr_login::scan_with(&exec, &secret, &scanner, now_ms()) {
            Ok(view) => Ok(json!({
                "challenge_id": view.challenge_id,
                "platform": view.platform,
                "label": view.label,
                "ip_hint": view.ip_hint
            })),
            Err(e) => Err(id_error_response(&e)),
        }
    })
    .await;
    match result {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(r) => r,
    }
}

/// `POST /api/qr/login/{id}/approve`（手机端会话鉴权）。
async fn qr_approve(
    State(s): State<IdentityState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    qr_decide(&s, &id, &headers, &body, true).await
}

/// `POST /api/qr/login/{id}/reject`（手机端会话鉴权）。
async fn qr_reject(
    State(s): State<IdentityState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    qr_decide(&s, &id, &headers, &body, false).await
}

async fn qr_decide(
    s: &IdentityState,
    id: &str,
    headers: &HeaderMap,
    body: &Bytes,
    approve: bool,
) -> Response {
    let Some(actor) = actor_of(&s.platform, headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    if parse_json(body).is_none() {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    let id = id.to_string();
    let result = db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        let res = if approve {
            qr_login::approve_with(&exec, &id, &actor, now_ms())
        } else {
            qr_login::reject_with(&exec, &id, &actor, now_ms())
        };
        match res {
            Ok(()) => Ok(json!({ "ok": true })),
            Err(e) => Err(id_error_response(&e)),
        }
    })
    .await;
    match result {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(r) => r,
    }
}

/// `POST /api/qr/login/{id}/bind`（**公开**；发起端桌面尚未登录，凭建票一次性
/// `secret` + 本地 PKCE `verifier` 证明持有票据，不要求 Bearer）。
async fn qr_bind(State(s): State<IdentityState>, Path(id): Path<String>, body: Bytes) -> Response {
    qr_bind_inner(&s, &id, &body).await
}

/// `POST /api/qr/login/bind`（任务点名短路径；challenge_id 放 body）。
async fn qr_bind_shorthand(State(s): State<IdentityState>, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(id) = require_str(&payload, "challenge_id") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    qr_bind_inner(&s, id, &body).await
}

/// 公开 bind 实现：secret 必须匹配该 qr_id、未过期、未被消费；重复同 verifier 幂等，
/// 不同 verifier 409。**不做 `actor_of` Bearer 校验**（发起端未登录）。
async fn qr_bind_inner(s: &IdentityState, id: &str, body: &Bytes) -> Response {
    let Some(payload) = parse_json(body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(secret) = require_str(&payload, "secret") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(verifier) = require_str(&payload, "verifier") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(device_id) = require_str(&payload, "device_id") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(platform) = require_str(&payload, "platform") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let label = payload.get("label").and_then(|v| v.as_str()).unwrap_or("");
    let ip_hint = payload
        .get("ip_hint")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let id = id.to_string();
    let secret = secret.to_string();
    let verifier = verifier.to_string();
    let device_id = device_id.to_string();
    let platform = platform.to_string();
    let label = label.to_string();
    let ip_hint = ip_hint.to_string();
    let result = db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        match qr_login::bind_with_secret_with(
            &exec,
            &qr_login::QrBindInput {
                id: &id,
                secret: &secret,
                verifier: &verifier,
                device_id: &device_id,
                platform: &platform,
                label: &label,
                ip_hint: &ip_hint,
                now: now_ms(),
            },
        ) {
            Ok(outcome) => Ok(json!({
                "bound": true,
                "already_bound": !outcome.newly_bound,
            })),
            Err(e) => Err(qr_bind_error_response(&e)),
        }
    })
    .await;
    match result {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(r) => r,
    }
}

/// 公开 bind 域错误 → 冻结契约状态码 + 分类码。
fn qr_bind_error_response(e: &qr_login::QrBindError) -> Response {
    use qr_login::QrBindError as E;
    match e {
        E::NotFound => err_response(StatusCode::NOT_FOUND, "QR_NOT_FOUND"),
        E::Expired => err_response(StatusCode::GONE, "QR_EXPIRED"),
        E::AlreadyConsumed => err_response(StatusCode::CONFLICT, "QR_ALREADY_CONSUMED"),
        E::BadSecret => err_response(StatusCode::UNAUTHORIZED, "QR_SECRET_INVALID"),
        E::BadVerifier => err_response(StatusCode::UNAUTHORIZED, "QR_VERIFIER_INVALID"),
        E::AlreadyBound => err_response(StatusCode::CONFLICT, "QR_BIND_CONFLICT"),
        E::BadInput(_) => err_response(StatusCode::BAD_REQUEST, "BAD_INPUT"),
        E::Storage(id_err) => id_error_response(id_err),
    }
}

/// `POST /api/qr/login/{id}/refresh`（公开，凭 PKCE verifier）。
async fn qr_refresh(
    State(s): State<IdentityState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    qr_refresh_inner(&s, &id, &body).await
}

/// `POST /api/qr/login/refresh`（任务点名短路径；challenge_id 放 body）。
async fn qr_refresh_shorthand(State(s): State<IdentityState>, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(id) = require_str(&payload, "challenge_id") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    qr_refresh_inner(&s, id, &body).await
}

async fn qr_refresh_inner(s: &IdentityState, id: &str, body: &Bytes) -> Response {
    let Some(payload) = parse_json(body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(verifier) = require_str(&payload, "verifier") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let id = id.to_string();
    let verifier = verifier.to_string();
    let result = db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        match qr_login::refresh_with(&exec, &id, &verifier, now_ms()) {
            Ok(ticket) => Ok(qr_refresh_response(&ticket)),
            Err(e) => Err(id_error_response(&e)),
        }
    })
    .await;
    match result {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(r) => r,
    }
}

/// `GET /api/qr/login/{id}?verifier=`（公开轮询，PKCE 校验在域内）。
async fn qr_poll(
    State(s): State<IdentityState>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some(verifier) = q
        .get("verifier")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
    else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let id = id.to_string();
    let verifier = verifier.to_string();
    let result = db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        match qr_login::poll_with(&exec, &id, &verifier, now_ms()) {
            Ok(state) => Ok(qr_state_json(state)),
            Err(e) => Err(id_error_response(&e)),
        }
    })
    .await;
    match result {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(r) => r,
    }
}

/// `POST /api/qr/login/{id}/exchange`（公开，PKCE verifier 即能力凭据）。
///
/// 一次性兑换：域内用条件 UPDATE 原子消费票据（`state='approved' AND
/// consumed_at IS NULL`），**消费成功后**才经平台门面签发真实 session pair。
/// 绝不把 identity 的 `SessionGrant` 当平台 token 返回。错误码/状态码冻结于
/// `docs/plan/identity.md` 第 7 节。
async fn qr_exchange(
    State(s): State<IdentityState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(verifier) = require_str(&payload, "verifier") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let id = id.clone();
    let verifier = verifier.to_string();
    // 可选设备明细（请求体提供；缺失由域内回退 bind 绑定，不编造）。
    let device = qr_login::QrExchangeDevice {
        device_id: require_str(&payload, "device_id").map(str::to_string),
        platform: require_str(&payload, "platform").map(str::to_string),
        user_agent: payload
            .get("user_agent")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                payload
                    .get("device_name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            }),
    };
    // 第一段（阻塞池）：定位 + 分类 + 原子抢占消费 + 登记 identity_device；
    // 闭包结束即提交/释放锁。
    let claim = match db_value(&s.platform, move |conn| {
        let exec = SqliteExec(conn);
        match qr_login::consume_exchange_with_device(&exec, &id, &verifier, now_ms(), Some(&device))
        {
            Ok(claim) => Ok(json!({
                "user_id": claim.user_id,
                "device_id": claim.device_id,
                "platform": claim.platform,
                "label": claim.label,
                "ip_hint": claim.ip_hint,
            })),
            Err(e) => Err(qr_exchange_error_response(&e)),
        }
    })
    .await
    {
        Ok(v) => v,
        Err(r) => return r,
    };
    let user_id = claim["user_id"].as_str().unwrap_or_default().to_string();
    if user_id.is_empty() {
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "SESSION_ISSUANCE_FAILED");
    }
    // 平台 sessions 行设备明细：优先 label（可能是 UA），其次 platform；空值由门面记 unknown。
    let session_device = SessionDevice {
        device_id: Some(claim["device_id"].as_str().unwrap_or_default().to_string()),
        device_name: Some(
            claim["label"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| claim["platform"].as_str())
                .unwrap_or("unknown")
                .to_string(),
        ),
        ip: Some(claim["ip_hint"].as_str().unwrap_or_default().to_string()),
    };
    // 第二段（消费已落库）：签发平台 session pair；签发失败不退回已消费票据。
    let ttl_ms = s.platform.options().session_ttl_ms;
    let pair = match platform_call(&s.platform, move |p| {
        p.issue_session_pair_with_device(&user_id, "user", ttl_ms, Some(&session_device))
    })
    .await
    {
        Ok(pair) => pair,
        Err(err) => {
            tracing::warn!(%err, "qr exchange 签发平台会话失败");
            return err_response(StatusCode::INTERNAL_SERVER_ERROR, "SESSION_ISSUANCE_FAILED");
        }
    };
    if pair.access_token == pair.refresh_token {
        tracing::error!("qr exchange 签发的 access/refresh 相同，拒绝返回");
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "SESSION_ISSUANCE_FAILED");
    }
    (
        StatusCode::OK,
        Json(json!({
            "access_token": pair.access_token,
            "refresh_token": pair.refresh_token,
            "expires_at": pair.expires_at,
            "audience": pair.audience,
            "user_id": pair.user_id,
            "sid": pair.sid,
        })),
    )
        .into_response()
}

/// QR 兑换域错误 → 冻结契约状态码 + 分类码。
fn qr_exchange_error_response(e: &qr_login::QrExchangeConsumeError) -> Response {
    use qr_login::QrExchangeConsumeError as E;
    match e {
        E::NotFound => err_response(StatusCode::NOT_FOUND, "QR_NOT_FOUND"),
        E::Expired => err_response(StatusCode::GONE, "QR_EXPIRED"),
        E::AlreadyConsumed => err_response(StatusCode::CONFLICT, "QR_ALREADY_CONSUMED"),
        E::NotConfirmed => err_response(StatusCode::CONFLICT, "QR_NOT_CONFIRMED"),
        E::BadVerifier => err_response(StatusCode::UNAUTHORIZED, "QR_VERIFIER_INVALID"),
        E::DeviceConflict => err_response(StatusCode::CONFLICT, "QR_DEVICE_CONFLICT"),
        E::Storage(id_err) => id_error_response(id_err),
    }
}

/// `POST /api/auth/refresh`（公开）：refresh_token 旋转签发新 access+refresh。
///
/// 旧 refresh 经 `identity_refresh.used_at` 条件更新一次性失效（并发只有一个
/// 赢家，重放吊销整条链）；无效/过期/已消费/已撤销/重放/非 user audience 统一
/// 401 `REFRESH_INVALID`。
async fn auth_refresh(State(s): State<IdentityState>, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(refresh_token) = require_str(&payload, "refresh_token") else {
        return err_response(StatusCode::UNAUTHORIZED, "REFRESH_INVALID");
    };
    let refresh_token = refresh_token.to_string();
    let pair = match platform_call(&s.platform, move |p| {
        p.rotate_session_refresh(&refresh_token)
    })
    .await
    {
        Ok(pair) => pair,
        Err(wxlike_platform::PlatformError::Unauthorized) => {
            return err_response(StatusCode::UNAUTHORIZED, "REFRESH_INVALID");
        }
        Err(err) => {
            tracing::warn!(%err, "auth refresh 旋转失败");
            return err_response(StatusCode::INTERNAL_SERVER_ERROR, "REFRESH_FAILED");
        }
    };
    if pair.access_token == pair.refresh_token {
        return err_response(StatusCode::INTERNAL_SERVER_ERROR, "REFRESH_FAILED");
    }
    (
        StatusCode::OK,
        Json(json!({
            "access_token": pair.access_token,
            "refresh_token": pair.refresh_token,
            "expires_at": pair.expires_at,
            "audience": pair.audience,
            "user_id": pair.user_id,
            "sid": pair.sid,
        })),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// 隐私策略评估（G02-05，纯函数）
// ---------------------------------------------------------------------------

/// `POST /api/privacy/evaluate`（会话鉴权）：输入 viewer/prefs，输出可见性、
/// 可搜索维度、陌生人消息、已读回执与通知判定。规则全部在 `wxlike-security::privacy`。
async fn privacy_evaluate(
    State(s): State<IdentityState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(_actor) = actor_of(&s.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(viewer_v) = payload.get("viewer") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(prefs_v) = payload.get("prefs") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };

    let viewer = Viewer {
        is_self: viewer_v["is_self"].as_bool().unwrap_or(false),
        is_friend: viewer_v["is_friend"].as_bool().unwrap_or(false),
        blocked: viewer_v["blocked"].as_bool().unwrap_or(false),
    };
    let prefs = PrivacyPrefs {
        discover_by_phone: prefs_v["discover_by_phone"].as_bool().unwrap_or(false),
        discover_by_id: prefs_v["discover_by_id"].as_bool().unwrap_or(true),
        allow_stranger_msg: prefs_v["allow_stranger_msg"].as_bool().unwrap_or(true),
        read_receipts: prefs_v["read_receipts"].as_bool().unwrap_or(true),
    };

    let visibility = match privacy::profile_visibility(viewer, prefs) {
        privacy::Visibility::Visible => "visible",
        privacy::Visibility::Limited => "limited",
        privacy::Visibility::Hidden => "hidden",
    };
    let searchable_phone = privacy::searchable_by(prefs, SearchKey::Phone, viewer.is_self);
    let searchable_id = privacy::searchable_by(prefs, SearchKey::AccountId, viewer.is_self);
    let may_send_stranger = privacy::may_send_stranger(viewer, prefs);
    let may_read_receipts = privacy::may_read_receipts(viewer, prefs);

    // 通知判定：把 prefs 对象摊成 BTreeMap 供 MapPrefs 读取 on/true 口径。
    let mut map = std::collections::BTreeMap::new();
    if let Some(obj) = prefs_v.as_object() {
        for (k, v) in obj {
            if let Some(b) = v.as_bool() {
                map.insert(
                    k.clone(),
                    if b {
                        "on".to_string()
                    } else {
                        "off".to_string()
                    },
                );
            }
        }
    }
    let quiet_hours = payload["in_quiet_hours"].as_bool().unwrap_or(false);
    let notify_kind = match payload.get("notify_kind").and_then(|v| v.as_str()) {
        Some("group_message") => NotifyKind::GroupMessage,
        Some("mention") => NotifyKind::Mention,
        Some("call") => NotifyKind::Call,
        _ => NotifyKind::DirectMessage,
    };
    let decision = privacy::notification(&MapPrefs(&map), notify_kind, quiet_hours);

    Json(json!({
        "visibility": visibility,
        "searchable": { "phone": searchable_phone, "account_id": searchable_id },
        "may_send_stranger": may_send_stranger,
        "may_read_receipts": may_read_receipts,
        "notification": {
            "deliver": decision.deliver,
            "sound": decision.sound,
            "preview": decision.preview
        }
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticket() -> qr_login::Ticket {
        qr_login::Ticket {
            id: "qid123".to_string(),
            secret: "sec456".to_string(),
            expires_at: 1_700_000_000_000,
            poll_interval_ms: 2_000,
        }
    }

    #[test]
    fn create_response_carries_unified_qr_content_and_legacy_aliases() {
        let v = qr_create_response(&ticket());
        assert_eq!(
            v["qr_content"].as_str(),
            Some("wxlike://login?qr_id=qid123&secret=sec456")
        );
        assert_eq!(v["qr_id"].as_str(), Some("qid123"));
        // 旧桥按 ticket 取 id：与 qr_id 同值别名，不破坏旧客户端。
        assert_eq!(v["ticket"].as_str(), Some("qid123"));
        assert_eq!(v["secret"].as_str(), Some("sec456"));
        assert_eq!(v["expires_at"].as_i64(), Some(1_700_000_000_000));
        assert_eq!(v["poll_interval_ms"].as_i64(), Some(2_000));
        assert_eq!(v["verifier_required"].as_bool(), Some(true));
        assert_eq!(
            v["bind_endpoint"].as_str(),
            Some("/api/qr/login/qid123/bind")
        );
    }

    #[test]
    fn refresh_response_carries_qr_content_and_aliases() {
        let v = qr_refresh_response(&ticket());
        assert_eq!(
            v["qr_content"].as_str(),
            Some("wxlike://login?qr_id=qid123&secret=sec456")
        );
        assert_eq!(v["challenge_id"].as_str(), Some("qid123"));
        assert_eq!(v["qr_id"].as_str(), Some("qid123"));
        assert_eq!(v["ticket"].as_str(), Some("qid123"));
        assert_eq!(v["secret"].as_str(), Some("sec456"));
    }
}
