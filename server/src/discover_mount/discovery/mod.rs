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
//! ADR-28：本模块不碰 SQLite；会话查询在同步 helper `actor_or_response`
//! （内部走 `actor_of_checked`）里完成，async handler 不持任何锁跨 await；
//! CPU 密集的二维码解码/渲染整段进 `spawn_blocking`，不占 tokio worker。

use std::sync::Arc;

use wxlike_api::AppSecrets;

use axum::routing::{delete, get, post};
use axum::Router;
use wxlike_discovery::clock::SystemClock;
use wxlike_discovery::crypto::MemoryNonceStore;
use wxlike_discovery::geo::{GeoConfig, GeoService};
use wxlike_discovery::matching::ShakeMatcher;
use wxlike_discovery::qr::{DeeplinkPolicy, QrCodec, QrScanner};
use wxlike_platform::PlatformState;

mod common;
mod geo;
mod qr;
mod scan;
mod shake;

use geo::{geo_block, geo_nearby, geo_opt_in, geo_presence, geo_publish, geo_report, geo_revoke};
use qr::qr_encode;
use scan::{scan_confirm, scan_payload};
use shake::{shake_cancel, shake_confirm, shake_join, shake_start, shake_ticket};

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
pub fn assemble(platform: &PlatformState, secrets: &AppSecrets) -> anyhow::Result<DiscoveryMount> {
    let qr_key = signing_key(&secrets.qr_signing_key, QR_SECRET_ENV);
    let nonces = Arc::new(MemoryNonceStore::default());
    let codec = Arc::new(QrCodec::new(qr_key.clone()));
    let scanner = Arc::new(QrScanner::new(
        QrCodec::new(qr_key),
        signing_key(&secrets.payment_confirm_key, PAYMENT_CONFIRM_ENV),
        deeplink_policy()?,
        Arc::clone(&nonces),
    ));
    // 附近可见性接平台 friends/blocks：Friends 在场仅好友可见，拉黑双向过滤，
    // 关系查询失败 fail-closed（#654 HIGH discovery）。
    let nearby_relations = Arc::new(geo::PlatformNearbyRelations::new(platform.clone()));
    let geo = Arc::new(GeoService::new_with_relations(
        SystemClock,
        geo_config_from_env(),
        nearby_relations,
    ));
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
fn signing_key(secret: &str, env: &str) -> Vec<u8> {
    if secret.is_empty() {
        tracing::warn!(
            "{env} 未设置：发现域用本次启动的随机密钥签名，\
             重启即失效、多实例互不认（只允许开发/CI 走到这里）"
        );
        wxlike_platform::random_hex(SIGNING_KEY_BYTES).into_bytes()
    } else {
        secret.as_bytes().to_vec()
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

#[cfg(test)]
mod tests;
