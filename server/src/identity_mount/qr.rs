//! 桌面扫码登录（G02-07）：建票 / 扫描 / 批准 / 拒绝 / 绑定 / 刷新 / 轮询 / 兑换。
//!
//! 公开路由路径、错误码与鉴权行为与拆分前 `identity_mount.rs` 完全一致。

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use wxlike_api::client_ip::TrustedClientIp;
use wxlike_identity::qr_login::{self, PollState};
use wxlike_identity::qr_rate;
use wxlike_platform::storage::sql_port::StorageSqlExec;
use wxlike_platform::{AccountSessions, SessionDevice, SessionPair};

use crate::mount_common::{actor_or_response, err_response, parse_json};

use super::support::{
    db_value, id_error_response, now_ms, require_str, IdentityState, QR_CREATE_DEFAULT_TTL_MS,
};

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
pub(super) fn qr_create_response(t: &qr_login::Ticket) -> Value {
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
pub(super) fn qr_refresh_response(t: &qr_login::Ticket) -> Value {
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

/// 阻塞 DB 段成功 → 200 JSON；失败 → 已映射好的 HTTP 响应。
/// 各扫码 handler 的 `db_value(...).await` 收尾统一走这里，避免重复 match 样板。
pub(super) fn json_ok(result: Result<Value, Response>) -> Response {
    match result {
        Ok(value) => (StatusCode::OK, Json(value)).into_response(),
        Err(response) => response,
    }
}

/// 会话签发/旋转成功响应的唯一组装点（qr exchange 与 auth refresh 共用，字段契约冻结）。
pub(super) fn session_pair_response(pair: &SessionPair) -> Response {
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

/// 请求体为空时按空对象处理；非空但非法 JSON 返回 `None`（调用方回 400）。
fn parse_body_or_empty(body: &Bytes) -> Option<Value> {
    if body.is_empty() {
        Some(Value::Object(Default::default()))
    } else {
        parse_json(body)
    }
}

/// 可选的设备标识：去空白、非空且不超过 64 字符才保留（超长串不进限流键，
/// 避免未鉴权请求用超大 device_id 撑大 counter 表）。
fn parse_optional_device_id(payload: &Value) -> Option<String> {
    payload
        .get("device_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 64)
        .map(str::to_string)
}

/// 计数结果 → 建票限流响应 JSON（字段形状冻结）。
fn quota_json(q: &qr_rate::QrCreateQuota) -> Value {
    json!({
        "count": q.count,
        "limit": q.limit,
        "retry_after_ms": q.retry_after_ms,
        "bucket_start": q.bucket_start,
        "expires_at": q.expires_at,
    })
}

/// 建票限流计数（阻塞池内）：顺带清理过期桶，计数失败 fail-closed 回 503。
///
/// #636 P1：真实连接 IP 桶**永远**参与计数；请求体里的 `device_id` 只能额外
/// 加一个设备桶，**不能替代** IP 桶——否则未鉴权调用方每次随机伪造 device_id
/// 即可绕过限流并持续膨胀 counter/qr 表。任一桶超限即拒绝。
async fn create_quota_blocking(
    exec: &StorageSqlExec<'_>,
    ip: &str,
    device_id: Option<&str>,
    now: i64,
) -> Result<Value, Response> {
    // 建票路径顺带限量清理过期桶（≤100 行）；清理失败不阻断，计数本身失败会 503。
    let _ = qr_rate::sweep_expired_with(exec, now, qr_rate::QR_CREATE_SWEEP_LIMIT).await;
    // IP 桶是不可被请求体替换的独立兜底桶（键前缀 `ip:`）。
    let ip_key = qr_rate::normalize_key(None, ip);
    let ip_quota = qr_rate::count_and_check_with(
        exec,
        &ip_key,
        now,
        qr_rate::QR_CREATE_LIMIT,
        qr_rate::QR_CREATE_WINDOW_MS,
    )
    .await
    .map_err(|e| {
        tracing::warn!(%e, "qr create rate counter unavailable");
        err_response(StatusCode::SERVICE_UNAVAILABLE, "RATE_LIMIT_UNAVAILABLE")
    })?;
    if !ip_quota.allowed() {
        return Ok(quota_json(&ip_quota));
    }
    // 设备桶仅在客户端提供合法 device_id 时额外计数（键前缀 `device:`）。
    if let Some(device) = device_id {
        let device_key = qr_rate::normalize_key(Some(device), ip);
        let device_quota = qr_rate::count_and_check_with(
            exec,
            &device_key,
            now,
            qr_rate::QR_CREATE_LIMIT,
            qr_rate::QR_CREATE_WINDOW_MS,
        )
        .await
        .map_err(|e| {
            tracing::warn!(%e, "qr create rate counter unavailable");
            err_response(StatusCode::SERVICE_UNAVAILABLE, "RATE_LIMIT_UNAVAILABLE")
        })?;
        if !device_quota.allowed() {
            return Ok(quota_json(&device_quota));
        }
    }
    Ok(quota_json(&ip_quota))
}

/// 超限 → 429 响应；未超限返回 `None`。
fn create_rate_limit_response(quota: &Value) -> Option<Response> {
    let count = quota["count"].as_i64().unwrap_or(0);
    let limit = quota["limit"].as_i64().unwrap_or(qr_rate::QR_CREATE_LIMIT);
    let retry_after_ms = quota["retry_after_ms"]
        .as_i64()
        .unwrap_or(qr_rate::QR_CREATE_WINDOW_MS);
    if count <= limit {
        return None;
    }
    Some(
        (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({
                "error": "QR_RATE_LIMITED",
                "retry_after_ms": retry_after_ms,
                "limit": limit,
                "window_ms": qr_rate::QR_CREATE_WINDOW_MS,
            })),
        )
            .into_response(),
    )
}

/// 建票 TTL：环境变量正数生效，否则用默认 120s。
fn resolve_qr_create_ttl() -> i64 {
    std::env::var("WXLIKE_QR_TTL_MS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(QR_CREATE_DEFAULT_TTL_MS)
}

/// 兑换请求里的可选设备明细（缺失由域内回退 bind 绑定，不编造）。
fn parse_exchange_device(payload: &Value) -> qr_login::QrExchangeDevice {
    qr_login::QrExchangeDevice {
        device_id: require_str(payload, "device_id").map(str::to_string),
        platform: require_str(payload, "platform").map(str::to_string),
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
    }
}

/// 兑换成功 claim → 平台 sessions 行设备明细：优先 label（可能是 UA），其次 platform。
fn build_exchange_session_device(claim: &Value) -> SessionDevice {
    SessionDevice {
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
    }
}

/// 消费已落库后签发平台 session pair；签发失败不退回已消费票据。
async fn issue_exchange_pair(
    s: &IdentityState,
    user_id: String,
    session_device: SessionDevice,
    ttl_ms: u64,
) -> Result<SessionPair, wxlike_platform::PlatformError> {
    s.platform
        .issue_session_pair_with_device(&user_id, "user", ttl_ms, Some(&session_device))
        .await
}

/// `POST /api/qr/login`（公开）：PKCE 扫码流建票入口。
///
/// 建票落 `identity_qr`（pending，只存 secret 摘要），返回一次性扫码 secret 与
/// 过期时间；桌面端随后自行生成 PKCE verifier 调 `/api/qr/login/{id}/bind`。
/// 限流走共享库 `identity_qr_create_counter`（固定 60s 对齐桶，原子 UPSERT）：
/// 真实连接 IP 桶（`ip:`）永远参与，请求体可选 device_id 只额外加设备桶（`device:`），
/// 不能替代 IP 桶；每桶最多 10 张，超限 429 `QR_RATE_LIMITED` 并带 `retry_after_ms`；
/// 计数存储失败 fail-closed 回 503 `RATE_LIMIT_UNAVAILABLE`，不回退内存表。
/// TTL 默认 120s，可用 `WXLIKE_QR_TTL_MS` 覆盖。
pub(super) async fn qr_create(
    State(s): State<IdentityState>,
    TrustedClientIp(client_ip): TrustedClientIp,
    body: Bytes,
) -> Response {
    // 请求体可空（桌面端也可不带 device_id）；但非空且非法 JSON 仍 400。
    let Some(payload) = parse_body_or_empty(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let device_id = parse_optional_device_id(&payload);
    // 来源 IP 由 TrustedClientIp 解析（默认 socket peer；受信代理命中 CIDR 时取 XFF 最右段）。
    let ip = client_ip.map(|ip| ip.to_string()).unwrap_or_default();
    // 限流：真实连接 IP 桶永远参与；请求体 device_id 只作额外设备桶，不能替代 IP。
    let now = now_ms();
    // 多实例共享存储原子计数（UPSERT ... RETURNING count）；失败 fail-closed 回 503。
    let quota = match db_value(&s.platform, move |conn| async move {
        let exec = StorageSqlExec(&conn);
        {
            create_quota_blocking(&exec, &ip, device_id.as_deref(), now).await
        }
    })
    .await
    {
        Ok(v) => v,
        Err(r) => return r,
    };
    if let Some(rejected) = create_rate_limit_response(&quota) {
        return rejected;
    }
    let ttl_ms = resolve_qr_create_ttl();
    let ticket = match db_value(&s.platform, move |conn| async move {
        let exec = StorageSqlExec(&conn);
        {
            qr_login::create_with_ttl(&exec, now, ttl_ms)
                .await
                .map(|t| qr_create_response(&t))
                .map_err(|e| id_error_response(&e))
        }
    })
    .await
    {
        Ok(v) => v,
        Err(r) => return r,
    };
    (StatusCode::OK, Json(ticket)).into_response()
}

/// `POST /api/qr/login/scan`（手机端会话鉴权）。
///
/// 扫码者必须是已登录用户：二维码 secret 只用于定位票据，**不替代会话鉴权**。
/// #636 P1：此前未鉴权请求也能把票据置为 `scanned` 且 `scanned_by=""`，
/// 而批准要求 `scanned_by == 批准者`，导致该票据永久不可扫、不可批。
pub(super) async fn qr_scan(
    State(s): State<IdentityState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(secret) = require_str(&payload, "secret") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let scanner = match actor_or_response(&s.platform, &headers).await {
        Ok(actor) => actor,
        Err(response) => return *response,
    };
    let secret = secret.to_string();
    let result = db_value(&s.platform, move |conn| async move {
        let exec = StorageSqlExec(&conn);
        {
            match qr_login::scan_with(&exec, &secret, &scanner, now_ms()).await {
                Ok(view) => Ok(json!({
                    "challenge_id": view.challenge_id,
                    "platform": view.platform,
                    "label": view.label,
                    "ip_hint": view.ip_hint
                })),
                Err(e) => Err(id_error_response(&e)),
            }
        }
    })
    .await;
    json_ok(result)
}

/// `POST /api/qr/login/{id}/approve`（手机端会话鉴权）。
pub(super) async fn qr_approve(
    State(s): State<IdentityState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    qr_decide(&s, &id, &headers, &body, true).await
}

/// `POST /api/qr/login/{id}/reject`（手机端会话鉴权）。
pub(super) async fn qr_reject(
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
    let actor = match actor_or_response(&s.platform, headers).await {
        Ok(actor) => actor,
        Err(response) => return *response,
    };
    if parse_json(body).is_none() {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    let id = id.to_string();
    let result = db_value(&s.platform, move |conn| async move {
        let exec = StorageSqlExec(&conn);
        {
            let res = if approve {
                qr_login::approve_with(&exec, &id, &actor, now_ms()).await
            } else {
                qr_login::reject_with(&exec, &id, &actor, now_ms()).await
            };
            match res {
                Ok(()) => Ok(json!({ "ok": true })),
                Err(e) => Err(id_error_response(&e)),
            }
        }
    })
    .await;
    json_ok(result)
}

/// `POST /api/qr/login/{id}/bind`（**公开**；发起端桌面尚未登录，凭建票一次性
/// `secret` + 本地 PKCE `verifier` 证明持有票据，不要求 Bearer）。
pub(super) async fn qr_bind(
    State(s): State<IdentityState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    qr_bind_inner(&s, &id, &body).await
}

/// `POST /api/qr/login/bind`（任务点名短路径；challenge_id 放 body）。
pub(super) async fn qr_bind_shorthand(State(s): State<IdentityState>, body: Bytes) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(id) = require_str(&payload, "challenge_id") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    qr_bind_inner(&s, id, &body).await
}

/// 公开 bind 实现：secret 必须匹配该 qr_id、未过期、未被消费；重复同 verifier 幂等，
/// 不同 verifier 409。**不做平台会话 Bearer 校验**（发起端未登录）。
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
    let result = db_value(&s.platform, move |conn| async move {
        let exec = StorageSqlExec(&conn);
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
        )
        .await
        {
            Ok(outcome) => Ok(json!({
                "bound": true,
                "already_bound": !outcome.newly_bound,
            })),
            Err(e) => Err(qr_bind_error_response(&e)),
        }
    })
    .await;
    json_ok(result)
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
pub(super) async fn qr_refresh(
    State(s): State<IdentityState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    qr_refresh_inner(&s, &id, &body).await
}

/// `POST /api/qr/login/refresh`（任务点名短路径；challenge_id 放 body）。
pub(super) async fn qr_refresh_shorthand(State(s): State<IdentityState>, body: Bytes) -> Response {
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
    let result = db_value(&s.platform, move |conn| async move {
        let exec = StorageSqlExec(&conn);
        {
            match qr_login::refresh_with(&exec, &id, &verifier, now_ms()).await {
                Ok(ticket) => Ok(qr_refresh_response(&ticket)),
                Err(e) => Err(id_error_response(&e)),
            }
        }
    })
    .await;
    json_ok(result)
}

/// `GET /api/qr/login/{id}?verifier=`（公开轮询，PKCE 校验在域内）。
pub(super) async fn qr_poll(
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
    let result = db_value(&s.platform, move |conn| async move {
        let exec = StorageSqlExec(&conn);
        {
            match qr_login::poll_with(&exec, &id, &verifier, now_ms()).await {
                Ok(state) => Ok(qr_state_json(state)),
                Err(e) => Err(id_error_response(&e)),
            }
        }
    })
    .await;
    json_ok(result)
}

/// `POST /api/qr/login/{id}/exchange`（公开，PKCE verifier 即能力凭据）。
///
/// 一次性兑换：域内用条件 UPDATE 原子消费票据（`state='approved' AND
/// consumed_at IS NULL`），**消费成功后**才经平台门面签发真实 session pair。
/// 绝不把 identity 的 `SessionGrant` 当平台 token 返回。错误码/状态码冻结于
/// `docs/plan/identity.md` 第 7 节。
pub(super) async fn qr_exchange(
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
    let device = parse_exchange_device(&payload);
    // 第一段（阻塞池）：定位 + 分类 + 原子抢占消费 + 登记 identity_device；
    // 闭包结束即提交/释放锁。
    let claim = match db_value(&s.platform, move |conn| async move {
        let exec = StorageSqlExec(&conn);
        match qr_login::consume_exchange_with_device(&exec, &id, &verifier, now_ms(), Some(&device))
            .await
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
    let session_device = build_exchange_session_device(&claim);
    // 第二段（消费已落库）：签发平台 session pair；签发失败不退回已消费票据。
    let ttl_ms = s.platform.options().session_ttl_ms;
    let pair = match issue_exchange_pair(&s, user_id, session_device, ttl_ms).await {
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
    session_pair_response(&pair)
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
