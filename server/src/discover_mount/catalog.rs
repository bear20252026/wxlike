//! 把服务目录域（`crates/service-catalog`）装进运行中的 server —— G07 / D6。
//!
//! 这个 crate 之前是"孤儿特性域"：目录/报价/订单/退款逻辑完备，但工作区里
//! 没有任何 crate 依赖它，所以线上打不到。本模块是**组合根装配**，三条硬规矩
//! 与 media 域（#295）一致：
//!
//! 1. **鉴权只有一条路**。`Authorization: Bearer` → `PlatformSessions::resolve`
//!    （共享 `wxlike_api::SessionResolver`），读的就是 `Platform::router` 里
//!    `Authed` 提取器读的同一张 `sessions` 表；后端故障映射 503 而非 401。
//!    crate 自带的 `BearerAuthenticator` fixture 在这里一次都不出现。
//! 2. **没有供应商凭据就诚实阻塞**。生产默认不配置任何供应商沙箱凭据，报价/
//!    下单经服务层如实报 `BLOCKED_EXTERNAL`（→ HTTP 501），不拿静态假数据冒充。
//!    目录由管理后台配置（默认空），空目录就是空数组。
//! 3. **支付只经 G06 端口**。本域不自建余额；组合根尚未接入 G06 支付适配器，
//!    装配一个显式拒绝的支付端口——任何走到支付的订单都如实失败，不伪造扣款。

use std::sync::Arc;

use crate::platform_sessions::PlatformSessions;
use axum::Router;
use wxlike_api::{Audience, AuthError, SessionResolver};
use wxlike_platform::PlatformState;
use wxlike_service_catalog::auth::Authenticator;
use wxlike_service_catalog::http::{AppState, CatalogApp, DirectoryEntry, ServiceDirectory};
use wxlike_service_catalog::{
    Catalog, Clock, OrderService, OrderStore, PaymentIntent, PaymentIntentRequest, PaymentPort,
    PgOrderStore, ProviderError, RefundReceipt, RefundRequest, ServiceProvider, SystemClock,
};

/// 默认服务区域：目录按区域开关投影。组合根可经 `WXLIKE_SERVICE_REGION` 覆盖。
pub const DEFAULT_REGION: &str = "CN";

/// 服务层鉴权器：委托共享的 [`SessionResolver`]（与 HTTP 侧 actor 同一个
/// [`PlatformSessions`] 实例）换可信 User actor。DB/后端故障映射
/// DependencyUnavailable（503），绝不折叠成 Unauthorized（401）。
struct PlatformAuth {
    resolver: Arc<dyn SessionResolver>,
}

impl Authenticator for PlatformAuth {
    fn authenticate(&self, session_token: &str) -> wxlike_service_catalog::Result<String> {
        match self.resolver.resolve(session_token) {
            Ok(Some(info)) if info.audience == Audience::User => Ok(info.user_id),
            Ok(Some(_)) => Err(wxlike_service_catalog::ServiceError::new(
                wxlike_service_catalog::ServiceErrorCode::Unauthorized,
                "audience mismatch",
            )),
            Ok(None) => Err(wxlike_service_catalog::ServiceError::new(
                wxlike_service_catalog::ServiceErrorCode::Unauthorized,
                "session rejected",
            )),
            Err(AuthError::Backend(err)) => {
                tracing::error!(error = %err, "catalog order auth resolver failed");
                Err(wxlike_service_catalog::ServiceError::new(
                    wxlike_service_catalog::ServiceErrorCode::DependencyUnavailable,
                    "auth backend unavailable",
                ))
            }
        }
    }
}

/// 显式拒绝的支付端口：组合根尚未接入 G06 支付适配器。任何走到支付/退款的
/// 订单都如实报 `Unavailable`（→ 服务层对账态/依赖不可用），绝不伪造扣款成功。
struct UnwiredPayment;

#[async_trait::async_trait]
impl PaymentPort for UnwiredPayment {
    async fn create_intent(
        &self,
        _req: &PaymentIntentRequest,
    ) -> Result<PaymentIntent, ProviderError> {
        Err(ProviderError::Unavailable)
    }
    async fn refund(&self, _req: &RefundRequest) -> Result<RefundReceipt, ProviderError> {
        Err(ProviderError::Unavailable)
    }
}

/// 生产供应商列表：C-03 的 owner 决策是**不接外部 provider**。
/// 这里单独成函数，让测试能钉住“生产装配不会悄悄塞进供应商”。
fn production_providers() -> Vec<Arc<dyn ServiceProvider>> {
    Vec::new()
}

/// 发布域目录适配器：`/api/services` 实时读 `publishing.service_config` 与
/// `runtime_visibility`（启用且区域匹配、未下架）。
struct PublishingDirectory {
    domain: Arc<wxlike_publishing::PublishingDomain>,
}

#[async_trait::async_trait]
impl ServiceDirectory for PublishingDirectory {
    async fn list_services(
        &self,
        region: &str,
    ) -> Result<Vec<DirectoryEntry>, wxlike_service_catalog::ServiceError> {
        self.domain
            .runtime_services(region)
            .await
            .map(|rows| {
                rows.into_iter()
                    .map(|row| DirectoryEntry {
                        service_id: row.service_id,
                        name: row.title,
                        category: row.category,
                        regions: serde_json::from_str(&row.regions).unwrap_or_default(),
                        revision: row.version,
                    })
                    .collect()
            })
            .map_err(|err| {
                tracing::error!(error = %err, "load publishing services failed");
                wxlike_service_catalog::ServiceError::new(
                    wxlike_service_catalog::ServiceErrorCode::DependencyUnavailable,
                    "service directory unavailable",
                )
            })
    }

    async fn resolve_service(
        &self,
        service_id: &str,
        region: &str,
    ) -> Result<Option<DirectoryEntry>, wxlike_service_catalog::ServiceError> {
        let row = self
            .domain
            .runtime_service(service_id)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "resolve publishing service failed");
                wxlike_service_catalog::ServiceError::new(
                    wxlike_service_catalog::ServiceErrorCode::DependencyUnavailable,
                    "service directory unavailable",
                )
            })?;
        let Some(row) = row else {
            return Ok(None);
        };
        let regions: Vec<String> = serde_json::from_str(&row.regions).unwrap_or_default();
        if !regions.is_empty() && !regions.iter().any(|r| r == region) {
            return Ok(None);
        }
        Ok(Some(DirectoryEntry {
            service_id: row.service_id,
            name: row.title,
            category: row.category,
            regions,
            revision: row.version,
        }))
    }
}

/// 装配服务目录域路由。返回值由 `build_app` 直接 `merge`。
///
/// 生产默认：空目录（管理后台配置）+ 空供应商列表（无凭据→报价/下单诚实阻塞）
/// 以及显式拒绝的支付端口。订单事实按后端落库：PG 走原生 [`PgOrderStore`]
/// （M036 共享表、多节点一致、幂等并发唯一赢）；SQLite/本地走 [`FileStore`]
/// JSON 文档到 sidecar 目录（重启可恢复）。
pub async fn assemble(
    platform: &PlatformState,
    db_path: Option<&str>,
    pg_url: Option<&str>,
    publishing: Option<Arc<wxlike_publishing::PublishingDomain>>,
) -> anyhow::Result<Router> {
    let catalog = Arc::new(Catalog::new());
    let region =
        crate::non_empty_env("WXLIKE_SERVICE_REGION").unwrap_or_else(|| DEFAULT_REGION.to_string());

    // #684 3B-3e：组合根唯一的后端分派点。两个后端都实现同一个 OrderStore trait，
    // OrderService 与 HTTP 层不感知后端；PG 分支不打开任何本地 sidecar 目录。
    let store: Arc<dyn OrderStore> = match pg_url {
        Some(url) => {
            let pg = PgOrderStore::open(url)
                .await
                .map_err(|err| anyhow::anyhow!("discover pg store open failed: {err}"))?;
            pg as Arc<dyn OrderStore>
        }
        None => {
            let file =
                wxlike_service_catalog::FileStore::open(crate::sidecar_dir(db_path, "discover"))
                    .await
                    .map_err(|err| anyhow::anyhow!("discover store open failed: {err}"))?;
            Arc::new(file)
        }
    };
    // HTTP actor 闸门与订单服务 Authenticator 共用同一个 resolver 实例。
    let sessions: Arc<dyn SessionResolver> = Arc::new(PlatformSessions::new(platform.clone()));
    let auth: Arc<dyn Authenticator> = Arc::new(PlatformAuth {
        resolver: Arc::clone(&sessions),
    });
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let directory = publishing
        .map(|domain| Arc::new(PublishingDirectory { domain }) as Arc<dyn ServiceDirectory>);
    let mut orders = OrderService::with_store(
        Arc::clone(&catalog),
        production_providers(),
        Arc::new(UnwiredPayment),
        auth,
        clock,
        store,
    );
    if let Some(directory) = directory.clone() {
        orders = orders.with_directory(directory, region.clone());
    }
    let orders = Arc::new(orders);
    Ok(CatalogApp::new(AppState {
        catalog,
        orders,
        resolver: sessions,
        region,
        directory,
    })
    .router())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_has_no_external_provider() {
        // C-03：生产必须保持空供应商；一旦有人往这里塞 provider，
        // “先履约后付款”的条件路径就重新可达，必须红。
        assert!(production_providers().is_empty());
    }
}
