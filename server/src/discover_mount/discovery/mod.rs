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
//! #684 3B-3f 起状态按介质拆分，不再是"纯进程内、重启清零"：
//! - **持久事实**（opt-in 授权、附近拉黑、骚扰举报、联系人名片）走 PG（M038）；
//! - **短 TTL 临时态**（nearby presence/限流、摇一摇 ticket/proposal/冷却、扫码
//!   nonce、location_share 活跃会话）走 Redis（`WXLIKE_REDIS_URL`，server `redis`
//!   feature）。
//!
//! 后端选择与 fail-closed 口径：
//! - PG 模式（`pg_url` 非空，即 `WXLIKE_STORAGE=postgres`）：持久事实必须落 PG；
//!   临时态必须配 `WXLIKE_REDIS_URL`，否则启动失败——**不允许在 PG 全栈默认静默
//!   退回进程内内存**（多实例会丢共享态）。仅单实例 dev/test 可显式设置
//!   `WXLIKE_DISCOVERY_MEMORY_FALLBACK=1` 允许内存临时态并打印警告。
//! - SQLite/默认模式（`pg_url=None`，单节点开发）：持久事实与临时态均用内存实现，
//!   保持既有单节点行为；多实例/生产 PG 全栈必须走上面的 PG+Redis 路径。
//!
//! ADR-28：本模块不碰 SQLite；会话查询在同步 helper `actor_or_response`
//! （内部走 `actor_of_checked`）里完成，async handler 不持任何锁跨 await；
//! CPU 密集的二维码解码/渲染整段进 `spawn_blocking`，不占 tokio worker。

use std::sync::Arc;

use wxlike_api::AppSecrets;

use axum::routing::{delete, get, post};
use axum::Router;
use wxlike_discovery::backends::PgDiscoveryFactStore;
use wxlike_discovery::clock::SystemClock;
use wxlike_discovery::crypto::{MemoryNonceStore, NonceStore};
use wxlike_discovery::geo::{
    DiscoveryFactStore, GeoConfig, GeoService, MemoryDiscoveryFactStore, MemoryPresenceStore,
    PresenceStore,
};
use wxlike_discovery::matching::{MemoryShakeStore, ShakeMatcher, ShakeStore};
use wxlike_discovery::qr::{DeeplinkPolicy, QrCodec, QrScanner};
use wxlike_platform::PlatformState;

#[cfg(feature = "redis")]
use wxlike_discovery::backends::{RedisNonceStore, RedisPresenceStore, RedisShakeStore};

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
/// 显式允许 PG 模式下临时态退回进程内内存（仅单实例 dev/test；多实例禁止）。
pub const MEMORY_FALLBACK_ENV: &str = "WXLIKE_DISCOVERY_MEMORY_FALLBACK";
/// 缺省签名密钥的随机字节数（与 commerce_mount 同口径）。
const SIGNING_KEY_BYTES: usize = 32;

/// 挂载句柄：路由进 `build_app`；后台清理与集成测试取证用这些域句柄。
pub struct DiscoveryMount {
    pub router: Router,
    pub scanner: Arc<QrScanner<Arc<dyn NonceStore>>>,
    pub codec: Arc<QrCodec>,
    pub geo: Arc<GeoService<SystemClock>>,
    pub shake: Arc<ShakeMatcher<SystemClock>>,
    nonces: Arc<dyn NonceStore>,
}

impl DiscoveryMount {
    /// 过期 nonce 清理（G07-01 job：discovery.nonce.prune）。
    /// Redis 实现靠 TTL 自动过期（no-op）；内存实现清理过期键。
    pub fn prune_nonces(&self) {
        self.nonces.prune(wxlike_core::types::now_ms() as i64);
    }
    /// nonce 账本句柄：后台清理循环与集成测试取证用。
    pub fn nonces_handle(&self) -> Arc<dyn NonceStore> {
        Arc::clone(&self.nonces)
    }
}

/// 装配发现域路由。返回值由 `start_stack` 拆成路由 + 句柄。
///
/// `pg_url` 为 PG 全栈连接串（`WXLIKE_STORAGE=postgres` 时由组合根解析）；
/// `redis_url` 为 `WXLIKE_REDIS_URL`（可选，PG 模式下缺失会 fail-closed）。
pub async fn assemble(
    platform: &PlatformState,
    secrets: &AppSecrets,
    pg_url: Option<&str>,
    redis_url: Option<&str>,
) -> anyhow::Result<DiscoveryMount> {
    let qr_key = signing_key(&secrets.qr_signing_key, QR_SECRET_ENV);
    let codec = Arc::new(QrCodec::new(qr_key.clone()));

    // 持久事实：PG（M038）或 SQLite/单节点模式下的显式内存实现。
    let facts: Arc<dyn DiscoveryFactStore> = match pg_url {
        Some(url) => Arc::new(PgDiscoveryFactStore::open(url).await?),
        None => Arc::new(MemoryDiscoveryFactStore::default()),
    };

    // 临时态：Redis（PG 全栈默认必需）或显式 dev/test 内存兜底。
    let memory_fallback = std::env::var(MEMORY_FALLBACK_ENV).as_deref() == Ok("1");
    let pg_mode = pg_url.is_some();
    let (presence, shake, nonces): (
        Arc<dyn PresenceStore>,
        Arc<dyn ShakeStore>,
        Arc<dyn NonceStore>,
    ) = match redis_url {
        Some(url) => build_redis_stores(url).await?,
        None if pg_mode && !memory_fallback => {
            anyhow::bail!(
                "PG 全栈模式下 discovery 临时态（presence/摇一摇/nonce/location 会话）必须配置 \
                 WXLIKE_REDIS_URL；如确为单实例 dev/test，请显式设置 {MEMORY_FALLBACK_ENV}=1 \
                 允许进程内内存兜底（多实例下会静默丢失共享态，禁止用于生产）"
            );
        }
        None => {
            if pg_mode {
                tracing::warn!(
                    "{MEMORY_FALLBACK_ENV}=1：PG 持久事实 + 进程内临时态仅用于单实例 dev/test，\
                     多实例/生产不得使用"
                );
            }
            (
                Arc::new(MemoryPresenceStore::default()),
                Arc::new(MemoryShakeStore::default()),
                Arc::new(MemoryNonceStore::default()),
            )
        }
    };

    let scanner = Arc::new(QrScanner::new(
        QrCodec::new(qr_key),
        signing_key(&secrets.payment_confirm_key, PAYMENT_CONFIRM_ENV),
        deeplink_policy()?,
        Arc::clone(&nonces),
    ));
    // 附近可见性接平台 friends/blocks：Friends 在场仅好友可见，拉黑双向过滤，
    // 关系查询失败 fail-closed（#654 HIGH discovery）。
    let nearby_relations = Arc::new(geo::PlatformNearbyRelations::new(platform.clone()));
    let geo = Arc::new(GeoService::with_stores_and_relations(
        SystemClock,
        geo_config_from_env(),
        presence,
        facts,
        nearby_relations,
    ));
    let shake = Arc::new(ShakeMatcher::with_store(SystemClock, shake));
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

/// 启用 `redis` feature 时构造三个 Redis 临时态存储（同一 `WXLIKE_REDIS_URL`）。
#[cfg(feature = "redis")]
async fn build_redis_stores(
    url: &str,
) -> anyhow::Result<(
    Arc<dyn PresenceStore>,
    Arc<dyn ShakeStore>,
    Arc<dyn NonceStore>,
)> {
    let presence = Arc::new(RedisPresenceStore::open(url).await?);
    let shake = Arc::new(RedisShakeStore::open(url).await?);
    let nonces = Arc::new(RedisNonceStore::open(url)?);
    Ok((presence, shake, nonces))
}

/// 未启用 `redis` feature 却配置了 `WXLIKE_REDIS_URL`：明确报错，不静默退回内存。
#[cfg(not(feature = "redis"))]
async fn build_redis_stores(
    _url: &str,
) -> anyhow::Result<(
    Arc<dyn PresenceStore>,
    Arc<dyn ShakeStore>,
    Arc<dyn NonceStore>,
)> {
    anyhow::bail!(
        "WXLIKE_REDIS_URL 已配置但 server 未启用 redis feature（构建需 --features redis）"
    );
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
    scanner: Arc<QrScanner<Arc<dyn NonceStore>>>,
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
