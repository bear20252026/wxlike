//! 路由总装：`FeatureApps` 打包各域路由，`build_app` 合并全部路由；
//! 以及 `/health`、`/metrics`、`/endpoints` 三个探活/运维处理器。

use std::sync::Arc;

use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use wxlike_api::client_ip::TrustedProxyConfig;
use wxlike_net::HubHandle;
use wxlike_platform::{AccountSessionsAsync as _, AdminAccess, PlatformState};

use crate::history::history_routes;
use crate::history::HistoryDeps;
use crate::routes::{dev_routes, presence_routes, turn_routes, ws_routes};
use crate::web_static;

/// 各特性域装配好的路由。打包成一个参数传入 `build_app`：逐域退役会持续
/// 往这里加域，散着传会撞 clippy 的参数上限（too_many_arguments）。
pub(crate) struct FeatureApps {
    /// G04 media 域（`/api/v1/*`）。
    pub(crate) media: Router,
    /// G07 服务目录域（`/api/services`、`/api/quotes`、`/api/orders`）。
    pub(crate) discover: Router,
    /// G08 小程序域（`/api/miniapps`、`/api/mini-grants`、`/api/mini-installs`）。
    pub(crate) mini: Router,
    /// G06 支付回调域（`/api/payment/callback`）。
    pub(crate) commerce: Router,
    /// G07 发现域（`/api/v1/scan|qr|nearby|shake`）。
    pub(crate) discovery: Router,
    /// G07 识物/OCR/转写与翻译域（`/api/v1/recognition|translation`，无凭据诚实拒绝）。
    pub(crate) ai: Router,
    /// G02 身份域（`/api/login/*`、`/api/keys/rotate`、`/api/qr/login/*`、`/api/privacy/evaluate`）。
    pub(crate) identity: Router,
    /// #684 3B-2f 关系域（`/api/friends*`、`/api/groups*`、`/api/relations*`）。
    pub(crate) relations: Router,
    /// G05 内容域（`/api/v1/content/actions/{action}`）。
    pub(crate) content: Router,
    /// G05 收藏域（`/api/v1/favorites/actions/{action}`）。
    pub(crate) favorites: Router,
    /// G05 搜索域（`/api/v1/search/actions/{action}`）。
    pub(crate) search: Router,
    /// G06 提现只读面（`/api/withdrawals*`）。
    pub(crate) withdrawal: Router,
    /// 视频域（`/api/video/*`）：PG 后端走原生 PG 仓储，SQLite 后端走节点本地 video.db。
    pub(crate) video: Router,
    /// G06 commerce 唯一账本句柄（dev faucet 等装配依赖；动作路由在 [`Self::commerce`]）。
    pub(crate) commerce_handle: Arc<wxlike_commerce::Commerce>,
}

/// 拼路由：健康检查、平台、media 域、视频、WS、在线状态、历史、静态页、开发辅助。
pub(crate) fn build_app(
    hub_id: String,
    quic_addr: std::net::SocketAddr,
    platform: PlatformState,
    handle: HubHandle,
    deps: Arc<HistoryDeps>,
    features: FeatureApps,
    trusted_proxy: TrustedProxyConfig,
) -> Router {
    let admin_platform = platform.clone();
    let endpoints_platform = platform.clone();
    let ready_hub = handle.clone();
    Router::new()
        .route("/health", get(health))
        // 就绪探针：只报“这个实例现在能不能接业务流量”。与 /health 的区别：
        // /health 证明进程活着；/ready 会真实探测数据库（SQLite SELECT 1 /
        // PG 共享池探活），失败返回 503，供负载均衡器摘流。
        .route(
            "/ready",
            get({
                let ready_platform = platform.clone();
                let ready_hub = ready_hub.clone();
                move || {
                    let platform = ready_platform.clone();
                    let hub = ready_hub.clone();
                    async move { readiness_handler(&platform, &hub).await }
                }
            }),
        )
        // /metrics 是运维面：没配 admin token 就当"这个路径不存在"（404），
        // 配了也要 `x-admin-token` 对上——暴露实例的连接数/积压/延迟分布
        // 等于把容量与攻击面清单送给匿名来访者。
        .route(
            "/metrics",
            get(move |headers: axum::http::HeaderMap| {
                let platform = admin_platform.clone();
                async move { metrics_handler(&platform, &headers).await }
            }),
        )
        // /endpoints 报出 QUIC 地址：匿名可达等于把内网拓扑广播出去，
        // 与 presence 同口径收紧为登录可见（审计第 5 轮）。
        .route(
            "/endpoints",
            get(move |headers: axum::http::HeaderMap| {
                let platform = endpoints_platform.clone();
                let hub_id = hub_id.clone();
                async move { endpoints_handler(&platform, &headers, &hub_id, quic_addr).await }
            }),
        )
        .merge(wxlike_platform::Platform::router(platform.clone()))
        // #295/G00 + #683：统一 media 域（`/api/v1/*`，upload sessions +
        // objects access/签名下载）。旧 platform 私有 `/api/media` 三路由已删除，
        // 媒体 HTTP 面只此一处；头像公开读/账号导出产物/风控图片均由组合根适配接入。
        .merge(features.media)
        // G07/D6：服务目录域（/api/services、/api/quotes、/api/orders）。
        .merge(features.discover)
        // G08/D6：小程序域（/api/miniapps、/api/mini-grants、/api/mini-installs）。
        .merge(features.mini)
        // G06/N7：支付回调域（/api/payment/callback，原始 body 验签 + operation_id 幂等）。
        .merge(features.commerce)
        // G07/第四轮审计：发现域（/api/v1/scan、/api/v1/qr、/api/v1/nearby、/api/v1/shake）。
        .merge(features.discovery)
        // G07/第四轮审计：识物/翻译域（/api/v1/recognition、/api/v1/translation；
        // 无供应商凭据 → 503 DEPENDENCY_UNAVAILABLE，绝不返回样例结果）。
        .merge(features.ai)
        // G02 身份域（登录/扫码/密钥轮换/隐私评估）。
        .merge(features.identity)
        // #684 3B-2f 关系域（好友/群/群管理/陌生人与可见性），由 server 挂载承接。
        .merge(features.relations)
        // G05 内容/收藏/搜索域（转发领域 http::dispatch，域内可见性过滤）。
        .merge(features.content)
        .merge(features.favorites)
        .merge(features.search)
        // G06 提现只读投影。
        .merge(features.withdrawal)
        // 视频域（#684 3B-3c）：路由在 assemble_apps 按后端选好 PG/SQLite 仓储后打包。
        .merge(features.video)
        .merge(ws_routes(handle.clone()))
        .merge(presence_routes(handle.clone(), platform.clone()))
        .merge(history_routes(deps))
        .merge(web_static::routes())
        .merge(dev_routes(platform.clone(), features.commerce_handle))
        .merge(turn_routes(platform))
        // #680 PR-B：受信代理配置经 Extension 层注入全部路由，
        // `TrustedClientIp` 提取器从 request extensions 读取（缺失时默认不信任）。
        .layer(axum::Extension(trusted_proxy))
        // #680 PR-B：全局安全响应头中间件挂在所有 merge 之后（最外层），
        // 覆盖媒体/对象/视频/错误响应/静态页；已有更强 CSP（如 media 的 sandbox）
        // 由中间件内 `or_insert` 保留，不覆盖。
        .layer(axum::middleware::from_fn(wxlike_api::security_headers))
        // 请求级 trace_id 在最外层：日志 span、错误信封 trace_id 与响应头
        // x-request-id 共用同一个值，覆盖全部业务路由与静态响应。
        .layer(axum::middleware::from_fn(wxlike_api::trace_context))
}

async fn metrics_handler(
    platform: &PlatformState,
    headers: &axum::http::HeaderMap,
) -> axum::response::Response {
    let presented = headers.get("x-admin-token").and_then(|v| v.to_str().ok());
    if !platform.admin_ok(presented) {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"error": "not found"})),
        )
            .into_response();
    }
    metrics().await.into_response()
}

async fn endpoints_handler(
    platform: &PlatformState,
    headers: &axum::http::HeaderMap,
    hub_id: &str,
    quic_addr: std::net::SocketAddr,
) -> axum::response::Response {
    let Some(token) = wxlike_platform::Authed::bearer_from(headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "login required"})),
        )
            .into_response();
    };
    let caller = platform
        .clone()
        .lookup_token_async(token)
        .await
        .ok()
        .flatten();
    if caller.is_none() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error": "login required"})),
        )
            .into_response();
    }
    Json(serde_json::json!({
        "hub": hub_id,
        "quic": quic_addr.to_string(),
        "alpn": "wxlike/1",
    }))
    .into_response()
}

async fn readiness_handler(platform: &PlatformState, hub: &HubHandle) -> axum::response::Response {
    let db_ok = match platform.db().health() {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!(error = %err, "readiness check failed: database");
            false
        }
    };
    let mq_ok = hub.is_ready();
    if !mq_ok {
        tracing::warn!("readiness check failed: mq hub shutting down");
    }
    let ready = db_ok && mq_ok;
    let body = Json(serde_json::json!({
        "service": "wxlike-server",
        "ready": ready,
        "checks": {
            "database": if db_ok { "ok" } else { "error" },
            "mq": if mq_ok { "ok" } else { "draining" },
        },
    }));
    let status = if ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let mut response = (status, body).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "service": "wxlike-server",
        "version": env!("CARGO_PKG_VERSION"),
        "ok": true,
    }))
}

/// Prometheus exposition (WP-13): connections, throughput, parked backlog,
/// delivery latency histogram (p99 via histogram_quantile).
async fn metrics() -> impl IntoResponse {
    let mut text = wxlike_net::prometheus_text();
    if text.is_empty() {
        // exposition-format comment: a cold-but-healthy hub scrapes 200
        text = "# wxlike hub metrics: nothing recorded yet\n".to_string();
    }
    axum::response::Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/plain; version=0.0.4")
        .header(header::CACHE_CONTROL, "no-store")
        .body::<axum::body::Body>(text.into())
        .unwrap_or_default()
}
