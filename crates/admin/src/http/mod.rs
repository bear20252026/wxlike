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
//! 授权（谁能做什么）照旧在服务端：[`crate::rbac::authorize`] 与
//! [`crate::auth::require`]，一句都不许少。
//!
//! 拆分说明：`health`（存活/页面/安全头）、`reads`（只读 handler 与查询参数）、
//! `session`（登录/会话/TOTP）、`ops`（`/api/op/{op}` 写操作编排）分在兄弟子模块，
//! 共用 [`App`] 与 [`Shared`]。公开面仍由 `crate::http::App` 暴露，`lib.rs` 不变。

use std::sync::Arc;

use axum::routing::{get, post};
use axum::Router;

use crate::accounts::AccountStore;
use crate::auth;
use crate::config::Config;
use crate::error::Result;
use crate::g14::G14;
use crate::read::PlatformRead;
use crate::store::Store;
use crate::upstream::Upstream;

mod health;
mod ops;
mod reads;
mod session;

use health::{health, page, security_headers};
use ops::run_op;
use reads::{audit, catalog, groups, moderation, oplog, read_one_report, reports, stats, users};
use session::{login, logout, me, totp_confirm, totp_disable, totp_enroll};

pub struct App {
    read: PlatformRead,
    accounts: AccountStore,
    store: Store,
    g14: G14,
    upstream: Upstream,
    cfg: Config,
    started: std::time::Instant,
}

impl App {
    /// 打开两个库并装配。失败就返回错误——不带着坏配置起服务。
    ///
    /// 平台库（只读）与 adminx 库（读写）指向两个文件；G14 的运营域表
    /// （`g14_*`）落在 adminx 库里，与 D1/D2/D3 的账号表同库不同表。
    pub fn open(cfg: &Config) -> Result<Arc<Self>> {
        let read = PlatformRead::open(&cfg.platform_db)?;
        let accounts = AccountStore::open(&cfg.accounts_db)?;
        let store = Store::open(&cfg.accounts_db)?;
        let upstream = Upstream::new(cfg.platform_url.clone(), cfg.platform_token.clone());
        let g14 = G14::with_http(store.clone(), upstream.clone());
        Ok(Self::build(
            read,
            accounts,
            store,
            g14,
            upstream,
            cfg.clone(),
        ))
    }

    /// 老调用点：三个端口全部走 HTTP 转发。把库打开错误交回调用方，
    /// 不再在装配阶段 panic；集成测试按普通 `Result` 处理。
    pub fn assemble(read: PlatformRead, accounts: AccountStore, cfg: Config) -> Result<Arc<Self>> {
        let store = Store::open(&cfg.accounts_db)?;
        let upstream = Upstream::new(cfg.platform_url.clone(), cfg.platform_token.clone());
        let g14 = G14::with_http(store.clone(), upstream.clone());
        Ok(Self::build(read, accounts, store, g14, upstream, cfg))
    }

    /// G14 集成测试用：域侧端口由测试注入（fixture），其余与生产一致。
    pub fn assemble_with_ports(
        read: PlatformRead,
        accounts: AccountStore,
        store: Store,
        cfg: Config,
        identity: std::sync::Arc<dyn crate::identity::PlatformPort>,
        content: std::sync::Arc<dyn crate::publishing::ContentPort>,
        money: std::sync::Arc<dyn crate::commerce::MoneyPort>,
        privacy: crate::privacy_port::SharedPrivacyPort,
    ) -> Arc<Self> {
        let upstream = Upstream::new(cfg.platform_url.clone(), cfg.platform_token.clone());
        let g14 = G14::with_ports(store.clone(), identity, content, money, privacy);
        Self::build(read, accounts, store, g14, upstream, cfg)
    }

    fn build(
        read: PlatformRead,
        accounts: AccountStore,
        store: Store,
        g14: G14,
        upstream: Upstream,
        cfg: Config,
    ) -> Arc<Self> {
        Arc::new(Self {
            read,
            accounts,
            store,
            g14,
            upstream,
            cfg,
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

    pub fn router(self: &Arc<Self>) -> Router {
        Router::new()
            .route("/", get(page))
            .route("/health", get(health))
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
            .route("/api/me", get(me))
            .route("/api/me/totp/enroll", post(totp_enroll))
            .route("/api/me/totp/confirm", post(totp_confirm))
            .route("/api/me/totp/disable", post(totp_disable))
            .route("/api/op/{op}", post(run_op))
            .merge(crate::g14::router())
            .with_state(self.clone())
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
        let listener = tokio::net::TcpListener::bind(bind).await?;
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

type Shared = Arc<App>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_compare_matches_only_equal_strings() {
        assert!(auth::constant_time_eq("abc123", "abc123"));
        assert!(!auth::constant_time_eq("abc123", "abc124"));
        assert!(!auth::constant_time_eq("abc123", "abc12"));
        assert!(!auth::constant_time_eq("", "x"));
        assert!(auth::constant_time_eq("", ""));
    }
}
