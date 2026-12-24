//! #684 3B-2f 关系域服务端挂载（friends / groups / groups_admin / relations）。
//!
//! 本挂载把原 `crates/platform` 中承载关系域 HTTP 编排与同步领域/仓储适配的
//! 18 个文件整体收敛到 server 侧：
//!
//! * `http`：`/api/friends*`、`/api/groups*`、`/api/relations*`（blocks /
//!   陌生人 / 可见性）路由，路径、字段、鉴权与错误码语义与旧 `Platform::router`
//!   中的 merge 保持一致；
//! * `domain`：好友 / 群 / 群管理 / 陌生人与可见性的同步编排（事务、幂等、
//!   进程内群成员缓存、审计、系统事件）；
//! * `repo`：以 `&StorageConnection` 为入参的 SQL 适配，SQLite 与 PostgreSQL
//!   走同一 `StorageSqlExec` / `StorageConnection` 双后端路径；
//! * `facade`：原 `wxlike_platform::facade::social` 中 5 个关系门面 trait，
//!   由 `RelationsService` 实现，供 server 内其它挂载与 hub 注入使用。
//!
//! 同步 DB 调用统一经 `offload` / `offload_api` 进入阻塞池（ADR-28 形态，
//! 与 platform 旧 `offload` 一致），不在 async handler 内持连接锁；不引入
//! `block_on` / 独立 runtime。

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use wxlike_platform::{ApiError, Platform, PlatformError, PlatformState, RelationFacts};
use wxlike_relations::{PgRelationsRepo, RelationsPgRepo};

use domain::groups::GroupCacheEntry;

pub(crate) mod domain;
pub(crate) mod facade;
pub(crate) mod http;
pub(crate) mod repo;

pub use domain::friends::{ChangeRow, FriendRow, RequestRow};
pub use domain::groups::GroupQrJoinability;
pub use domain::groups_admin::GroupInvite;
pub use domain::relations::{StrangerRequest, StrangerState};
pub use facade::{FriendRequests, GroupMembership, GroupModeration, SocialGraph, SocialRelations};

/// 关系域挂载的 axum 状态：共享平台句柄 + 本挂载的服务层（含进程内群缓存）。
#[derive(Clone)]
pub(crate) struct RelationsState {
    pub(crate) platform: PlatformState,
    pub(crate) service: Arc<RelationsService>,
}

/// `Authed` 在 platform 侧只对 `Arc<Platform>` 状态实现；关系域路由状态是
/// `RelationsState`（携带 `platform` + `RelationsService`）。这里经本地状态
/// 类型桥接其提取：委托回 `Arc<Platform>` 实现，鉴权语义保持单一来源。
impl axum::extract::FromRequestParts<RelationsState> for wxlike_platform::auth::Authed {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &RelationsState,
    ) -> std::result::Result<Self, Self::Rejection> {
        <Self as axum::extract::FromRequestParts<PlatformState>>::from_request_parts(
            parts,
            &state.platform,
        )
        .await
    }
}

/// 关系域同步服务层。
///
/// 搬迁自原 `impl Platform` 的关系域方法；通过 [`std::ops::Deref`] 复用
/// `Platform` 上仍存活的公共能力（`db()`、`profile_of()`、`message_store()`、
/// 风控/审计/事件等），避免重写跨切面协作。关系域自有的群成员缓存与建群故障
/// 注入开关作为本结构字段持有。
pub struct RelationsService {
    pub(crate) platform: PlatformState,
    /// 进程内群成员缓存（与原 `Platform.group_cache` 同一语义：版本比对 + 本地失效）。
    pub(crate) group_cache: Arc<Mutex<HashMap<String, GroupCacheEntry>>>,
    /// 建群提交后故障注入开关（仅测试置位；生产恒 false）。
    pub(crate) fault_after_group_create: AtomicBool,
    /// 原生异步 PG 关系仓储（#684 3B-5）。PG 模式由组合根从共享 PG 后端注入；
    /// SQLite / 测试模式为 `None`，既有同步双后端 seam 继续兜底。
    pub(crate) pg_repo: Option<Arc<dyn RelationsPgRepo>>,
}

impl RelationsService {
    pub fn new(platform: PlatformState) -> Arc<Self> {
        Self::with_pg(platform, None)
    }

    /// 带原生异步 PG 仓储的构造入口（组合根 PG 模式使用）。
    pub fn with_pg(
        platform: PlatformState,
        pg_repo: Option<Arc<dyn RelationsPgRepo>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            platform,
            group_cache: Arc::new(Mutex::new(HashMap::new())),
            fault_after_group_create: AtomicBool::new(false),
            pg_repo,
        })
    }

    /// 测试专用：打开/关闭建群事务"提交前"故障注入（S-04 崩溃/中断重试回归）。
    /// 原 `Platform::fault_inject_group_create` 随关系域迁入本服务。
    pub fn fault_inject_group_create(&self, on: bool) {
        self.fault_after_group_create
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }
}

impl std::ops::Deref for RelationsService {
    type Target = Platform;
    fn deref(&self) -> &Platform {
        &self.platform
    }
}

/// 关系服务的公开同步 seam：供 server 集成测试与其它组合根 crate（如
/// `crates/platform` 集成测试经 dev-dep 复用本挂载）直接驱动群生命周期、
/// 成员缓存读与入群审批。HTTP 生产路径走 `http` 与 `offload`；本 trait
/// 只把 `domain` 层已实现的同步方法透出，不重写任何规则。
///
/// `domain` 模块是 crate 内可见（`pub(crate) mod domain`），外部测试 crate 无法
/// 直接调用其 `pub fn`；经此 trait 在本 crate 内委托，保证外部集成测试与
/// `Stack.relations` 拿到的是同一套服务方法。
pub trait RelationsServiceApi {
    fn create_group(
        &self,
        owner: &str,
        name: &str,
        member_ids: &[String],
    ) -> wxlike_platform::Result<String>;
    fn add_members(
        &self,
        group_id: &str,
        actor: &str,
        user_ids: &[String],
    ) -> wxlike_platform::Result<usize>;
    fn remove_member(
        &self,
        group_id: &str,
        actor: &str,
        target: &str,
    ) -> wxlike_platform::Result<()>;
    fn leave_group(&self, group_id: &str, actor: &str) -> wxlike_platform::Result<()>;
    fn cached_members(&self, group_id: &str) -> wxlike_platform::Result<Option<Vec<String>>>;
    fn group_cache_len(&self) -> usize;
    fn decide_join_request(
        &self,
        group: &str,
        actor: &str,
        user: &str,
        approve: bool,
    ) -> wxlike_platform::Result<()>;
    fn group_header(
        &self,
        group_id: &str,
    ) -> wxlike_platform::Result<Option<(String, String, String, i64)>>;
    fn is_member(&self, group_id: &str, user_id: &str) -> wxlike_platform::Result<bool>;
    fn role_of(&self, group_id: &str, user_id: &str) -> wxlike_platform::Result<String>;
}

impl RelationsServiceApi for RelationsService {
    fn create_group(
        &self,
        owner: &str,
        name: &str,
        member_ids: &[String],
    ) -> wxlike_platform::Result<String> {
        self.create_group(owner, name, member_ids)
    }

    fn add_members(
        &self,
        group_id: &str,
        actor: &str,
        user_ids: &[String],
    ) -> wxlike_platform::Result<usize> {
        self.add_members(group_id, actor, user_ids)
    }

    fn remove_member(
        &self,
        group_id: &str,
        actor: &str,
        target: &str,
    ) -> wxlike_platform::Result<()> {
        self.remove_member(group_id, actor, target)
    }

    fn leave_group(&self, group_id: &str, actor: &str) -> wxlike_platform::Result<()> {
        self.leave_group(group_id, actor)
    }

    fn cached_members(&self, group_id: &str) -> wxlike_platform::Result<Option<Vec<String>>> {
        self.cached_members(group_id)
    }

    fn group_cache_len(&self) -> usize {
        self.group_cache_len()
    }

    fn decide_join_request(
        &self,
        group: &str,
        actor: &str,
        user: &str,
        approve: bool,
    ) -> wxlike_platform::Result<()> {
        self.decide_join_request(group, actor, user, approve)
    }

    fn group_header(
        &self,
        group_id: &str,
    ) -> wxlike_platform::Result<Option<(String, String, String, i64)>> {
        self.group_header(group_id)
    }

    fn is_member(&self, group_id: &str, user_id: &str) -> wxlike_platform::Result<bool> {
        self.is_member(group_id, user_id)
    }

    fn role_of(&self, group_id: &str, user_id: &str) -> wxlike_platform::Result<String> {
        self.role_of(group_id, user_id)
    }
}

/// 装配关系域路由并注入共享状态。由 `server::stack::assemble_apps` 调用一次。
///
/// 返回装配好的路由与共享的 `RelationsService` 句柄（Stack 暴露给集成测试
/// 调用建群/禁言等同步 seam）。同时把群缓存失效钩子注册到 `Platform`：治理事件
/// （`CacheClear{scope:"group"}`）与账户注销等存活 platform 路径调用
/// `Platform::invalidate_group` 时，会清掉本挂载持有的同一份缓存，避免双轨缓存。
pub fn assemble(
    platform: &PlatformState,
    pg_repo: Option<Arc<dyn RelationsPgRepo>>,
) -> (Router, Arc<RelationsService>) {
    let service = RelationsService::with_pg(platform.clone(), pg_repo);
    let cache = Arc::clone(&service.group_cache);
    platform.set_group_cache_clear_hook(Arc::new(move |group_id: &str| {
        cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(group_id);
    }));
    // 存活 platform 域（keys/status/profile_visibility/call/read）经此端口读关系事实。
    platform.set_relation_facts(service.clone() as Arc<dyn RelationFacts>);

    let state = RelationsState {
        platform: platform.clone(),
        service: Arc::clone(&service),
    };

    let router = Router::new()
        .merge(http::friends::routes())
        .merge(http::groups::routes())
        .merge(http::groups_admin::routes())
        .merge(http::relations::routes())
        .with_state(state);
    let router = wxlike_platform::Platform::apply_request_layers(router, platform.clone());
    (router, service)
}

/// PG 模式下从共享 PG URL 构造原生异步关系仓储；SQLite / 未给 URL 返回 `None`。
///
/// 复用组合根解析出的共享 PG 连接串（与 content / commerce 同一后端），不另造
/// 解析；仓储内部持共享 `PgPool`，在 server 主 tokio runtime 上原生异步执行。
pub async fn open_relations_pg(
    pg_url: Option<&str>,
) -> wxlike_relations::PgRelResult<Option<Arc<dyn RelationsPgRepo>>> {
    let Some(url) = pg_url else {
        return Ok(None);
    };
    let repo = PgRelationsRepo::open(url).await?;
    Ok(Some(Arc::new(repo)))
}

/// 把返回 [`PlatformError`] 的同步服务调用移到阻塞池（ADR-28）。
///
/// 闭包持有 `Arc<RelationsService>`（`'static` + `Send`），事务在闭包内完整
/// 完成；阻塞任务本身 panic/取消才折成 500，业务错误原样透传。
pub(crate) async fn offload<T, F>(state: &RelationsState, f: F) -> Result<T, PlatformError>
where
    F: FnOnce(&RelationsService) -> Result<T, PlatformError> + Send + 'static,
    T: Send + 'static,
{
    let service = Arc::clone(&state.service);
    let ran = tokio::task::spawn_blocking(move || f(&service)).await;
    match ran {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(err),
        Err(join) => Err(PlatformError::Internal(format!(
            "relations blocking task failed: {join}"
        ))),
    }
}

/// `offload` 的 `ApiError` 版本：给返回 `ApiError` 的 HTTP 处理器用。
pub(crate) async fn offload_api<T, F>(state: &RelationsState, f: F) -> Result<T, ApiError>
where
    F: FnOnce(&RelationsService) -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    let service = Arc::clone(&state.service);
    let ran = tokio::task::spawn_blocking(move || f(&service)).await;
    match ran {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(err),
        Err(join) => Err(ApiError::from(PlatformError::Internal(format!(
            "relations blocking task failed: {join}"
        )))),
    }
}
