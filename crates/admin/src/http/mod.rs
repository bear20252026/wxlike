//! HTTP 面：路由、准入、处理器。
//!
//! 三条贯穿全文件的规矩：
//!
//! * **读**要么带静态令牌（`Authorization: Bearer $WXLIKE_ADMIN_TOKEN`），要么带
//!   登录后的会话令牌；
//! * **写**必须带会话令牌，且会话 `mfa=true`（D3 的验收面），且角色够级别；
//!   静态令牌**不能**写——它不对应任何一个"人"，写不出可追责的留痕；
//! * 静态令牌走常量时间比较（`auth::constant_time_eq`）：能被计时探测的凭据就
//!   不该有短路返回。
//!
//! # 准入写在哪，就是什么性质（#245）
//!
//! 以前这个文件在每个处理器第一行写一句 `require_*(&app, &headers)?`，读起来像
//! "先鉴权"。但 axum 的参数提取发生在 handler 体**之前**，那句实际跑在
//! `ApiJson` 之后：未认证的人先拿到 422，而 422 的消息里带着字段名。
//!
//! 现在认证只有一份实现（[`crate::auth::from_parts`]），从两处调用：
//!
//! 1. 路由层的 [`crate::auth::gate`]：包在 router 外面，body 还没被碰过。
//!    [`crate::auth::is_public`] 之外的路径**默认在门后**——
//!    新增管理端点不登记任何东西就已经有这条顺序保证。
//! 2. handler 参数上的 [`crate::auth::AdminAuth`] 提取器：本文件的会话面
//!    （`/api/me`、`/api/me/totp/*`、`/api/logout`、`/api/op/{op}`）用它拿身份。
//!
//! 顺序契约由 `crates/admin/tests/g14_01_authn_order.rs` 逐条钉住；
//! 两个老兜底用例仍然有效（`d1_read_only.rs::reads_require_a_credential_and_reject_a_wrong_one`
//! 每个读端点无令牌/错令牌各打一遍，`d3_rbac_mfa.rs::static_token_cannot_write_at_all`
//! 每条写操作都要能拒掉静态令牌）。
//!
//! 授权（谁能做什么）照旧在服务端：[`crate::auth::authorize`] 与
//! [`crate::auth::require`]，一句都不许少。
//!
//! 拆分说明：`health`（存活/页面/安全头）、`reads`（只读 handler 与查询参数）、
//! `session`（登录/会话/TOTP）、`ops`（`/api/op/{op}` 写操作编排）分在兄弟子模块，
//! 共用 `App` 与私有 `Shared`。公开面仍由 `crate::http::App` 暴露，`lib.rs` 不变。

use std::sync::{Arc, OnceLock};

use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;

use crate::accounts::AccountStore;
use crate::auth;
use crate::config::Config;
use crate::error::Result;
use crate::g14::G14;
use crate::mount::registration;
use crate::platform_sessions::AdminSessionIssuer;
use crate::read::PlatformRead;
use crate::session_resolver::AdminAccountSessions;
use crate::store::Store;

mod health;
mod ops;
mod reads;
mod session;
use health::{health, security_headers};
use ops::run_op;
use reads::{audit, catalog, groups, moderation, oplog, read_one_report, reports, stats, users};
use session::{login, logout, me, refresh, revoke, totp_confirm, totp_disable, totp_enroll};

pub struct App {
    read: PlatformRead,
    accounts: AccountStore,
    store: Store,
    g14: G14,
    /// #683 嵌入式直调的平台句柄。
    platform: Option<wxlike_platform::PlatformState>,
    cfg: Config,
    /// 平台 admin 会话签发/吊销端口（第 4 轮）。测试可在装配后注入；
    /// 生产 `App::open` 尝试挂 `Platform`，失败则留 `None`，登录回退本地会话。
    session_issuer: OnceLock<Arc<dyn AdminSessionIssuer>>,
    /// #683：共享鉴权脊柱的 admin 会话解析端口（`AdminSession` 提取器使用）。
    /// 只产出 `Audience::Admin`；用户 token 在这一面永远不会被当作管理会话。
    session_resolver: Arc<dyn wxlike_api::SessionResolver>,
    started: std::time::Instant,
}

impl App {
    /// 打开两个库并装配。失败就返回错误——不带着坏配置起服务。
    ///
    /// 平台库（只读）与 adminx 库（读写）指向两个文件；G14 的运营域表
    /// （`g14_*`）落在 adminx 库里，与 D1/D2/D3 的账号表同库不同表。
    pub async fn open(cfg: &Config) -> Result<Arc<Self>> {
        match wxlike_platform::Platform::open(Some(cfg.platform_db.to_string_lossy().as_ref())) {
            Ok(platform) => {
                Self::open_with_platform(
                    cfg,
                    std::sync::Arc::new(platform),
                    std::sync::Arc::new(
                        wxlike_commerce::Commerce::sandbox_in_memory()
                            .map_err(|e| crate::error::AdminError::upstream(503, e.to_string()))?,
                    ),
                )
                .await
            }
            Err(err) => {
                tracing::warn!(
                    %err,
                    "平台会话句柄打开失败：HTTP 登录将回退 adminx 本地会话，                     不签发平台 access/refresh 对；请确认平台库已由同版本 server 迁移"
                );
                Self::open_local(cfg).await
            }
        }
    }

    /// #683 嵌入式部署：复用 server 组合根已经装配好的**同一个**平台句柄
    /// （同一 SQLite/PG 连接与内存态），不再另开一份平台连接；登录签发/吊销
    /// admin 会话直接走该句柄，adminx 仍只读平台库、只写自己的账号库。
    pub async fn open_with_platform(
        cfg: &Config,
        platform: wxlike_platform::PlatformState,
        commerce: std::sync::Arc<wxlike_commerce::Commerce>,
    ) -> Result<Arc<Self>> {
        // #683 PG 运行时：admin 复用主进程唯一的 PgPool，读写落在独立 `admin`
        // schema（根迁移 0002），读面走同一池的只读连接查 public schema。
        // 不再另开 SQLite adminx.db 文件；SQLite 分支仅保留给既有单测/夹具。
        let (read, accounts, store) = if let Some(pool) = platform.postgres_pool() {
            let pool = (*pool).clone();
            let read = PlatformRead::from_pool(pool.clone()).await?;
            let accounts = AccountStore::open_pg(pool.clone()).await?;
            let store = Store::open_pg(pool).await?;
            (read, accounts, store)
        } else {
            (
                PlatformRead::open(&cfg.platform_db)?,
                AccountStore::open(&cfg.accounts_db).await?,
                Store::open(&cfg.accounts_db).await?,
            )
        };
        let g14 = G14::with_direct(
            store.clone(),
            platform.clone(),
            cfg.platform_token.clone(),
            commerce,
        )?;
        let app = Self::build(
            read,
            accounts,
            store,
            g14,
            cfg.clone(),
            Some(platform.clone()),
        );
        app.attach_session_issuer(platform);
        Ok(app)
    }

    async fn open_local(cfg: &Config) -> Result<Arc<Self>> {
        let read = PlatformRead::open(&cfg.platform_db)?;
        let accounts = AccountStore::open(&cfg.accounts_db).await?;
        let store = Store::open(&cfg.accounts_db).await?;
        let commerce = std::sync::Arc::new(
            wxlike_commerce::Commerce::sandbox_in_memory()
                .map_err(|e| crate::error::AdminError::upstream(503, e.to_string()))?,
        );
        let g14 = G14::with_ports(
            store.clone(),
            std::sync::Arc::new(crate::identity::UnavailableIdentityPort),
            commerce,
            std::sync::Arc::new(crate::privacy_port::UnavailablePrivacyPort),
        )?;
        Ok(Self::build(read, accounts, store, g14, cfg.clone(), None))
    }

    /// 只读测试装配（无平台句柄）：读面可用，写域显式失败关闭。
    pub async fn assemble(
        read: PlatformRead,
        accounts: AccountStore,
        cfg: Config,
    ) -> Result<Arc<Self>> {
        let store = Store::open(&cfg.accounts_db).await?;
        let commerce = std::sync::Arc::new(
            wxlike_commerce::Commerce::sandbox_in_memory()
                .map_err(|e| crate::error::AdminError::upstream(503, e.to_string()))?,
        );
        let g14 = G14::with_ports(
            store.clone(),
            std::sync::Arc::new(crate::identity::UnavailableIdentityPort),
            commerce,
            std::sync::Arc::new(crate::privacy_port::UnavailablePrivacyPort),
        )?;
        Ok(Self::build(read, accounts, store, g14, cfg, None))
    }

    /// 集成测试装配：读面 + 已装配平台句柄，写域进程内直调。
    pub async fn assemble_with_platform(
        read: PlatformRead,
        accounts: AccountStore,
        cfg: Config,
        platform: wxlike_platform::PlatformState,
        commerce: std::sync::Arc<wxlike_commerce::Commerce>,
    ) -> Result<Arc<Self>> {
        let store = Store::open(&cfg.accounts_db).await?;
        let g14 = G14::with_direct(
            store.clone(),
            platform.clone(),
            cfg.platform_token.clone(),
            commerce,
        )?;
        let issue_platform_session = cfg.platform_admin_user_id.is_some();
        let app = Self::build(read, accounts, store, g14, cfg, Some(platform.clone()));
        if issue_platform_session {
            app.attach_session_issuer(platform);
        }
        Ok(app)
    }

    /// G14 集成测试用：域侧端口由测试注入（fixture），其余与生产一致。
    pub fn assemble_with_ports(
        read: PlatformRead,
        accounts: AccountStore,
        store: Store,
        cfg: Config,
        identity: std::sync::Arc<dyn crate::identity::PlatformPort>,
        commerce: std::sync::Arc<wxlike_commerce::Commerce>,
        privacy: crate::privacy_port::SharedPrivacyPort,
    ) -> Result<Arc<Self>> {
        let g14 = G14::with_ports(store.clone(), identity, commerce, privacy)?;
        Ok(Self::build(read, accounts, store, g14, cfg, None))
    }

    fn build(
        read: PlatformRead,
        accounts: AccountStore,
        store: Store,
        g14: G14,
        cfg: Config,
        platform: Option<wxlike_platform::PlatformState>,
    ) -> Arc<Self> {
        let session_resolver: Arc<dyn wxlike_api::SessionResolver> = Arc::new(
            AdminAccountSessions::new(accounts.clone(), cfg.token.clone()),
        );
        Arc::new(Self {
            read,
            accounts,
            store,
            g14,
            platform,
            cfg,
            session_issuer: OnceLock::new(),
            session_resolver,
            started: std::time::Instant::now(),
        })
    }

    pub fn read(&self) -> &PlatformRead {
        &self.read
    }

    pub fn accounts(&self) -> &AccountStore {
        &self.accounts
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn g14(&self) -> &G14 {
        &self.g14
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// 测试/组合根注入平台会话签发器（生产由 [`App::open`] 自动挂 `Platform`）。
    pub fn attach_session_issuer(&self, issuer: Arc<dyn AdminSessionIssuer>) {
        let _ = self.session_issuer.set(issuer);
    }

    /// 当前平台会话签发器；未装配（只读测试装配）时为 `None`。
    pub fn session_issuer(&self) -> Option<&Arc<dyn AdminSessionIssuer>> {
        self.session_issuer.get()
    }

    /// #683：共享鉴权脊柱的 admin 会话解析端口（`AdminSession` 提取器使用）。
    pub fn session_resolver(&self) -> Arc<dyn wxlike_api::SessionResolver> {
        self.session_resolver.clone()
    }

    pub fn platform(&self) -> Option<&wxlike_platform::PlatformState> {
        self.platform.as_ref()
    }

    pub fn router(self: &Arc<Self>) -> Router {
        let router = Router::new()
            .route("/health", get(health))
            // G00 挂载自省（公开探针，见 auth::PUBLIC_PATHS）：未登记返回 200 available:false。
            .route("/api/admin/registration", get(registration))
            .route("/api/stats", get(stats))
            .route("/api/users", get(users))
            .route("/api/groups", get(groups))
            .route("/api/audit", get(audit))
            .route("/api/reports", get(reports))
            .route("/api/reports/{id}", get(read_one_report))
            .route("/api/moderation", get(moderation))
            .route("/api/oplog", get(oplog))
            .route("/api/ops", get(catalog))
            .route("/api/login", post(login))
            .route("/api/logout", post(logout))
            // refresh 公开（body 带 refresh_token，无 access bearer）；revoke 在门后。
            .route("/api/admin/auth/refresh", post(refresh))
            .route("/api/admin/auth/revoke", post(revoke))
            .route("/api/me/totp/enroll", post(totp_enroll))
            .route("/api/me/totp/confirm", post(totp_confirm))
            .route("/api/me/totp/disable", post(totp_disable))
            .route("/api/op/{op}", post(run_op))
            .merge(crate::g14::router())
            // 未命中路由：统一 JSON 404；旧内置/静态管理页已删除（#683），
            // 前端改由 server 的 web_static 托管，admin 仅保留 API 面。
            .fallback(fallback)
            .with_state(self.clone());
        // `/api/me` 单独挂到本地 state 包装上，使 `AdminSession` 提取器能从该
        // state 取到 `Arc<dyn SessionResolver>`（孤儿规则不允许直接为外部
        // `Arc<dyn ...>` + `Arc<App>` 写 FromRef）。合并后统一套响应头与默认拒绝门。
        let me_router: Router = Router::new()
            .route("/api/me", get(me))
            .with_state(AdminSessionState(self.clone()));
        router
            .merge(me_router)
            // M-10：安全响应头包在路由上（仅 HTML 需要 CSP，但 API 响应加上也
            // 无害，且能覆盖将来新增的页面）。
            .layer(axum::middleware::from_fn(security_headers))
            // 默认拒绝：除 `auth::is_public` 之外的每一条路由都先过门。
            // 门跑在 router 外面，所以 body 解析不可能先于凭据校验（#245）。
            .layer(axum::middleware::from_fn_with_state(
                self.clone(),
                auth::gate,
            ))
    }

    /// 起服务并返回监听地址（测试用 `127.0.0.1:0`；转发面必须走真 HTTP）。
    pub async fn bind_and_serve(
        self: &Arc<Self>,
        bind: &str,
    ) -> anyhow::Result<(std::net::SocketAddr, tokio::task::JoinHandle<()>)> {
        // #683：管理面只允许独立回环监听，绝不接受 0.0.0.0/[::] 公网绑定。
        let requested: std::net::SocketAddr = bind
            .parse()
            .map_err(|err| anyhow::anyhow!("WXLIKE_ADMIN_HTTP 非法 {bind:?}: {err}"))?;
        if !requested.ip().is_loopback() {
            return Err(crate::config::ConfigError::NonLoopbackBind(bind.to_string()).into());
        }
        let listener = tokio::net::TcpListener::bind(requested).await?;
        let addr = listener.local_addr()?;
        let app = self.clone();
        let handle = tokio::spawn(async move {
            // M-06：带上 TCP 对端地址，登录退避与留痕才有真实来源。
            let service = app
                .router()
                .into_make_service_with_connect_info::<std::net::SocketAddr>();
            if let Err(err) = axum::serve(listener, service).await {
                tracing::error!(%err, "adminx HTTP 服务结束");
            }
        });
        Ok((addr, handle))
    }

    pub fn uptime_ms(&self) -> u128 {
        self.started.elapsed().as_millis()
    }
}

async fn fallback(request: axum::extract::Request) -> axum::response::Response {
    let path = request.uri().path().to_string();
    (
        axum::http::StatusCode::NOT_FOUND,
        axum::Json(serde_json::json!({
            "error": "接口不存在",
            "code": "ADMIN_API_NOT_FOUND",
            "path": path,
        })),
    )
        .into_response()
}

type Shared = Arc<App>;

/// `/api/me` 的本地 state 包装：只用于满足孤儿规则并提供 `AdminSession` 提取器
/// 所需的 `Arc<dyn SessionResolver>`；业务处理仍委托到同一个 `Arc<App>`。
#[derive(Clone)]
pub(crate) struct AdminSessionState(Arc<App>);

impl AdminSessionState {
    pub(crate) fn app(&self) -> &Arc<App> {
        &self.0
    }
}

impl std::ops::Deref for AdminSessionState {
    type Target = App;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl axum::extract::FromRef<AdminSessionState> for Shared {
    fn from_ref(state: &AdminSessionState) -> Self {
        state.0.clone()
    }
}

impl axum::extract::FromRef<AdminSessionState> for Arc<dyn wxlike_api::SessionResolver> {
    fn from_ref(state: &AdminSessionState) -> Self {
        state.0.session_resolver()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn constant_time_compare_matches_only_equal_strings() {
        assert!(auth::constant_time_eq("abc123", "abc123"));
        assert!(!auth::constant_time_eq("abc123", "abc124"));
        assert!(!auth::constant_time_eq("abc123", "abc12"));
        assert!(!auth::constant_time_eq("", "x"));
        assert!(auth::constant_time_eq("", ""));
    }
}
