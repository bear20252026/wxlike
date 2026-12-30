//! 把小程序域（G08）装进运行中的 server —— D6 逐域退役的最后一域。
//!
//! 与 media/discover 不同：miniapps crate 是**客户端**打包/安装/目录逻辑
//! （CatalogSource 内存替身、按设备的 InstallLedger、DataWiper），没有服务端
//! HTTP 提供者。本模块新建一个诚实的服务端 mini 域：
//!
//! 1. **鉴权只有一条路**。`Authorization: Bearer` → `Platform::lookup_token`，
//!    与平台 `Authed` 同一张 sessions 表。
//! 2. **目录由管理后台配置**（SQLite/测试模式落盘 JSON，默认空；PG 模式走
//!    M035 `mini_apps` 表）。空目录就是空数组，不拿静态假数据填充。每张应用卡
//!    带真实 app_id/origins/latest release。
//! 3. **授权与安装记录按用户持久化**。grants/installs 只读写当前 actor 自己的；
//!    JSON 后端写 `mini-state.json`，PG 后端写 `mini_grants`/`mini_installs`。
//! 4. **install 与包体下载诚实阻塞**。install 依赖"下载签名包 → sha256 校验
//!    → 提交"的二进制链路，没有 JSON 流式核心提供者；包体下载同样是二进制。
//!    两者经服务端如实回 501（BLOCKED），不伪造安装成功。
//!
//! #684 Stage 3B-3d：控制面后端中立化——`MiniStore` trait 由 JSON 适配器
//! `JsonMiniStore` 与纯 async sqlx 的 [`crate::mini_pg::MiniPgStore`] 实现，
//! 组合根按 `WXLIKE_STORAGE`/PG URL 切换；SQLite/测试模式保留原 JSON 实现零回归。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use wxlike_platform::{AccountSessionsAsync as _, Authed, PlatformState};

/// 小程序发布记录（前端 MiniAppRelease 契约形状）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MiniRelease {
    pub version: String,
    pub manifest_digest: String,
    pub signature: String,
    pub package_url: String,
    pub released_at: i64,
    #[serde(default)]
    pub revoked: bool,
}

/// 小程序目录卡（前端 MiniAppRecord 契约形状）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MiniApp {
    pub app_id: String,
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// 可信 origin（宿主 sandbox 检查依据）。
    pub origins: Vec<String>,
    /// 全部发布版本（newest first）；latest 取第一条未撤销的。
    pub releases: Vec<MiniRelease>,
}

/// 一条授权（前端 MiniGrant 契约形状）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MiniGrant {
    pub app_id: String,
    pub scopes: Vec<String>,
    pub granted_at: i64,
    #[serde(default)]
    pub expires_at: Option<i64>,
}

/// 落盘状态：目录（全局）+ 按用户的授权/安装。
#[derive(Default, Serialize, Deserialize)]
struct MiniState {
    /// app_id → 应用卡。管理后台配置；默认空。
    apps: BTreeMap<String, MiniApp>,
    /// user_id → (app_id → 授权)。
    grants: BTreeMap<String, BTreeMap<String, MiniGrant>>,
    /// user_id → (app_id → 已安装版本)。
    installs: BTreeMap<String, BTreeMap<String, String>>,
}

/// 服务端 mini 域句柄：内存状态 + 落盘路径（每次写后原子落盘）。
pub struct MiniService {
    state: Mutex<MiniState>,
    path: PathBuf,
}

impl MiniService {
    /// 打开（或新建）落盘状态。目录不可用是依赖问题，如实报错；文件存在但
    /// JSON 损坏时**不静默重置为空状态**（#636 P2：否则一次坏写/截断会让全部
    /// 授权与安装记录丢失），直接把解析错误上抛给装配方。
    pub fn open(path: PathBuf) -> anyhow::Result<Self> {
        let state = if path.exists() {
            let bytes = std::fs::read(&path)?;
            serde_json::from_slice(&bytes)?
        } else {
            MiniState::default()
        };
        Ok(Self {
            state: Mutex::new(state),
            path,
        })
    }

    fn persist(&self, state: &MiniState) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(state)?;
        // 唯一临时名（pid+纳秒），避免并发/多进程共用固定 `.tmp` 互相覆盖。
        let tmp = crate::mount_common::unique_tmp_path(&self.path);
        std::fs::write(&tmp, &bytes)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MiniState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 管理后台配置入口：上架/更新一张应用卡（落盘）。生产由管理面调用，
    /// 集成测试用它预置目录后验证授权/卸载往返。
    pub fn upsert_app(&self, app: MiniApp) -> anyhow::Result<()> {
        let mut svc = self.lock();
        svc.apps.insert(app.app_id.clone(), app);
        self.persist(&svc)
    }

    /// 目录快照（按 app_id 排序，BTreeMap 天然有序）。
    pub(crate) fn apps_snapshot(&self) -> Vec<MiniApp> {
        let svc = self.lock();
        svc.apps.values().cloned().collect()
    }

    /// 按 app_id 取一张应用卡。
    pub(crate) fn get_app(&self, app_id: &str) -> Option<MiniApp> {
        let svc = self.lock();
        svc.apps.get(app_id).cloned()
    }

    /// 当前用户的授权列表（惰性过滤过期授权；可按 app_id 过滤）。
    pub(crate) fn list_grants(&self, user: &str, app_id: Option<&str>) -> Vec<MiniGrant> {
        let now = wxlike_core::types::now_ms() as i64;
        let svc = self.lock();
        svc.grants
            .get(user)
            .into_iter()
            .flatten()
            .map(|(_, g)| g)
            .filter(|g| g.expires_at.map(|expires| expires > now).unwrap_or(true))
            .filter(|g| app_id.map(|id| g.app_id == id).unwrap_or(true))
            .cloned()
            .collect()
    }

    /// 授予/更新当前用户对某应用的授权（目录里没有的应用拒绝）。
    pub(crate) fn grant(&self, user: &str, grant: MiniGrant) -> anyhow::Result<()> {
        let mut svc = self.lock();
        if !svc.apps.contains_key(&grant.app_id) {
            return Err(anyhow::anyhow!("app not found"));
        }
        svc.grants
            .entry(user.to_string())
            .or_default()
            .insert(grant.app_id.clone(), grant);
        self.persist(&svc)
    }

    /// 撤回当前用户对某应用的授权（幂等：不存在也成功）。
    pub(crate) fn revoke_grant(&self, user: &str, app_id: &str) -> anyhow::Result<()> {
        let mut svc = self.lock();
        if let Some(grants) = svc.grants.get_mut(user) {
            grants.remove(app_id);
        }
        self.persist(&svc)
    }

    /// 记录一次安装（app_id → version）。HTTP install 仍诚实 501，此方法供
    /// 仓储适配器/测试与未来二进制安装链路使用。
    pub(crate) fn install_record(
        &self,
        user: &str,
        app_id: &str,
        version: &str,
    ) -> anyhow::Result<()> {
        let mut svc = self.lock();
        svc.installs
            .entry(user.to_string())
            .or_default()
            .insert(app_id.to_string(), version.to_string());
        self.persist(&svc)
    }

    /// 当前用户的安装映射（app_id → version）。
    pub(crate) fn list_installs(&self, user: &str) -> BTreeMap<String, String> {
        let svc = self.lock();
        svc.installs.get(user).cloned().unwrap_or_default()
    }

    /// 卸载：移除安装记录并同时撤权（与 HTTP 契约一致），原子落盘。
    pub(crate) fn uninstall(&self, user: &str, app_id: &str) -> anyhow::Result<()> {
        let mut svc = self.lock();
        if let Some(installs) = svc.installs.get_mut(user) {
            installs.remove(app_id);
        }
        if let Some(grants) = svc.grants.get_mut(user) {
            grants.remove(app_id);
        }
        self.persist(&svc)
    }
}

/// 小程序控制面后端抽象：JSON 落盘（SQLite/测试模式）与 PG 原生仓储
/// （[`crate::mini_pg::MiniPgStore`]）实现同一组 async 操作，handler 不感知后端。
#[async_trait]
pub trait MiniStore: Send + Sync {
    /// 上架/更新一张应用卡。
    async fn upsert_app(&self, app: MiniApp) -> anyhow::Result<()>;
    /// 全部应用卡（按 app_id 排序）。
    async fn list_apps(&self) -> anyhow::Result<Vec<MiniApp>>;
    /// 按 app_id 取应用卡。
    async fn get_app(&self, app_id: &str) -> anyhow::Result<Option<MiniApp>>;
    /// 当前用户的有效授权（过期授权惰性过滤；可按 app_id 过滤）。
    async fn list_grants(&self, user: &str, app_id: Option<&str>)
        -> anyhow::Result<Vec<MiniGrant>>;
    /// 授予/更新授权（重复授予原子覆盖）。
    async fn grant(&self, user: &str, grant: MiniGrant) -> anyhow::Result<()>;
    /// 撤回授权（幂等）。
    async fn revoke_grant(&self, user: &str, app_id: &str) -> anyhow::Result<()>;
    /// 记录安装（app_id → version，重复安装覆盖版本）。
    async fn install(&self, user: &str, app_id: &str, version: &str) -> anyhow::Result<()>;
    /// 当前用户的安装映射。
    async fn list_installs(&self, user: &str) -> anyhow::Result<BTreeMap<String, String>>;
    /// 卸载并同时撤权（事务/原子语义由后端保证）。
    async fn uninstall(&self, user: &str, app_id: &str) -> anyhow::Result<()>;
}

/// JSON 落盘后端适配器：把 [`MiniService`] 的同步 Mutex+文件操作包成 async trait。
/// SQLite/测试模式零回归；不引入 block_on/独立 runtime/spawn_blocking。
pub struct JsonMiniStore {
    service: Arc<MiniService>,
}

impl JsonMiniStore {
    pub fn new(service: Arc<MiniService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl MiniStore for JsonMiniStore {
    async fn upsert_app(&self, app: MiniApp) -> anyhow::Result<()> {
        self.service.upsert_app(app)
    }

    async fn list_apps(&self) -> anyhow::Result<Vec<MiniApp>> {
        Ok(self.service.apps_snapshot())
    }

    async fn get_app(&self, app_id: &str) -> anyhow::Result<Option<MiniApp>> {
        Ok(self.service.get_app(app_id))
    }

    async fn list_grants(
        &self,
        user: &str,
        app_id: Option<&str>,
    ) -> anyhow::Result<Vec<MiniGrant>> {
        Ok(self.service.list_grants(user, app_id))
    }

    async fn grant(&self, user: &str, grant: MiniGrant) -> anyhow::Result<()> {
        self.service.grant(user, grant)
    }

    async fn revoke_grant(&self, user: &str, app_id: &str) -> anyhow::Result<()> {
        self.service.revoke_grant(user, app_id)
    }

    async fn install(&self, user: &str, app_id: &str, version: &str) -> anyhow::Result<()> {
        self.service.install_record(user, app_id, version)
    }

    async fn list_installs(&self, user: &str) -> anyhow::Result<BTreeMap<String, String>> {
        Ok(self.service.list_installs(user))
    }

    async fn uninstall(&self, user: &str, app_id: &str) -> anyhow::Result<()> {
        self.service.uninstall(user, app_id)
    }
}

/// mini 控制面共享状态：后端中立的 [`MiniStore`]（JSON 或 PG）+ 平台会话句柄
/// + 可选共享发布域（注入后 `/api/miniapps` 实时读 `publishing` 运行时投影）。
pub struct AppState {
    pub store: Arc<dyn MiniStore>,
    pub platform: PlatformState,
    pub publishing: Option<Arc<wxlike_publishing::PublishingDomain>>,
}

impl AppState {
    /// SQLite/测试模式：JSON 落盘后端（原 `MiniService` 实现，零回归）。
    pub fn json(service: Arc<MiniService>, platform: PlatformState) -> Self {
        Self {
            store: Arc::new(JsonMiniStore::new(service)),
            platform,
            publishing: None,
        }
    }

    /// PG 模式：原生 async sqlx 仓储（M035 三表）。
    pub fn pg(store: Arc<crate::mini_pg::MiniPgStore>, platform: PlatformState) -> Self {
        Self {
            store,
            platform,
            publishing: None,
        }
    }

    /// 注入共享发布域；目录读面以 `publishing.mini_release` + `runtime_visibility` 为准。
    pub fn with_publishing(
        mut self,
        publishing: Option<Arc<wxlike_publishing::PublishingDomain>>,
    ) -> Self {
        self.publishing = publishing;
        self
    }
}

/// 会话校验：bearer → 平台 sessions 表换可信 actor（原生 async 查询）。
async fn actor(state: &AppState, headers: &HeaderMap) -> Result<String, ApiError> {
    let token = Authed::bearer_from(headers)
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "missing session"))?;
    state
        .platform
        .clone()
        .lookup_token_async(token)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "session rejected"))
}

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

type ApiResult = Result<Json<Value>, ApiError>;

/// 后端存储错误统一映射为 500（不回显内部报文给客户端）。
fn internal_err(err: impl std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

/// 应用卡 → 前端形状（latest 取第一条未撤销发布；installed_version 由调用方补）。
fn app_view(app: &MiniApp, installed: Option<&str>) -> Value {
    let latest = app.releases.iter().find(|r| !r.revoked);
    json!({
        "app_id": app.app_id,
        "name": app.name,
        "icon": app.icon,
        "description": app.description,
        "origins": app.origins,
        "latest": latest,
        "installed_version": installed,
    })
}

/// GET /api/miniapps：目录（含当前用户的 installed_version）。
async fn list_apps(State(state): State<Arc<AppState>>, headers: HeaderMap) -> ApiResult {
    let user = actor(&state, &headers).await?;
    let apps: Vec<MiniApp> = match &state.publishing {
        Some(domain) => domain
            .runtime_miniapps()
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "load publishing miniapps failed");
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "catalog unavailable")
            })?
            .into_iter()
            .map(|app| MiniApp {
                app_id: app.app_id,
                name: app.name,
                icon: app.icon,
                description: app.description,
                origins: app.origins,
                releases: app
                    .releases
                    .into_iter()
                    .map(|r| MiniRelease {
                        version: r.version,
                        manifest_digest: r.manifest_digest,
                        signature: r.signature,
                        package_url: r.package_url,
                        released_at: r.released_at,
                        revoked: r.revoked,
                    })
                    .collect(),
            })
            .collect(),
        None => state.store.list_apps().await.map_err(internal_err)?,
    };
    let installs = state
        .store
        .list_installs(&user)
        .await
        .map_err(internal_err)?;
    let items: Vec<Value> = apps
        .iter()
        .map(|app| app_view(app, installs.get(&app.app_id).map(String::as_str)))
        .collect();
    Ok(Json(json!({ "items": items })))
}

/// GET /api/miniapps/{id}/releases：某应用的全部发布版本。
async fn list_releases(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult {
    actor(&state, &headers).await?;
    if let Some(domain) = &state.publishing {
        let releases = domain.runtime_mini_releases(&id).await.map_err(|err| {
            tracing::error!(error = %err, "load publishing releases failed");
            ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "catalog unavailable")
        })?;
        if releases.is_empty() {
            return Err(ApiError::new(StatusCode::NOT_FOUND, "app not found"));
        }
        let items: Vec<MiniRelease> = releases
            .into_iter()
            .map(|r| MiniRelease {
                version: r.version,
                manifest_digest: r.manifest_digest,
                signature: r.signature,
                package_url: r.package_url,
                released_at: r.released_at,
                revoked: r.revoked,
            })
            .collect();
        return Ok(Json(json!({ "items": items })));
    }
    let app = state
        .store
        .get_app(&id)
        .await
        .map_err(internal_err)?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "app not found"))?;
    Ok(Json(json!({ "items": app.releases })))
}

#[derive(Deserialize)]
struct GrantQuery {
    app_id: Option<String>,
}

/// GET /api/mini-grants[?app_id=]：当前用户的授权。
async fn list_grants(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<GrantQuery>,
) -> ApiResult {
    let user = actor(&state, &headers).await?;
    let grants = state
        .store
        .list_grants(&user, query.app_id.as_deref())
        .await
        .map_err(internal_err)?;
    let items: Vec<Value> = grants
        .iter()
        .map(|g| serde_json::to_value(g).unwrap_or(json!({})))
        .collect();
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
struct GrantBody {
    app_id: String,
    scopes: Vec<String>,
    /// 可选过期时间（毫秒）；缺省 = 永久授权。PG 仓储按 expires_at 惰性过滤。
    #[serde(default)]
    expires_at: Option<i64>,
}

/// POST /api/mini-grants：授予/更新当前用户对某应用的授权。
/// body 用 Option 提取：先鉴权（匿名一律 401），再校验 body 存在，避免
/// Json 提取器在鉴权之前因缺 body 报 415/400。
async fn create_grant(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Option<Json<GrantBody>>,
) -> ApiResult {
    let user = actor(&state, &headers).await?;
    let Json(body) =
        body.ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "request body is required"))?;
    if body.app_id.trim().is_empty() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "app_id is required"));
    }
    // 目录里没有的应用不许授权（不凭空给一个不存在的应用授权）；PG 模式下
    // 这也保证 mini_grants.app_id 外键一定能命中 mini_apps。发布域注入后
    // 目录真值在 publishing，需按发布域判断应用是否存在。
    let app_exists = match &state.publishing {
        Some(domain) => !domain
            .runtime_mini_releases(&body.app_id)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "load publishing releases failed");
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "catalog unavailable")
            })?
            .is_empty(),
        None => state
            .store
            .get_app(&body.app_id)
            .await
            .map_err(internal_err)?
            .is_some(),
    };
    if !app_exists {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "app not found"));
    }
    let now = wxlike_core::types::now_ms() as i64;
    let grant = MiniGrant {
        app_id: body.app_id.clone(),
        scopes: body.scopes,
        granted_at: now,
        expires_at: body.expires_at,
    };
    state
        .store
        .grant(&user, grant.clone())
        .await
        .map_err(internal_err)?;
    Ok(Json(serde_json::to_value(grant).unwrap_or(json!({}))))
}

/// DELETE /api/mini-grants/{app_id}：撤回当前用户对某应用的授权。
async fn revoke_grant(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(app_id): Path<String>,
) -> ApiResult {
    let user = actor(&state, &headers).await?;
    state
        .store
        .revoke_grant(&user, &app_id)
        .await
        .map_err(internal_err)?;
    Ok(Json(json!({})))
}

/// DELETE /api/mini-installs/{app_id}：卸载（移除当前用户的安装记录）。
async fn uninstall(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(app_id): Path<String>,
) -> ApiResult {
    let user = actor(&state, &headers).await?;
    // 卸载同时撤权（与原契约一致：卸载即收回该应用的授权）；PG 后端在同一
    // 事务内删 install+grant，JSON 后端在同一把锁内改两张表后原子落盘。
    state
        .store
        .uninstall(&user, &app_id)
        .await
        .map_err(internal_err)?;
    Ok(Json(json!({})))
}

/// POST /api/mini-installs：安装。**诚实阻塞**——install 依赖"下载签名包 →
/// sha256 校验 → 提交"的二进制链路，没有 JSON 流式核心提供者，不伪造安装成功。
async fn install(State(state): State<Arc<AppState>>, headers: HeaderMap) -> ApiResult {
    actor(&state, &headers).await?;
    Err(ApiError::new(
        StatusCode::NOT_IMPLEMENTED,
        "小程序安装依赖包体二进制下载与 sha256 校验，尚无流式核心提供者",
    ))
}

/// GET /api/miniapps/{id}/releases/{version}/package：包体下载。**诚实阻塞**
/// （二进制流，无 JSON 核心提供者）。
async fn download_package(State(state): State<Arc<AppState>>, headers: HeaderMap) -> ApiResult {
    actor(&state, &headers).await?;
    Err(ApiError::new(
        StatusCode::NOT_IMPLEMENTED,
        "小程序包体下载（二进制流）尚无流式核心提供者",
    ))
}

/// 路由本体（与装配分离，便于测试预置目录后直接打）。
pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/miniapps", get(list_apps))
        .route("/api/miniapps/{id}/releases", get(list_releases))
        .route(
            "/api/miniapps/{id}/releases/{version}/package",
            get(download_package),
        )
        .route("/api/mini-grants", get(list_grants).post(create_grant))
        .route("/api/mini-grants/{app_id}", delete(revoke_grant))
        .route("/api/mini-installs", post(install))
        .route("/api/mini-installs/{app_id}", delete(uninstall))
        .with_state(state)
}

/// 装配 mini 域路由（SQLite/测试模式：JSON 落盘后端）。返回值由 `build_app` 直接 `merge`。
///
/// 两个面合并：本模块的控制面（目录卡/授权/卸载，install 与包体下载诚实 501）
/// 与 [`crate::mini_runtime`] 的真实域面（审核目录搜索/包检视/验签/容器沙箱启动，
/// dispatch 进 wxlike-miniapps / wxlike-container / wxlike-dpage）。路径前缀不重叠
/// （控制面 `/api/miniapps*`、`/api/mini-grants*`、`/api/mini-installs*`；真实域
/// `/api/mini/*`），`merge` 不会撞路由。
pub fn assemble(platform: &PlatformState, db_path: Option<&str>) -> anyhow::Result<Router> {
    let path = crate::sidecar_dir(db_path, "mini").join("mini-state.json");
    let service = Arc::new(MiniService::open(path)?);
    let state = Arc::new(AppState::json(service, platform.clone()));
    let runtime = crate::mini_runtime::assemble(platform, db_path)?;
    Ok(router(state).merge(runtime))
}

/// 组合根装配：`pg_url=Some` 时控制面走原生 PG 仓储（M035 三表，纯 async sqlx）；
/// `None` 时保持 JSON 落盘实现零回归。PG 模式不打开 `mini-state.json`（旧 JSON 入口
/// 仅作为 SQLite/测试后端保留，不是 PG 真相）。真实域面 [`crate::mini_runtime`] 的
/// 审核目录 JSON 存储由后续 catalog PG 切片迁移，本切片仍按 `db_path` 装配。
pub async fn assemble_with_pg(
    platform: &PlatformState,
    db_path: Option<&str>,
    pg_url: Option<&str>,
) -> anyhow::Result<Router> {
    assemble_with_pg_and_publishing(platform, db_path, pg_url, None).await
}

/// 组合根装配：在 PG/JSON 后端之上注入共享发布域，`/api/miniapps` 实时读
/// `publishing.mini_release` + `runtime_visibility`，发布/撤回/下架/恢复立即生效。
pub async fn assemble_with_pg_and_publishing(
    platform: &PlatformState,
    db_path: Option<&str>,
    pg_url: Option<&str>,
    publishing: Option<Arc<wxlike_publishing::PublishingDomain>>,
) -> anyhow::Result<Router> {
    let shared = match pg_url {
        Some(url) => Some(
            wxlike_pg_runtime::SharedPg::connect(url)
                .await
                .map_err(|err| anyhow::anyhow!("mini PG 连接失败: {err}"))?,
        ),
        None => None,
    };
    assemble_with_shared_pg_and_publishing(platform, db_path, shared.as_ref(), publishing).await
}

/// 组合根显式注入共享 PG 句柄的装配（不按 DSN 另建池）。
pub async fn assemble_with_shared_pg_and_publishing(
    platform: &PlatformState,
    db_path: Option<&str>,
    pg: Option<&wxlike_pg_runtime::SharedPg>,
    publishing: Option<Arc<wxlike_publishing::PublishingDomain>>,
) -> anyhow::Result<Router> {
    let state = match pg {
        Some(shared) => {
            let pg = crate::mini_pg::MiniPgStore::from_shared(shared.clone());
            Arc::new(AppState::pg(pg, platform.clone()).with_publishing(publishing))
        }
        None => {
            let path = crate::sidecar_dir(db_path, "mini").join("mini-state.json");
            let service = Arc::new(MiniService::open(path)?);
            Arc::new(AppState::json(service, platform.clone()).with_publishing(publishing))
        }
    };
    let runtime = crate::mini_runtime::assemble(platform, db_path)?;
    Ok(router(state).merge(runtime))
}
