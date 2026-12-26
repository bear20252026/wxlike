//! 发现/服务目录域的**单一组合根入口**（#571 方向 3 阶段 1）。
//!
//! 历史上 `discover_mount.rs`（生活服务目录，`crates/service-catalog`）与
//! `discovery_mount.rs`（扫码/附近/摇一摇，`crates/features/discovery`）两个
//! 名字相近的挂载各自在 `stack::assemble_apps` 里装配。本模块把二者收进同一
//! 入口：`assemble` 一次返回两条路由与发现域句柄，组合根只调一次。
//!
//! 对外路由、鉴权口径、错误码、响应字段与文案与合并前逐项一致，本文件只做
//! 装配编排，不合并两个子域的业务逻辑：
//! - 服务目录 `catalog`：`/api/services`、`/api/quotes`、`/api/orders*`；
//! - 发现域 `discovery`：`/api/v1/scan*`、`/api/v1/qr`、`/api/v1/nearby*`、
//!   `/api/v1/shake*`。
//!
//! 两个子域的实现与离线/集成测试保持原样；旧的 `wxlike_server::discovery_mount`
//! 模块路径已随本次合并移除（仓内无外部引用，调用点统一改走本入口）。

use axum::Router;
use wxlike_api::AppSecrets;
use wxlike_platform::PlatformState;

mod catalog;
mod discovery;

pub use discovery::DiscoveryMount;

/// 一次装配得到的两个域产物：`catalog` 路由进 `FeatureApps.discover`，
/// `discovery` 路由进 `FeatureApps.discovery`，句柄供 G07 清理 worker 使用。
pub struct DiscoverBundle {
    pub catalog: Router,
    pub discovery: DiscoveryMount,
}

/// 装配服务目录与发现两个域。顺序与合并前组合根一致：先服务目录（按后端选
/// PG `PgOrderStore`/M036 或 sidecar `FileStore`），后发现域（PG 持久事实 M038 +
/// Redis 临时态，见 discovery 模块文档）；二者无相互依赖，路由互不重叠。
///
/// `pg_url` 为 PG 全栈连接串（SQLite 模式传 `None`）；`WXLIKE_REDIS_URL` 在此解析
/// 后传给发现域（PG 模式缺失会 fail-closed，除非显式 dev fallback）。
pub async fn assemble(
    platform: &PlatformState,
    db_path: Option<&str>,
    secrets: &AppSecrets,
    pg_url: Option<&str>,
) -> anyhow::Result<DiscoverBundle> {
    assemble_with_publishing(platform, db_path, secrets, pg_url, None).await
}

/// 组合根装配：把共享发布域注入 `/api/services` 读面，管理面发布/下架/恢复立即生效。
pub async fn assemble_with_publishing(
    platform: &PlatformState,
    db_path: Option<&str>,
    secrets: &AppSecrets,
    pg_url: Option<&str>,
    publishing: Option<std::sync::Arc<wxlike_publishing::PublishingDomain>>,
) -> anyhow::Result<DiscoverBundle> {
    let shared = match pg_url {
        Some(url) => Some(
            wxlike_pg_runtime::SharedPg::connect(url)
                .await
                .map_err(|err| anyhow::anyhow!("discover pg connect failed: {err}"))?,
        ),
        None => None,
    };
    assemble_with_shared_pg_publishing(platform, db_path, secrets, shared.as_ref(), publishing)
        .await
}

/// 组合根显式注入共享 PG 句柄的单一入口：catalog 与 discovery 共用同一 `PgPool`。
pub async fn assemble_with_shared_pg_publishing(
    platform: &PlatformState,
    db_path: Option<&str>,
    secrets: &AppSecrets,
    pg: Option<&wxlike_pg_runtime::SharedPg>,
    publishing: Option<std::sync::Arc<wxlike_publishing::PublishingDomain>>,
) -> anyhow::Result<DiscoverBundle> {
    let catalog = catalog::assemble_with_shared_pg(platform, db_path, pg, publishing).await?;
    let redis_url = std::env::var("WXLIKE_REDIS_URL")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let discovery =
        discovery::assemble_with_shared_pg(platform, secrets, pg, redis_url.as_deref()).await?;
    Ok(DiscoverBundle { catalog, discovery })
}
