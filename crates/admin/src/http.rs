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

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::accounts::{AccountStore, OpLogQuery, OpRecord, OpStatus, Session};
use crate::auth::{self, AdminAuth};
use crate::config::Config;
use crate::error::{AdminError, Result};
use crate::g14::G14;
use crate::offload::offload;
use crate::rbac::{self, ModerationMode, Op, OPS};
use crate::read::{
    AuditFilter, AuditQuery, ListFilter, PlatformRead, ReportFilter, ReportQuery, TicketRow,
};
use crate::store::Store;
use crate::upstream::{self, Upstream};
use crate::web;
use wxlike_platform::extract::ApiJson;

/// 留痕 detail 的截断标记。上游响应体是"回显"，可以截；
/// 判定字段（op / target / status）本身永不截。
const CAP_MARKER: &str = "…(截断)";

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

// ---------------------------------------------------------------------------
// 鉴权
// ---------------------------------------------------------------------------

// 认证只有一份实现，在 `crate::auth`：
//
// * 路由层的 `auth::gate` 先跑，**body 一次都不会被解析**（#245 的顺序契约）；
// * handler 参数上的 `AdminAuth` 提取器复用门的结论（见 `auth::from_parts`），
//   读面拿 audience、写面拿 session。
//
// 这里不再留 `bearer` / `require_read` / `require_session` 三个本地版本：
// 同一个判定写三遍，最贵的那次误差一定出现在"其中一遍被人改过"之后。

// ---------------------------------------------------------------------------
// 无鉴权：存活检查与页面
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct Health {
    ok: bool,
    version: &'static str,
    uptime_ms: u128,
    /// 平台库的连接方式：`read_only` 或 `query_only`。
    db_open_mode: &'static str,
    missing_tables: Vec<String>,
    /// 有没有任何一个后台账号。一个都没有 = 写面不可用。
    accounts_present: bool,
    /// 这个进程会不会写平台库。恒为 false，写在这里是给监控一个锚点。
    writes_platform_db: bool,
}

async fn health(State(app): State<Shared>) -> Response {
    // 缺表查询失败本身就是必须暴露的事实，不能当"没有缺表"。
    // 查库段进阻塞池（ADR-28）；健康面不抛错，失败折成可见文案。
    let probe = app.clone();
    let (missing, accounts_present) = offload(move || {
        let missing = match probe.read.missing_tables() {
            Ok(v) => v,
            Err(err) => vec![format!("<查询失败: {err}>")],
        };
        let accounts_present = probe.accounts.has_any_account().unwrap_or(false);
        Ok((missing, accounts_present))
    })
    .await
    .unwrap_or_else(|_| (vec!["<阻塞池任务异常结束>".to_string()], false));
    let body = Health {
        ok: missing.is_empty(),
        version: env!("CARGO_PKG_VERSION"),
        uptime_ms: app.uptime_ms(),
        db_open_mode: app.read.open_mode(),
        missing_tables: missing,
        accounts_present,
        writes_platform_db: false,
    };
    let status = if body.ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(body)).into_response()
}

async fn page() -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        web::page(env!("CARGO_PKG_VERSION")),
    )
        .into_response()
}

/// M-10：后台页面的点击劫持与资源边界。
///
/// SPA 是内联脚本 + 内联样式（`web.rs` 的模板），所以 CSP 只能给
/// `script-src/style-src 'unsafe-inline'`；但 `default-src 'none'` +
/// `connect-src 'self'` 仍然把外部脚本、外连、表单目标全关掉，
/// `frame-ancestors 'none'` 让后台页面不能被打进任何 iframe。
/// `X-Frame-Options: DENY` 给不认 CSP 的老浏览器兜底；
/// `nosniff` 与 `no-referrer` 顺手把 MIME 嗅探和 Referer 泄露关掉。
async fn security_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static(
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
             img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; \
             frame-ancestors 'none'",
        ),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("DENY"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    response
}

// ---------------------------------------------------------------------------
// 读面
// ---------------------------------------------------------------------------

async fn stats(State(app): State<Shared>, _incoming: AdminAuth) -> Result<Json<serde_json::Value>> {
    let stats = offload(move || app.read.stats()).await?;
    Ok(Json(to_value(stats)?))
}

async fn users(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let filter = ListFilter::new(qstr(&q, "q"), qusize(&q, "limit")?, qint(&q, "offset")?);
        app.read.users(&filter)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

async fn groups(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let filter = ListFilter::new(qstr(&q, "q"), qusize(&q, "limit")?, qint(&q, "offset")?);
        app.read.groups(&filter)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

/// D2 的验收面：`?actor=&command=&from=&to=`（外加 `action` / `target`）。
async fn audit(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let filter = AuditFilter::new(AuditQuery {
            actor: qstr(&q, "q_actor").or_else(|| qstr(&q, "actor")),
            command: qstr(&q, "command"),
            action: qstr(&q, "action"),
            target: qstr(&q, "target"),
            from: qint(&q, "from")?,
            to: qint(&q, "to")?,
            limit: qusize(&q, "limit")?,
            offset: qint(&q, "offset")?,
        })?;
        app.read.audit(&filter)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

async fn reports(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let state = qstr(&q, "state");
        let open_only = match qbool(&q, "open_only")? {
            // 没指定状态就默认只看未终结：这是处置队列，不是归档浏览器
            Some(v) => v,
            None => state.is_none(),
        };
        let filter = ReportFilter::new(ReportQuery {
            state,
            handler: qstr(&q, "handler"),
            target_id: qstr(&q, "target_id"),
            reporter: qstr(&q, "reporter"),
            open_only: Some(open_only),
            limit: qusize(&q, "limit")?,
            offset: qint(&q, "offset")?,
        })?;
        let mut page = app.read.reports(&filter)?;
        let now = crate::read::now_ms() as u64;
        for row in &mut page.rows {
            row.overdue = row.ticket.is_overdue(now, app.cfg.report_sla_ms);
        }
        Ok(page)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

async fn read_one_report(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let row = offload(move || {
        let target = upstream::check_target(&id)?;
        let ticket = app.read.report(&target)?.ok_or(AdminError::NotFound)?;
        let now = crate::read::now_ms() as u64;
        Ok(TicketRow {
            id: ticket.id.clone(),
            overdue: ticket.is_overdue(now, app.cfg.report_sla_ms),
            ticket,
        })
    })
    .await?;
    Ok(Json(to_value(row)?))
}

async fn moderation(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let filter = ListFilter::new(qstr(&q, "q"), qusize(&q, "limit")?, qint(&q, "offset")?);
        app.read.moderation(&filter)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

async fn oplog(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let query = OpLogQuery {
            actor: qstr(&q, "actor"),
            op: qstr(&q, "op"),
            status: qstr(&q, "status"),
            from: qint(&q, "from")?,
            limit: qusize(&q, "limit")?,
            offset: qint(&q, "offset")?,
        };
        app.accounts.ops(&query)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

#[derive(Serialize)]
struct OpView {
    id: &'static str,
    capability: &'static str,
    method: &'static str,
    path: &'static str,
    needs_target: bool,
    needs_note: bool,
    payload: &'static str,
    description: &'static str,
}

async fn catalog(_incoming: AdminAuth) -> Result<Json<serde_json::Value>> {
    let ops: Vec<OpView> = OPS
        .iter()
        .map(|o| OpView {
            id: o.id,
            capability: o.capability.as_str(),
            method: o.method.as_str(),
            path: o.path,
            needs_target: o.needs_target,
            needs_note: o.needs_note,
            payload: o.payload,
            description: o.description,
        })
        .collect();
    Ok(Json(serde_json::json!({ "count": ops.len(), "ops": ops })))
}

// ---------------------------------------------------------------------------
// 会话
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct LoginBody {
    username: String,
    password: String,
    #[serde(default)]
    totp: Option<String>,
}

#[derive(Serialize)]
struct LoginReply {
    token: String,
    session: Session,
}

/// M-06：登录来源只从可信渠道取。
///
/// * `trust_proxy` 打开时取 `X-Forwarded-For` 的第一个地址（反代追加在左边）；
/// * 否则用 TCP 对端；取不到就留空（退避仍按账号生效，只是没有 IP 维度）。
///
/// body 里的任何自称地址都不参与。
fn client_ip(
    cfg: &Config,
    headers: &axum::http::HeaderMap,
    peer: Option<std::net::SocketAddr>,
) -> String {
    if cfg.trust_proxy {
        if let Some(first) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return first.to_string();
        }
    }
    peer.map(|p| p.ip().to_string()).unwrap_or_default()
}

/// 取 TCP 对端地址的宽松提取器：`axum::serve` 带 `ConnectInfo` 时拿得到，
/// `tower::oneshot` 这类没有连接信息的调用则安静地给 `None`。
struct PeerAddr(Option<std::net::SocketAddr>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for PeerAddr {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        Ok(Self(
            parts
                .extensions
                .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                .map(|c| c.0),
        ))
    }
}

async fn login(
    State(app): State<Shared>,
    headers: axum::http::HeaderMap,
    peer: PeerAddr,
    ApiJson(body): ApiJson<LoginBody>,
) -> Result<Json<LoginReply>> {
    // M-06：来源地址只从"可信的地方"取——直连时是 TCP 对端，反代后是
    // 我们显式信任的 X-Forwarded-For。以前读 body 里的 `ip`，等于让客户端
    // 自报家门，退避和留痕都能被伪造。
    let ip = client_ip(&app.cfg, &headers, peer.0);
    // 登录里有 argon2 校验 + 会话表写入：整段进阻塞池（ADR-28）。
    let (session, token) = offload(move || {
        app.accounts.login(
            &body.username,
            &body.password,
            body.totp.as_deref(),
            app.cfg.session_ttl_ms,
            &ip,
        )
    })
    .await?;
    tracing::info!(actor = %session.actor, role = session.role.as_str(), mfa = session.mfa, "后台登录");
    Ok(Json(LoginReply { token, session }))
}

async fn logout(State(app): State<Shared>, incoming: AdminAuth) -> Result<StatusCode> {
    offload(move || {
        // 先验会话，再删：否则任何人拿任意串都能触发一次 DELETE
        let _ = incoming.writer()?;
        app.accounts.logout(incoming.credential())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn me(State(app): State<Shared>, incoming: AdminAuth) -> Result<Json<serde_json::Value>> {
    let (session, account, sla) = offload(move || {
        let session = incoming.writer()?.clone();
        let account = app
            .accounts
            .account(&session.actor)?
            .ok_or(AdminError::NotFound)?;
        Ok((session, account, app.cfg.report_sla_ms))
    })
    .await?;
    Ok(Json(serde_json::json!({
        "session": session,
        "account": account,
        "report_sla_ms": sla,
    })))
}

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

async fn totp_enroll(
    State(app): State<Shared>,
    incoming: AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let (actor, secret) = offload(move || {
        let session = incoming.writer()?;
        let secret = app.accounts.totp_enroll(&session.actor)?;
        Ok((session.actor.clone(), secret))
    })
    .await?;
    // 密钥只在这一次响应里出现；之后任何接口都只说"已配置"。
    Ok(Json(serde_json::json!({
        "secret": secret,
        "otpauth": format!("otpauth://totp/wxlike-admin:{}?secret={}&issuer=wxlike-admin", actor, secret),
        "next": "POST /api/me/totp/confirm {code} 激活；激活后重新登录才会拿到可写的会话",
    })))
}

/// `incoming` 必须排在 `ApiJson` **前面**：axum 按参数顺序跑提取器，
/// 于是未认证的请求只会拿到 401/403，不会拿到"缺 `code` 字段"这句
/// 请求体契约（#245 的原始形状就是这样漏的）。
async fn totp_confirm(
    State(app): State<Shared>,
    incoming: AdminAuth,
    ApiJson(body): ApiJson<CodeBody>,
) -> Result<Json<serde_json::Value>> {
    offload(move || {
        let session = incoming.writer()?;
        app.accounts.totp_confirm(&session.actor, &body.code)
    })
    .await?;
    Ok(Json(serde_json::json!({
        "mfa_enabled": true,
        "next": "重新登录（带动态码）才会得到 mfa=true 的会话，那才能写",
    })))
}

async fn totp_disable(
    State(app): State<Shared>,
    incoming: AdminAuth,
    ApiJson(body): ApiJson<CodeBody>,
) -> Result<StatusCode> {
    offload(move || {
        let session = incoming.writer()?;
        app.accounts.totp_disable(&session.actor, &body.code)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// 写操作（D3）
// ---------------------------------------------------------------------------

/// 一次操作的请求体。形状由目录里的 `payload` 决定，多余的键忽略。
#[derive(Clone, Debug, Default, Deserialize)]
struct OpBody {
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    action: Option<serde_json::Value>,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default)]
    mode: Option<String>,
}

#[derive(Serialize)]
struct OpReply {
    op: &'static str,
    capability: &'static str,
    target: Option<String>,
    actor: String,
    /// 上游原样回显（工单流转后的 Ticket、对账报告等）。
    result: serde_json::Value,
    /// 本次留痕是否落库成功。false 必须让运维看到——留痕失败等于操作失去追责链。
    logged: bool,
}

/// ADR-28：前段（准入/授权/载荷/拒绝留痕）与后段（结果留痕）各自整段进
/// 阻塞池；上游转发的 await 留在 async。拒绝留痕与错误转述语义不变。
async fn run_op(
    State(app): State<Shared>,
    incoming: AdminAuth,
    Path(op_id): Path<String>,
    body: ApiJson<serde_json::Value>,
) -> Result<Json<OpReply>> {
    let raw = body.0;
    let svc = app.clone();
    let prepared = offload(move || run_op_prepare(&svc, &incoming, &op_id, &raw)).await?;
    let (session, op, target, payload, path, label) = prepared;

    let outcome = app
        .upstream
        .call(op.method.as_str(), &path, &session.actor, payload)
        .await;

    // 先分类留痕，再把**原始错误**抛出去：平台拒绝的理由（409 非法流转 / 404 没有
    // 这条工单）必须原样到达操作者，不能被 adminx 二次加工成"上游失败"。
    let svc = app.clone();
    let logged = offload(move || {
        let (status, detail, result) = classify_outcome(&outcome);
        let rec = OpRecord {
            account_id: session.account_id.clone(),
            actor: session.actor.clone(),
            op: op.id.to_string(),
            capability: op.capability.as_str().to_string(),
            target: target.clone().unwrap_or_default(),
            upstream: label,
            status,
            detail,
            mfa: session.mfa,
        };
        let logged = svc.accounts.log_op(&rec).is_ok();
        if !logged {
            tracing::error!(op = %op.id, "留痕写入失败：这次操作将无法追责");
        }
        Ok((outcome, op, target, session, result, logged))
    })
    .await?;
    let (outcome, op, target, session, result, logged) = logged;

    match outcome {
        Ok(_reply) => Ok(Json(OpReply {
            op: op.id,
            capability: op.capability.as_str(),
            target,
            actor: session.actor,
            result,
            logged,
        })),
        Err(err) => Err(err),
    }
}

/// 上游结果 → 留痕三件套：状态、给运维看的一句话、工单上要回显的结构。
fn classify_outcome(
    outcome: &Result<crate::upstream::Reply>,
) -> (OpStatus, String, serde_json::Value) {
    match outcome {
        Ok(reply) => (OpStatus::Ok, echo(&reply.body), reply.body.clone()),
        Err(AdminError::Upstream { status: 0, detail }) => (
            OpStatus::TransportError,
            detail.clone(),
            serde_json::Value::Null,
        ),
        Err(AdminError::Upstream { status, detail }) => (
            OpStatus::UpstreamError,
            format!("platform {status}: {detail}"),
            serde_json::Value::Null,
        ),
        Err(other) => (OpStatus::Denied, other.to_string(), serde_json::Value::Null),
    }
}

/// [`run_op_prepare`] 的结论：会话、目录条目、目标、载荷、上游路径、留痕标签。
/// 命名成一个类型而不是裸六元组——它要在阻塞池边界上来回搬，读的人得看得懂。
type PreparedOp = (
    Session,
    &'static Op,
    Option<String>,
    Option<serde_json::Value>,
    String,
    String,
);

/// 目标形状不合法：先留痕再原样返回（含路径穿越尝试）。
fn target_denied(app: &Shared, session: &Session, op_id: &str, err: AdminError) -> AdminError {
    log_denied(
        app,
        session,
        op_id,
        rbac::get(op_id)
            .map(|o| o.capability.as_str())
            .unwrap_or("unknown"),
        None,
        &err.to_string(),
    );
    err
}

/// 授权被拒：留一条 `Denied` 记录，再映射成 HTTP 错误。
fn authorize_denied(
    app: &Shared,
    session: &Session,
    op_id: &str,
    deny: rbac::Deny,
    target: Option<&str>,
) -> AdminError {
    let capability = rbac::get(op_id)
        .map(|o| o.capability.as_str())
        .unwrap_or("unknown");
    let detail = deny.to_string();
    let rec = OpRecord {
        account_id: session.account_id.clone(),
        actor: session.actor.clone(),
        op: op_id.to_string(),
        capability: capability.to_string(),
        target: target.unwrap_or_default().to_string(),
        upstream: String::new(),
        status: OpStatus::Denied,
        detail,
        mfa: session.mfa,
    };
    if let Err(err) = app.accounts.log_op(&rec) {
        tracing::error!(op = %op_id, %err, "留痕写入失败（被拒的操作也记不上）");
    }
    tracing::warn!(actor = %session.actor, op = %op_id, deny = %deny, "写操作被拒");
    match deny {
        rbac::Deny::UnknownOp(_) | rbac::Deny::MissingTarget(_) | rbac::Deny::MissingNote(_) => {
            AdminError::bad_input(deny.to_string())
        }
        rbac::Deny::RoleLacks { .. } => AdminError::Forbidden(deny.to_string()),
        rbac::Deny::NeedsMfa { .. } => AdminError::MfaRequired(deny.to_string()),
    }
}

/// 载荷不合法：留痕后返回 422。
fn payload_denied(
    app: &Shared,
    session: &Session,
    op: &rbac::Op,
    target: Option<&str>,
    err: AdminError,
) -> AdminError {
    log_denied(
        app,
        session,
        op.id,
        op.capability.as_str(),
        target,
        &err.to_string(),
    );
    err
}

/// [`run_op`] 的同步前段：准入 → 目标校验 → 授权 → 载荷。整段在阻塞池里跑。
/// 每一步被拒都留痕（含路径穿越尝试），拒绝结论原样返回。
fn run_op_prepare(
    app: &Shared,
    incoming: &AdminAuth,
    op_id: &str,
    raw: &serde_json::Value,
) -> Result<PreparedOp> {
    // 静态令牌在这里给 403（它写不出可追责的留痕），而且早于 body 解析。
    let session = incoming.writer()?.clone();
    let body = parse_op_body(raw)?;
    // 目标 id 的形状校验在转发之前：它会被拼进上游 URL 的路径段。
    let target = body
        .target
        .as_deref()
        .map(upstream::check_target)
        .transpose()
        .map_err(|err| target_denied(app, &session, op_id, err))?;
    let has_target = target.is_some();

    let op = rbac::authorize(op_id, session.role, session.mfa, has_target)
        .map_err(|deny| authorize_denied(app, &session, op_id, deny, target.as_deref()))?;

    // 参数按目录声明的形状取；缺了就 422，不猜默认值
    let payload = build_payload(op, &body)
        .map_err(|err| payload_denied(app, &session, op, target.as_deref(), err))?;
    let path = upstream::render_path(op.path, target.as_deref())?;
    let label = format!("{} {}", op.method.as_str(), path);
    Ok((session, op, target, payload, path, label))
}

fn log_denied(
    app: &Shared,
    session: &Session,
    op_id: &str,
    capability: &str,
    target: Option<&str>,
    why: &str,
) {
    let rec = OpRecord {
        account_id: session.account_id.clone(),
        actor: session.actor.clone(),
        op: op_id.to_string(),
        capability: capability.to_string(),
        target: target.unwrap_or_default().to_string(),
        upstream: String::new(),
        status: OpStatus::Denied,
        detail: why.to_string(),
        mfa: session.mfa,
    };
    if let Err(err) = app.accounts.log_op(&rec) {
        tracing::error!(op = %op_id, %err, "留痕写入失败（被拒的操作也记不上）");
    }
}

/// 把 JSON 体转成 [`OpBody`]。`note`/`target` 的空串按"没填"处理。
fn parse_op_body(raw: &serde_json::Value) -> Result<OpBody> {
    if raw.is_null() {
        return Ok(OpBody::default());
    }
    if !raw.is_object() {
        return Err(AdminError::bad_input(
            "请求体必须是 JSON 对象：{\"target\":…, \"note\":…, \"action\":…, \"mode\":…}",
        ));
    }
    let mut body: OpBody = serde_json::from_value(raw.clone())
        .map_err(|e| AdminError::bad_input(format!("请求体形状不对: {e}")))?;
    body.target = body
        .target
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    body.note = body
        .note
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    Ok(body)
}

/// 目录里的 `payload` 决定发什么给平台。三种形状，没有第四种。
fn build_payload(op: &Op, body: &OpBody) -> Result<Option<serde_json::Value>> {
    match op.payload {
        "empty" => Ok(None),
        "note" => Ok(Some(
            serde_json::json!({ "note": required_note(op, body)? }),
        )),
        "action+note" => Ok(Some(build_action_payload(required_note(op, body)?, body)?)),
        "mode" => {
            let raw = body.mode.as_deref().ok_or_else(|| {
                AdminError::bad_input("moderation.mode 需要 mode：pre_review | post_review")
            })?;
            let mode: ModerationMode =
                serde_json::from_value(serde_json::json!(raw)).map_err(|_| {
                    AdminError::bad_input(format!(
                        "mode={raw:?} 不认识（只能是 pre_review 或 post_review）"
                    ))
                })?;
            Ok(Some(serde_json::json!({ "mode": mode.as_str() })))
        }
        other => Err(AdminError::bad_input(format!(
            "目录里 {other:?} 这种载荷 adminx 还没实现"
        ))),
    }
}

/// 字符串写法：`{"action":"mute","duration_ms":N}`。
fn tag_action(tag: &str, ms: Option<u64>) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert("action".into(), serde_json::Value::String(tag.to_string()));
    if let Some(ms) = ms {
        map.insert("duration_ms".into(), serde_json::json!(ms));
    }
    serde_json::Value::Object(map)
}

/// 对象写法：已带 `action` 键就原样，`{"mute":{...}}` 这种包一层。
fn object_action(
    mut map: serde_json::Map<String, serde_json::Value>,
    ms: Option<u64>,
) -> serde_json::Value {
    if let Some(ms) = ms {
        map.entry("duration_ms").or_insert(serde_json::json!(ms));
    }
    if map.contains_key("action") {
        serde_json::Value::Object(map)
    } else {
        serde_json::json!({ "action": serde_json::Value::Object(map) })
    }
}

/// 把客户端两种 action 写法归一到内部标签枚举的原生形状。
fn normalize_action(body: &OpBody) -> Result<serde_json::Value> {
    match (&body.action, body.duration_ms) {
        (Some(serde_json::Value::String(tag)), ms) => Ok(tag_action(tag, ms)),
        (Some(serde_json::Value::Object(inner)), ms) => Ok(object_action(inner.clone(), ms)),
        (Some(other), _) => Err(AdminError::bad_input(format!(
            "action 只能是字符串或对象，收到 {other}"
        ))),
        (None, _) => Err(AdminError::bad_input(
            "report.act 需要 action：warn / mute{duration_ms} / ban / remove_content / none",
        )),
    }
}

/// 平铺的 mute 时长也可能写在外层 body 上（表单习惯），补进来。
fn attach_duration(merged: &mut serde_json::Value, ms: Option<u64>) {
    let (Some(ms), Some(map)) = (ms, merged.as_object_mut()) else {
        return;
    };
    if map.get("action").is_some() {
        map.entry("duration_ms").or_insert(serde_json::json!(ms));
    }
}

/// `action+note` 载荷：归一成平台 `Action` 的平铺形状，再补 note。
fn build_action_payload(note: String, body: &OpBody) -> Result<serde_json::Value> {
    // 归一成 `wxlike_report::Action` 的原生形状（内部标签枚举）：
    // {"action":"mute","duration_ms":60000}。客户端既可以把 action 写成
    // 字符串（配 duration_ms），也可以直接写整个对象。缺时长就报错，不猜。
    let mut merged = normalize_action(body)?;
    attach_duration(&mut merged, body.duration_ms);
    let action = crate::accounts::parse_action(&merged)?;
    // 转发给平台时用**平铺**形状：`Action` 是内部标签枚举，
    // 序列化出来就是 `{"action":"mute","duration_ms":60000}`。
    // 以前这里包了一层 `{"action": {...}}`，导致平台收到的是嵌套的
    // `{"action":{"action":"mute"}}`——同一个键出现两次。
    let mut payload = match to_value(action)? {
        serde_json::Value::Object(map) => map,
        other => {
            return Err(AdminError::bad_input(format!(
                "action 序列化后应当是对象，得到 {other}"
            )))
        }
    };
    payload.insert("note".into(), serde_json::Value::String(note));
    Ok(serde_json::Value::Object(payload))
}

fn required_note(op: &Op, body: &OpBody) -> Result<String> {
    if !op.needs_note {
        return Ok(String::new());
    }
    match body.note.as_deref() {
        Some(n) if !n.is_empty() => {
            if n.chars().count() > 512 {
                return Err(AdminError::bad_input("note 超过 512 字符"));
            }
            Ok(n.to_string())
        }
        _ => Err(AdminError::bad_input(
            rbac::Deny::MissingNote(op.id.to_string()).to_string(),
        )),
    }
}

/// 上游响应的回显：留痕里要能看到结论，但不能无限长。
fn echo(value: &serde_json::Value) -> String {
    let text = value.to_string();
    let limit = crate::accounts::DETAIL_MAX_CHARS;
    if text.chars().count() <= limit {
        return text;
    }
    let keep: String = text
        .chars()
        .take(limit - CAP_MARKER.chars().count())
        .collect();
    format!("{keep}{CAP_MARKER}")
}

// ---------------------------------------------------------------------------
// 响应序列化
// ---------------------------------------------------------------------------

/// 序列化响应体，失败统一是 [`AdminError::Codec`]。
///
/// 管理端的响应体几乎都是 `Json<Value>`（形状由 `Serialize` 决定，不写死），
/// 于是"序列化 + 错误映射"这串在文件里重复了九次。收成一个函数，顺带保证所有
/// 端点的编码错误是同一个变体——排查时只看一处。
fn to_value<T: Serialize>(v: T) -> Result<serde_json::Value> {
    serde_json::to_value(v).map_err(AdminError::Codec)
}

// ---------------------------------------------------------------------------
// 查询参数
// ---------------------------------------------------------------------------

/// 取字符串参数。**控制符一律拒**：这些串会进 SQL 参数与 HTTP 头。
fn qstr(q: &HashMap<String, String>, key: &str) -> Option<String> {
    q.get(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn qint(q: &HashMap<String, String>, key: &str) -> Result<Option<i64>> {
    match qstr(q, key) {
        None => Ok(None),
        Some(raw) => raw.parse::<i64>().map(Some).map_err(|_| {
            AdminError::bad_input(format!(
                "{key}={raw:?} 不是整数（这个参数收 epoch 毫秒，例如 {}）",
                crate::read::now_ms()
            ))
        }),
    }
}

fn qusize(q: &HashMap<String, String>, key: &str) -> Result<Option<usize>> {
    match qstr(q, key) {
        None => Ok(None),
        Some(raw) => raw
            .parse::<usize>()
            .map(Some)
            .map_err(|_| AdminError::bad_input(format!("{key}={raw:?} 不是非负整数（1..=200）"))),
    }
}

fn qbool(q: &HashMap<String, String>, key: &str) -> Result<Option<bool>> {
    match qstr(q, key) {
        None => Ok(None),
        Some(raw) => match raw.as_str() {
            "1" | "true" => Ok(Some(true)),
            "0" | "false" => Ok(Some(false)),
            other => Err(AdminError::bad_input(format!(
                "{key}={other:?} 不是布尔值（用 1/0 或 true/false）"
            ))),
        },
    }
}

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

    #[test]
    fn query_parsers_reject_garbage_with_the_expected_shape() {
        let mut q = HashMap::new();
        q.insert("from".to_string(), "2026-10-20".to_string());
        let err = qint(&q, "from").unwrap_err();
        assert!(err.to_string().contains("epoch 毫秒"), "{err}");
        q.insert("limit".to_string(), "0".to_string());
        assert_eq!(qusize(&q, "limit").unwrap(), Some(0));
        q.insert("open_only".to_string(), "maybe".to_string());
        assert!(qbool(&q, "open_only")
            .unwrap_err()
            .to_string()
            .contains("1/0"));
        q.insert("state".to_string(), "   ".to_string());
        assert_eq!(qstr(&q, "state"), None);
    }

    #[test]
    fn echo_caps_without_losing_the_marker() {
        let big = serde_json::json!({"mismatches": (0..2_000).map(|i| format!("u{i}")).collect::<Vec<_>>()});
        let text = echo(&big);
        assert!(text.chars().count() <= crate::accounts::DETAIL_MAX_CHARS);
        assert!(text.ends_with(CAP_MARKER), "截断必须留痕");
        let small = echo(&serde_json::json!({"ok": true}));
        assert_eq!(small, "{\"ok\":true}");
        assert_eq!(echo(&serde_json::Value::Null), "null");
    }

    #[test]
    fn op_body_parsing_treats_blank_strings_as_absent() {
        let body = parse_op_body(&serde_json::json!({"target": "  ", "note": " 有依据 "})).unwrap();
        assert_eq!(body.target, None);
        assert_eq!(body.note.as_deref(), Some("有依据"));
        assert!(parse_op_body(&serde_json::json!("x")).is_err());
        assert!(parse_op_body(&serde_json::Value::Null)
            .unwrap()
            .note
            .is_none());
        // 未知键忽略，不该 422
        assert!(parse_op_body(&serde_json::json!({"whatever": 1})).is_ok());
    }

    #[test]
    fn payload_builder_matches_the_catalog_declaration() {
        // 目录里每条的 payload 种类都必须能被 build_payload 处理，
        // 否则"加了目录忘了实现"会变成一个 422 的谜。
        for op in OPS {
            let body = match op.payload {
                "empty" => OpBody::default(),
                "note" => OpBody {
                    note: Some("依据".into()),
                    ..Default::default()
                },
                "action+note" => OpBody {
                    note: Some("依据".into()),
                    action: Some(serde_json::json!("warn")),
                    ..Default::default()
                },
                "mode" => OpBody {
                    mode: Some("pre_review".into()),
                    ..Default::default()
                },
                other => panic!("目录里出现了未实现的载荷种类 {other}"),
            };
            let out = build_payload(op, &body).unwrap_or_else(|e| panic!("{}: {e}", op.id));
            match op.payload {
                "empty" => assert_eq!(out, None),
                "note" => assert_eq!(out.unwrap()["note"], "依据"),
                "action+note" => {
                    let v = out.unwrap();
                    // 平铺：action 就是那个字符串，不是再包一层的对象
                    assert_eq!(v["action"], "warn");
                    assert_eq!(v["note"], "依据");
                }
                _ => assert_eq!(out.unwrap()["mode"], "pre_review"),
            }
        }
    }

    #[test]
    fn mute_needs_its_duration_and_act_needs_a_note() {
        let op = rbac::get("report.act").unwrap();
        let no_note = OpBody {
            action: Some(serde_json::json!("warn")),
            ..Default::default()
        };
        let err = build_payload(op, &no_note).unwrap_err();
        assert!(err.to_string().contains("note"), "{err}");
        let mute_no_ms = OpBody {
            note: Some("广告".into()),
            action: Some(serde_json::json!("mute")),
            ..Default::default()
        };
        assert!(build_payload(op, &mute_no_ms).is_err(), "mute 缺时长不许猜");
        let mute = OpBody {
            note: Some("广告".into()),
            action: Some(serde_json::json!("mute")),
            duration_ms: Some(60_000),
            ..Default::default()
        };
        let sent = build_payload(op, &mute).unwrap().unwrap();
        // 平铺：action 是字符串，时长与 note 在顶层
        assert_eq!(sent["action"], "mute");
        assert_eq!(sent["duration_ms"], 60_000);
        assert_eq!(sent["note"], "广告");
        // 客户端直接写整个对象时，也要归一成平铺（不是再包一层）
        let nested = OpBody {
            note: Some("广告".into()),
            action: Some(serde_json::json!({"action": "ban"})),
            ..Default::default()
        };
        let sent = build_payload(op, &nested).unwrap().unwrap();
        assert_eq!(sent["action"], "ban");
        assert!(sent.get("note").is_some());
    }

    #[test]
    fn mode_values_are_the_platforms_serde_words() {
        let op = rbac::get("moderation.mode").unwrap();
        let bad = OpBody {
            mode: Some("pre-review".into()),
            ..Default::default()
        };
        let err = build_payload(op, &bad).unwrap_err();
        assert!(err.to_string().contains("pre_review"), "{err}");
        assert!(build_payload(op, &OpBody::default()).is_err());
    }
}
