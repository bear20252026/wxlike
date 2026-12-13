//! 把发现域（`crates/features/discovery`）装进运行中的 server —— G07 /
//! 第四轮审计「测而未接」孤岛接线。
//!
//! 域实现与测试早已完备（qr 扫码 / geo 附近 / matching 摇一摇），但没有任何
//! 生产入口依赖它。本模块是**组合根装配**，口径与 discover_mount / commerce_mount
//! 一致：
//!
//! 1. **鉴权只有一条路**。`Authorization: Bearer` → `Platform::lookup_token`，
//!    读的是平台 `sessions` 表；actor 一律来自令牌，不信请求体自报。
//! 2. **位置默认关闭**。发布位置前必须显式 opt-in（域内强制）；撤回授权立即
//!    删除可发现状态；`nearby` 只回粗网格与距离档，永不回精确坐标。
//! 3. **扫码不自动执行**。解码结果只是"待确认动作"；支付码一次性 nonce 由域内
//!    NonceStore 拦截；外链是否放行由 `WXLIKE_SCAN_ALLOWED_HOSTS` 白名单决定
//!    （不配 = 一律 BLOCKED_EXTERNAL）。
//! 4. **签名密钥没有公开默认值**。`WXLIKE_QR_SIGNING_KEY` /
//!    `WXLIKE_PAYMENT_CONFIRM_KEY` 生产必配；缺省用本次启动的随机密钥
//!    （重启即失效，只允许开发/CI 走到这里，与 commerce_mount 同口径）。
//!
//! 状态是进程内的（域实现即内存态，重启清零，与 G07-03 契约的 TTL 语义一致）；
//! SQLite 化由 G07 迁移提案另行推进，本挂载不建影子表。
//!
//! ADR-28：本模块不碰 SQLite；会话查询在同步 helper `actor_of` 里完成，
//! async handler 不持任何锁跨 await；CPU 密集的二维码解码/渲染整段进
//! `spawn_blocking`，不占 tokio worker。

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::Value;
use wxlike_discovery::clock::SystemClock;
use wxlike_discovery::crypto::MemoryNonceStore;
use wxlike_discovery::geo::{
    DistanceBand, GeoConfig, GeoService, NearbyPeer, PresenceView, Visibility,
};
use wxlike_discovery::matching::{MatchOutcome, MotionSample, ShakeMatcher};
use wxlike_discovery::qr::{DeeplinkPolicy, QrCodec, QrScanner, QrTarget, ScanAction};
use wxlike_discovery::DiscoveryError;
use wxlike_platform::PlatformState;

/// 二维码 payload 签名密钥。生产必配；多实例必须配成同一个值。
pub const QR_SECRET_ENV: &str = "WXLIKE_QR_SIGNING_KEY";
/// 支付确认令牌签名密钥。生产必配；与二维码签名密钥职责分离。
pub const PAYMENT_CONFIRM_ENV: &str = "WXLIKE_PAYMENT_CONFIRM_KEY";
/// 扫码外链域名白名单（逗号分隔）。不配 = 不放行任何外部域。
pub const SCAN_HOSTS_ENV: &str = "WXLIKE_SCAN_ALLOWED_HOSTS";
/// 缺省签名密钥的随机字节数（与 commerce_mount 同口径）。
const SIGNING_KEY_BYTES: usize = 32;

/// 挂载句柄：路由进 `build_app`；后台清理与集成测试取证用这些域句柄。
pub struct DiscoveryMount {
    pub router: Router,
    pub scanner: Arc<QrScanner<Arc<MemoryNonceStore>>>,
    pub codec: Arc<QrCodec>,
    pub geo: Arc<GeoService<SystemClock>>,
    pub shake: Arc<ShakeMatcher<SystemClock>>,
    nonces: Arc<MemoryNonceStore>,
}

impl DiscoveryMount {
    /// 过期 nonce 清理（G07-01 job：discovery.nonce.prune）。
    pub fn prune_nonces(&self) {
        self.nonces.prune(wxlike_core::types::now_ms() as i64);
    }
    /// nonce 账本句柄：后台清理循环与集成测试取证用。
    pub fn nonces_handle(&self) -> Arc<MemoryNonceStore> {
        Arc::clone(&self.nonces)
    }
}

/// 装配发现域路由。返回值由 `start_stack` 拆成路由 + 句柄。
pub fn assemble(platform: &PlatformState) -> anyhow::Result<DiscoveryMount> {
    let qr_key = signing_key(QR_SECRET_ENV);
    let nonces = Arc::new(MemoryNonceStore::default());
    let codec = Arc::new(QrCodec::new(qr_key.clone()));
    let scanner = Arc::new(QrScanner::new(
        QrCodec::new(qr_key),
        signing_key(PAYMENT_CONFIRM_ENV),
        deeplink_policy()?,
        Arc::clone(&nonces),
    ));
    let geo = Arc::new(GeoService::new(SystemClock, geo_config_from_env()));
    let shake = Arc::new(ShakeMatcher::new(SystemClock));
    let state = DiscoveryState {
        platform: platform.clone(),
        scanner: Arc::clone(&scanner),
        codec: Arc::clone(&codec),
        geo: Arc::clone(&geo),
        shake: Arc::clone(&shake),
    };
    let router = routes().with_state(state);
    Ok(DiscoveryMount {
        router,
        scanner,
        codec,
        geo,
        shake,
        nonces,
    })
}

fn routes() -> Router<DiscoveryState> {
    Router::new()
        .route("/api/v1/scan", post(scan_payload))
        .route("/api/v1/scan/confirm", post(scan_confirm))
        .route("/api/v1/qr", post(qr_encode))
        .route("/api/v1/nearby/opt-in", post(geo_opt_in))
        .route(
            "/api/v1/nearby/presence",
            post(geo_publish).get(geo_presence).delete(geo_revoke),
        )
        .route("/api/v1/nearby", post(geo_nearby))
        .route("/api/v1/nearby/block", post(geo_block))
        .route("/api/v1/nearby/report", post(geo_report))
        .route("/api/v1/shake/start", post(shake_start))
        .route("/api/v1/shake/{ticket_id}/join", post(shake_join))
        .route("/api/v1/shake/{ticket_id}", get(shake_ticket))
        .route("/api/v1/shake/{ticket_id}/cancel", delete(shake_cancel))
        .route(
            "/api/v1/shake/proposals/{proposal_id}/confirm",
            post(shake_confirm),
        )
}

#[derive(Clone)]
struct DiscoveryState {
    platform: PlatformState,
    scanner: Arc<QrScanner<Arc<MemoryNonceStore>>>,
    codec: Arc<QrCodec>,
    geo: Arc<GeoService<SystemClock>>,
    shake: Arc<ShakeMatcher<SystemClock>>,
}

/// 签名密钥：配了就用；没配用本次启动的随机密钥并留警告（只允许开发/CI）。
fn signing_key(env: &str) -> Vec<u8> {
    match crate::non_empty_env(env) {
        Some(secret) => secret.into_bytes(),
        None => {
            tracing::warn!(
                "{env} 未设置：发现域用本次启动的随机密钥签名，\
                 重启即失效、多实例互不认（只允许开发/CI 走到这里）"
            );
            wxlike_platform::random_hex(SIGNING_KEY_BYTES).into_bytes()
        }
    }
}

/// 外链白名单：不配 = 最严策略（外部域一律 BLOCKED_EXTERNAL，纯文本拒绝）。
fn deeplink_policy() -> anyhow::Result<DeeplinkPolicy> {
    let Some(raw) = crate::non_empty_env(SCAN_HOSTS_ENV) else {
        return Ok(DeeplinkPolicy::strict());
    };
    let hosts: Vec<String> = raw
        .split(',')
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();
    DeeplinkPolicy::with_hosts(hosts, false)
        .map_err(|err| anyhow::anyhow!("{SCAN_HOSTS_ENV} 配置非法: {err}"))
}

/// 附近位置的 TTL 配置（G07-03：WXLIKE_GEO_DEFAULT_TTL_MS / WXLIKE_GEO_MAX_TTL_MS）。
fn geo_config_from_env() -> GeoConfig {
    let mut config = GeoConfig::default();
    if let Some(v) = crate::non_empty_env("WXLIKE_GEO_DEFAULT_TTL_MS").and_then(|v| v.parse().ok())
    {
        config.default_ttl_ms = v;
    }
    if let Some(v) = crate::non_empty_env("WXLIKE_GEO_MAX_TTL_MS").and_then(|v| v.parse().ok()) {
        config.max_ttl_ms = v;
    }
    config
}

use crate::mount_common::{actor_of, authed_json, err_response, parse_json};

/// 域错误 → HTTP 状态码 + 稳定分类。只回分类字符串，不回显内部细节。
fn classify(err: &DiscoveryError) -> (StatusCode, &'static str) {
    use DiscoveryError as E;
    let status = match err {
        E::InvalidArgument(_) => StatusCode::BAD_REQUEST,
        E::Unauthorized => StatusCode::UNAUTHORIZED,
        E::Forbidden | E::BlockedExternal(_) => StatusCode::FORBIDDEN,
        E::NotFound => StatusCode::NOT_FOUND,
        E::Conflict(_) | E::Cancelled => StatusCode::CONFLICT,
        E::Expired => StatusCode::GONE,
        E::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        E::DependencyUnavailable => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, err.code())
}

fn discovery_reply(result: wxlike_discovery::Result<serde_json::Value>) -> Response {
    match result {
        Ok(value) => (StatusCode::OK, Json(value)).into_response(),
        Err(err) => {
            let (status, label) = classify(&err);
            err_response(status, label)
        }
    }
}

/// 阻塞任务的统一收尾：JoinError 如实报 INTERNAL，域结果走稳定分类。
fn join_reply(
    ran: std::result::Result<wxlike_discovery::Result<serde_json::Value>, tokio::task::JoinError>,
    what: &str,
) -> Response {
    match ran {
        Ok(result) => discovery_reply(result),
        Err(err) => {
            tracing::error!(%err, "discovery {what} 阻塞任务异常结束");
            err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")
        }
    }
}

// ---------------------------------------------------------------------------
// 扫码 / 二维码（G07-01）
// ---------------------------------------------------------------------------

/// `POST /api/v1/scan`：扫码入口。JSON `{"text": "..."}` 或
/// `{"image_base64": "..."}`。解码结果只是待确认动作，不自动执行。
async fn scan_payload(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body) {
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
    scanner: &QrScanner<Arc<MemoryNonceStore>>,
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
async fn scan_confirm(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body) {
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
    scanner: &QrScanner<Arc<MemoryNonceStore>>,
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

/// `POST /api/v1/qr`：给会话用户签发业务二维码（好友/群/支付/小程序分型）。
/// 请求体 `{"target": {...}, "ttl_ms": 可选, "png": 可选 bool}`；nonce 服务端生成。
///
/// 错误码：
/// * 缺/未知 `target.kind` → 400 `QR_TARGET_UNKNOWN`；已知 kind 但字段非法 →
///   400 `QR_TARGET_INVALID`；
/// * `group` 目标签发前校验群存在与成员身份：不存在 404 `QR_GROUP_NOT_FOUND`、
///   非成员 403 `QR_GROUP_FORBIDDEN`、解散 410 `QR_GROUP_DISSOLVED`、
///   private 群非管理员 403 `QR_GROUP_MANAGER_ONLY`（后两者待 platform 公开门面）。
async fn qr_encode(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let target = match parse_qr_target(payload.get("target")) {
        Ok(target) => target,
        Err(QrTargetParse::Unknown) => {
            return err_response(StatusCode::BAD_REQUEST, "QR_TARGET_UNKNOWN");
        }
        Err(QrTargetParse::Invalid) => {
            return err_response(StatusCode::BAD_REQUEST, "QR_TARGET_INVALID");
        }
    };
    if target.validate().is_err() {
        return err_response(StatusCode::BAD_REQUEST, "QR_TARGET_INVALID");
    }
    // 群码：签发前做只读的存在性/成员权限校验，不写任何成员关系。
    if let QrTarget::Group { group_id } = &target {
        let platform = state.platform.clone();
        let group_id = group_id.clone();
        let actor = actor.clone();
        let guard =
            tokio::task::spawn_blocking(move || group_qr_facts(&platform, &group_id, &actor)).await;
        match guard {
            Ok(Ok(())) => {}
            Ok(Err(GroupQrDeny::NotFound)) => {
                return err_response(StatusCode::NOT_FOUND, "QR_GROUP_NOT_FOUND");
            }
            Ok(Err(GroupQrDeny::Forbidden)) => {
                return err_response(StatusCode::FORBIDDEN, "QR_GROUP_FORBIDDEN");
            }
            Ok(Err(GroupQrDeny::Dissolved)) => {
                return err_response(StatusCode::GONE, "QR_GROUP_DISSOLVED");
            }
            Ok(Err(GroupQrDeny::PrivateManagerOnly)) => {
                return err_response(StatusCode::FORBIDDEN, "QR_GROUP_MANAGER_ONLY");
            }
            Ok(Err(GroupQrDeny::Storage)) | Err(_) => {
                return err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL");
            }
        }
    }
    let expires_at_ms = payload["ttl_ms"]
        .as_i64()
        .map(|ttl| wxlike_core::types::now_ms() as i64 + ttl.max(1));
    let want_png = payload["png"].as_bool().unwrap_or(false);
    let codec = Arc::clone(&state.codec);
    let nonce = wxlike_discovery::id::new_id("qrnonce");
    let ran = tokio::task::spawn_blocking(move || {
        encode_qr(&codec, &target, &nonce, expires_at_ms, want_png)
    })
    .await;
    join_reply(ran, "二维码签发")
}

fn encode_qr(
    codec: &QrCodec,
    target: &QrTarget,
    nonce: &str,
    expires_at_ms: Option<i64>,
    want_png: bool,
) -> wxlike_discovery::Result<serde_json::Value> {
    let wire = codec.encode(target, nonce, expires_at_ms)?;
    let mut value = serde_json::json!({"wire": wire, "expires_at_ms": expires_at_ms});
    if want_png {
        use base64::Engine as _;
        let png = wxlike_discovery::qr::render_png(&wire)?;
        value["png_base64"] =
            serde_json::json!(base64::engine::general_purpose::STANDARD.encode(png));
    }
    Ok(value)
}

/// 目标解析错误：未知/缺失 `kind` 与"已知 kind 但字段形状非法"分开，
/// 让客户端能区分"不支持的码类型"与"请求体坏了"。
#[derive(Debug, PartialEq, Eq)]
enum QrTargetParse {
    Unknown,
    Invalid,
}

/// 解析 `POST /api/v1/qr` 的 `target` 字段。
///
/// 支持且仅支持 `friend` / `group` / `payment` / `miniapp` 四种（与域内
/// [`QrTarget`] 的 `#[serde(tag = "kind")]` 一致）；未知 kind 或缺失 kind
/// 返回 [`QrTargetParse::Unknown`]，已知 kind 但反序列化失败返回
/// [`QrTargetParse::Invalid`]。
fn parse_qr_target(value: Option<&Value>) -> Result<QrTarget, QrTargetParse> {
    let Some(value) = value else {
        return Err(QrTargetParse::Unknown);
    };
    let obj = value.as_object().ok_or(QrTargetParse::Invalid)?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .ok_or(QrTargetParse::Unknown)?;
    // 域内 `QrTarget` 的 serde tag 由 `rename_all = "snake_case"` 生成，
    // `MiniApp` 对应 `mini_app`；而对外扫码/编码与 scan action 语义常用 `miniapp`。
    // discovery crate 非本阶段独占、不能加 `#[serde(alias)]`，故在 server 边界
    // 同时接受两种拼写并归一化到域内 tag，避免客户端按 `miniapp` 提交时被误判 Invalid。
    let mut normalized = value.clone();
    if kind == "miniapp" {
        if let Some(object) = normalized.as_object_mut() {
            object.insert("kind".to_string(), Value::String("mini_app".to_string()));
        }
    }
    match kind {
        "friend" | "group" | "payment" | "miniapp" | "mini_app" => {
            serde_json::from_value(normalized).map_err(|_| QrTargetParse::Invalid)
        }
        _ => Err(QrTargetParse::Unknown),
    }
}

/// 群码签发权限判定（纯函数，便于单测）。
///
/// 规则：群必须存在且未解散；签发者必须是群成员；`private` 群仅 owner/admin
/// 可分享群码。`visibility`/`dissolved` 为 `None` 表示当前 platform 尚未公开该
/// 只读事实（阶段二由 platform 代理补门面），此时只强制"存在 + 成员"基线，
/// 不臆造可见性、也不放宽成员校验。
#[derive(Debug, PartialEq, Eq)]
enum GroupQrDeny {
    NotFound,
    Forbidden,
    Dissolved,
    PrivateManagerOnly,
    Storage,
}

fn group_qr_authorize(
    exists: bool,
    is_member: bool,
    role: Option<&str>,
    visibility: Option<&str>,
    dissolved: Option<bool>,
) -> Result<(), GroupQrDeny> {
    if !exists {
        return Err(GroupQrDeny::NotFound);
    }
    if dissolved == Some(true) {
        return Err(GroupQrDeny::Dissolved);
    }
    if !is_member {
        return Err(GroupQrDeny::Forbidden);
    }
    if visibility == Some("private") && !matches!(role, Some("owner" | "admin")) {
        return Err(GroupQrDeny::PrivateManagerOnly);
    }
    Ok(())
}

/// 从 platform 公开门面读取群事实并判定。`role_of` 对非成员返回 Forbidden，
/// 这里先读 `is_member`，避免把"非成员"误判成存储错误。
///
/// 注意：`group_meta_of(visibility, dissolved)` 当前是 `pub(crate)`，server 无法
/// 调用；阶段二需 platform 代理暴露公开只读门面后，把 `None` 换成真实值，
/// 启用 private 群管理员限制与解散群 410（见报告 BLOCKED）。
fn group_qr_facts(
    platform: &PlatformState,
    group_id: &str,
    actor: &str,
) -> Result<(), GroupQrDeny> {
    let exists = platform
        .group_exists(group_id)
        .map_err(|_| GroupQrDeny::Storage)?;
    let is_member = platform
        .is_member(group_id, actor)
        .map_err(|_| GroupQrDeny::Storage)?;
    let role = platform.role_of(group_id, actor).ok();
    group_qr_authorize(exists, is_member, role.as_deref(), None, None)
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

// ---------------------------------------------------------------------------
// 位置 / 附近（G07-03）
// ---------------------------------------------------------------------------

/// `POST /api/v1/nearby/opt-in`：`{"enabled": bool}`。位置默认关闭，显式授权。
async fn geo_opt_in(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(enabled) = payload["enabled"].as_bool() else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    discovery_reply(
        state
            .geo
            .set_opt_in(&actor, enabled)
            .map(|()| serde_json::json!({"enabled": enabled})),
    )
}

/// `POST /api/v1/nearby/presence`：发布粗网格位置。
/// `{"lat", "lng", "visibility": "everyone"|"friends", "ttl_ms": 可选}`。
async fn geo_publish(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let (Some(lat), Some(lng)) = (payload["lat"].as_f64(), payload["lng"].as_f64()) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let visibility = match payload["visibility"].as_str().unwrap_or("friends") {
        "friends" => Visibility::Friends,
        "everyone" => Visibility::Everyone,
        _ => return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT"),
    };
    discovery_reply(
        state
            .geo
            .publish(&actor, lat, lng, visibility, payload["ttl_ms"].as_i64())
            .map(presence_json),
    )
}

/// `GET /api/v1/nearby/presence`：读自己的可发现状态；没有发布过 → 404。
async fn geo_presence(State(state): State<DiscoveryState>, headers: HeaderMap) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    match state.geo.presence(&actor) {
        Some(view) => (StatusCode::OK, Json(presence_json(view))).into_response(),
        None => err_response(StatusCode::NOT_FOUND, "NOT_FOUND"),
    }
}

/// `DELETE /api/v1/nearby/presence`：撤回授权，立即删除可发现状态。
async fn geo_revoke(State(state): State<DiscoveryState>, headers: HeaderMap) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    discovery_reply(
        state
            .geo
            .revoke(&actor)
            .map(|()| serde_json::json!({"revoked": true})),
    )
}

/// `POST /api/v1/nearby`：附近的人。`{"lat", "lng", "radius_m"}`；
/// 只回粗网格与距离档，永不回精确坐标/精确距离。
async fn geo_nearby(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let (Some(lat), Some(lng), Some(radius_m)) = (
        payload["lat"].as_f64(),
        payload["lng"].as_f64(),
        payload["radius_m"].as_f64(),
    ) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    discovery_reply(
        state.geo.nearby(&actor, lat, lng, radius_m).map(
            |peers| serde_json::json!({"peers": peers.iter().map(peer_json).collect::<Vec<_>>()}),
        ),
    )
}

/// `POST /api/v1/nearby/block`：拉黑（双向从附近结果中过滤）。`{"target"}`。
async fn geo_block(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(target) = payload["target"].as_str() else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    discovery_reply(
        state
            .geo
            .block(&actor, target)
            .map(|()| serde_json::json!({"blocked": true})),
    )
}

/// `POST /api/v1/nearby/report`：骚扰举报（可追溯）。`{"target", "reason"}`。
async fn geo_report(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let (Some(target), Some(reason)) = (payload["target"].as_str(), payload["reason"].as_str())
    else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    discovery_reply(state.geo.report(&actor, target, reason).map(|record| serde_json::json!({
        "target": record.target, "reason": record.reason, "reported_at_ms": record.reported_at_ms,
    })))
}

fn presence_json(view: PresenceView) -> serde_json::Value {
    serde_json::json!({
        "cell": {"lat_idx": view.cell.lat_idx, "lng_idx": view.cell.lng_idx},
        "visibility": visibility_str(view.visibility),
        "expires_at_ms": view.expires_at_ms,
        "updated_at_ms": view.updated_at_ms,
    })
}

fn visibility_str(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Friends => "friends",
        Visibility::Everyone => "everyone",
    }
}

fn peer_json(peer: &NearbyPeer) -> serde_json::Value {
    serde_json::json!({
        "user_id": peer.user_id,
        "cell": {"lat_idx": peer.cell.lat_idx, "lng_idx": peer.cell.lng_idx},
        "distance_band": band_str(peer.distance_band),
    })
}

fn band_str(band: DistanceBand) -> &'static str {
    match band {
        DistanceBand::Under500m => "under_500m",
        DistanceBand::Under1Km => "under_1km",
        DistanceBand::Under3Km => "under_3km",
        DistanceBand::Under10Km => "under_10km",
    }
}

// ---------------------------------------------------------------------------
// 摇一摇（G07-03）
// ---------------------------------------------------------------------------

/// `POST /api/v1/shake/start`：`{"magnitude_g", "sampled_at_ms": 可选}`。
/// 有时限窗口；域内校验加速度与采样新鲜度。
async fn shake_start(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (actor, payload) = match authed_json(&state.platform, &headers, &body) {
        Ok(v) => v,
        Err(resp) => return *resp,
    };
    let Some(magnitude_g) = payload["magnitude_g"].as_f64() else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let sampled_at_ms = payload["sampled_at_ms"]
        .as_i64()
        .unwrap_or_else(|| wxlike_core::types::now_ms() as i64);
    discovery_reply(state.shake.start(&actor, MotionSample { magnitude_g, sampled_at_ms }).map(|ticket| {
        serde_json::json!({"ticket_id": ticket.id, "expires_at_ms": ticket.expires_at_ms})
    }))
}

/// `POST /api/v1/shake/{ticket_id}/join`：加入仍在时限内的窗口（单对方）。
async fn shake_join(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    Path(ticket_id): Path<String>,
) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    discovery_reply(
        state
            .shake
            .join(&actor, &ticket_id)
            .map(|id| serde_json::json!({"proposal_id": id})),
    )
}

/// `GET /api/v1/shake/{ticket_id}`：读窗口状态（过期 → 404）。
async fn shake_ticket(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    Path(ticket_id): Path<String>,
) -> Response {
    if actor_of(&state.platform, &headers).is_none() {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    }
    match state.shake.ticket(&ticket_id) {
        Some(ticket) => (StatusCode::OK, Json(serde_json::json!({
            "ticket_id": ticket.id, "user_id": ticket.user_id, "expires_at_ms": ticket.expires_at_ms,
        }))).into_response(),
        None => err_response(StatusCode::NOT_FOUND, "NOT_FOUND"),
    }
}

/// `DELETE /api/v1/shake/{ticket_id}/cancel`：取消窗口（参与者限定）。
async fn shake_cancel(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    Path(ticket_id): Path<String>,
) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    discovery_reply(
        state
            .shake
            .cancel(&actor, &ticket_id)
            .map(|()| serde_json::json!({"cancelled": true})),
    )
}

/// `POST /api/v1/shake/proposals/{proposal_id}/confirm`：双边确认才产生匹配。
async fn shake_confirm(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    Path(proposal_id): Path<String>,
) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    discovery_reply(state.shake.confirm(&actor, &proposal_id).map(|outcome| match outcome {
        MatchOutcome::Pending { needs_host, needs_guest } => serde_json::json!({
            "state": "pending", "needs_host": needs_host, "needs_guest": needs_guest,
        }),
        MatchOutcome::Matched(record) => serde_json::json!({
            "state": "matched", "match_id": record.id, "users": record.users, "matched_at_ms": record.matched_at_ms,
        }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_qr_target_distinguishes_unknown_and_invalid() {
        assert_eq!(parse_qr_target(None), Err(QrTargetParse::Unknown));
        assert_eq!(
            parse_qr_target(Some(&json!({}))),
            Err(QrTargetParse::Unknown)
        );
        assert_eq!(
            parse_qr_target(Some(&json!({"kind": "bogus"}))),
            Err(QrTargetParse::Unknown)
        );
        // 已知 kind 但缺必填字段 → Invalid（不是 Unknown）。
        assert_eq!(
            parse_qr_target(Some(&json!({"kind": "friend"}))),
            Err(QrTargetParse::Invalid)
        );
        let group = parse_qr_target(Some(&json!({"kind": "group", "group_id": "g1"}))).unwrap();
        assert!(matches!(group, QrTarget::Group { group_id } if group_id == "g1"));
        let payment = parse_qr_target(Some(&json!({
            "kind": "payment", "intent_id": "i1", "amount_minor": 100,
            "currency": "CNY", "payee_id": "p1"
        })))
        .unwrap();
        assert!(matches!(payment, QrTarget::Payment { .. }));
        let miniapp = parse_qr_target(Some(&json!({
            "kind": "miniapp", "app_id": "wx1", "path": "pages/index"
        })))
        .unwrap();
        assert!(matches!(miniapp, QrTarget::MiniApp { .. }));
        // 域内 serde canonical tag `mini_app` 同样可解析。
        let mini_app_canonical = parse_qr_target(Some(&json!({
            "kind": "mini_app", "app_id": "wx1", "path": "pages/index"
        })))
        .unwrap();
        assert!(matches!(mini_app_canonical, QrTarget::MiniApp { .. }));
    }

    #[test]
    fn group_qr_authorize_enforces_existence_membership_and_private_manager() {
        assert_eq!(
            group_qr_authorize(false, false, None, None, None),
            Err(GroupQrDeny::NotFound)
        );
        assert_eq!(
            group_qr_authorize(true, false, None, None, None),
            Err(GroupQrDeny::Forbidden)
        );
        // 公开群：成员即可分享。
        assert_eq!(
            group_qr_authorize(true, true, Some("member"), None, None),
            Ok(())
        );
        // private 群：owner/admin 可分享，普通成员拒绝。
        assert_eq!(
            group_qr_authorize(true, true, Some("owner"), Some("private"), None),
            Ok(())
        );
        assert_eq!(
            group_qr_authorize(true, true, Some("admin"), Some("private"), None),
            Ok(())
        );
        assert_eq!(
            group_qr_authorize(true, true, Some("member"), Some("private"), None),
            Err(GroupQrDeny::PrivateManagerOnly)
        );
        // 解散群一律拒绝。
        assert_eq!(
            group_qr_authorize(true, true, Some("owner"), None, Some(true)),
            Err(GroupQrDeny::Dissolved)
        );
    }

    #[test]
    fn scan_returns_pending_external_and_confirm_enforces_whitelist() {
        let scanner = QrScanner::new(
            QrCodec::new(vec![1u8; 32]),
            vec![2u8; 32],
            DeeplinkPolicy::strict(),
            Arc::new(MemoryNonceStore::default()),
        );
        // scan 只产出 pending action，绝不自动执行/跳转。
        let result = scanner
            .scan_text("u1", "https://example.com/x", 1_000)
            .unwrap();
        assert!(matches!(result.action, ScanAction::External { .. }));
        assert!(result.requires_confirmation);
        // 严格策略（未配白名单）：confirm 也不放行。
        assert!(scanner.execute_external("https://example.com/x").is_err());
        // 非 https 与歧义 authority 拒绝。
        assert!(scanner.execute_external("http://example.com/x").is_err());
        assert!(scanner
            .execute_external("https://example.com.evil.com/x")
            .is_err());
    }

    #[test]
    fn encode_qr_emits_wire_and_optional_png() {
        let codec = QrCodec::new(vec![9u8; 32]);
        let target = QrTarget::Friend {
            user_id: "u1".to_string(),
        };
        let with_png = encode_qr(&codec, &target, "n1", Some(2_000), true).unwrap();
        assert!(with_png["wire"]
            .as_str()
            .unwrap()
            .starts_with("wxlike://v1/friend"));
        assert!(with_png["png_base64"].as_str().is_some());
        let no_png = encode_qr(&codec, &target, "n2", None, false).unwrap();
        assert!(no_png["png_base64"].is_null());
    }
}
