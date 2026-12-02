//! G14 的 HTTP 面：把六个子域装进 adminx 同一进程、同一套会话与准入。
//!
//! 单独一个模块而不是往 `http.rs` 里加二十个 handler：老文件承载 D1/D2/D3 的
//! 契约（读面 + 老操作目录），G14 是新的一层。混在一起改，评审看不出哪行属于谁。
//!
//! 统一约定：
//!
//! * 路由前缀 `/api/g14/`，与老接口不冲突。
//! * **读**允许静态运营令牌或后台会话；**写**必须后台会话（可追责），且过
//!   [`crate::auth`] 的资源矩阵 + 限流；敏感动作还要步进验证。
//! * 每个响应带 `trace`，与审计里那一行对得上号。
//! * **凭据先于请求体**（#245）：路由层的 `auth::gate` 包在整个 adminx router 外面，
//!   所以未认证的请求不会先被 `ApiJson` 解析、也就拿不到 422 里的字段名。
//!   本卡全部路由另外用 `auth::AdminAuth` 提取器直接拿到身份结论——不再有
//!   哪个 handler 自己从 `HeaderMap` 里刨凭据。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::accounts::Session;
use crate::audit::{AuditLog, Filter as AuditFilter};
use crate::auth::{self, Action, Audience, Resource, StepUp};
use crate::commerce::{
    CommerceService, HttpMoneyPort, JournalLine, MerchantScope, MoneyPort, OrderFilter,
};
use crate::error::{AdminError, Result};
use crate::http::App;
use crate::identity::{
    CaseFilter, CaseState, Confirmer, DangerRequest, HttpPort, IdentityService, NewCase,
    PlatformPort,
};
use crate::jobs::{
    health_summary, JobFilter, JobService, JobState, PrivacyKind, PrivacyService, RateLimiter,
};
use crate::offload::offload;
use crate::privacy_port::{HttpPrivacyPort, SharedPrivacyPort};
use crate::publishing::{
    ContentPort, Decision, HttpContentPort, ItemState, PublishingService, QueueFilter,
};
use crate::rbac::Role;
use crate::store::Store;
use crate::upstream::{self, Upstream};
use wxlike_platform::extract::ApiJson;

/// G14 的全部运行时依赖。装配一次，路由之间共享。
#[derive(Clone)]
pub struct G14 {
    pub audit: AuditLog,
    pub stepup: StepUp,
    pub identity: IdentityService,
    pub publishing: PublishingService,
    pub commerce: CommerceService,
    pub jobs: JobService,
    pub privacy: PrivacyService,
    pub limiter: Arc<RateLimiter>,
}

impl G14 {
    /// 生产装配：三个端口全部走 HTTP 转发（域侧在平台进程里）。
    pub fn with_http(store: Store, upstream: Upstream) -> Self {
        Self {
            audit: AuditLog::new(store.clone()),
            stepup: StepUp::new(store.clone()),
            identity: IdentityService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                Arc::new(HttpPort::new(upstream.clone())),
                StepUp::new(store.clone()),
            ),
            publishing: PublishingService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                Arc::new(HttpContentPort::new(upstream.clone())),
                StepUp::new(store.clone()),
            ),
            commerce: CommerceService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                Arc::new(HttpMoneyPort::new(upstream.clone())),
                StepUp::new(store.clone()),
            ),
            jobs: JobService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                Arc::new(HttpPort::new(upstream.clone())),
            ),
            privacy: PrivacyService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                StepUp::new(store),
                Arc::new(HttpPrivacyPort::new(upstream)),
            ),
            limiter: Arc::new(RateLimiter::new(60, 2.0)),
        }
    }

    /// 测试/联调装配：端口由调用方给（[`crate::identity::FixturePort`] 等）。
    pub fn with_ports(
        store: Store,
        identity: Arc<dyn PlatformPort>,
        content: Arc<dyn ContentPort>,
        money: Arc<dyn MoneyPort>,
        privacy: SharedPrivacyPort,
    ) -> Self {
        Self {
            audit: AuditLog::new(store.clone()),
            stepup: StepUp::new(store.clone()),
            identity: IdentityService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                identity.clone(),
                StepUp::new(store.clone()),
            )
            .with_confirmer(Confirmer::new()),
            publishing: PublishingService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                content,
                StepUp::new(store.clone()),
            ),
            commerce: CommerceService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                money,
                StepUp::new(store.clone()),
            ),
            jobs: JobService::new(store.clone(), AuditLog::new(store.clone()), identity),
            privacy: PrivacyService::new(
                store.clone(),
                AuditLog::new(store.clone()),
                StepUp::new(store),
                privacy,
            ),
            limiter: Arc::new(RateLimiter::new(ADMIN_RATE_CAPACITY, ADMIN_RATE_PER_SECOND)),
        }
    }

    pub fn store_audit(&self) -> &AuditLog {
        &self.audit
    }
}

const ADMIN_RATE_CAPACITY: u32 = 600;
const ADMIN_RATE_PER_SECOND: f64 = 600.0;

type Shared = Arc<App>;

/// 路由。挂到 [`App::router`]。
pub fn router() -> Router<Shared> {
    Router::new()
        .merge(base_routes())
        .merge(identity_routes())
        .merge(publishing_routes())
        .merge(commerce_routes())
        .merge(jobs_privacy_routes())
}

/// 授权矩阵、step-up、审计与看板。
fn base_routes() -> Router<Shared> {
    Router::new()
        .route("/api/g14/auth/matrix", get(matrix))
        .route(
            "/api/g14/session/stepup",
            post(stepup_verify).get(stepup_state),
        )
        .route("/api/g14/audit", get(audit_query))
        .route("/api/g14/audit/verify", get(audit_verify))
        .route("/api/g14/health/summary", get(health))
}

/// G02/G03 身份治理面。
fn identity_routes() -> Router<Shared> {
    Router::new()
        .route("/api/g14/identity/cases", get(list_cases).post(create_case))
        .route("/api/g14/identity/cases/{id}", get(get_case))
        .route(
            "/api/g14/identity/cases/{id}/transition",
            post(transition_case),
        )
        .route("/api/g14/identity/users/{id}/suspend", post(suspend_user))
        .route(
            "/api/g14/identity/users/{id}/unsuspend",
            post(unsuspend_user),
        )
        .route("/api/g14/identity/devices/{id}/revoke", post(revoke_device))
        .route("/api/g14/identity/groups/{id}/govern", post(govern_group))
        .route("/api/g14/identity/batch", post(batch_suspend))
}

/// G14-03 内容、小程序与服务发布。
fn publishing_routes() -> Router<Shared> {
    Router::new()
        .route("/api/g14/publishing/rules", get(publish_rules))
        .route("/api/g14/publishing/queue", get(publish_queue))
        .route("/api/g14/publishing/submissions", post(submit_review))
        .route("/api/g14/publishing/items/{id}/decide", post(decide_item))
        .route(
            "/api/g14/publishing/mini/{app}/releases",
            get(list_releases).post(create_release),
        )
        .route(
            "/api/g14/publishing/mini/releases/{id}/sign",
            post(sign_release),
        )
        .route(
            "/api/g14/publishing/mini/releases/{id}/publish",
            post(publish_release),
        )
        .route(
            "/api/g14/publishing/mini/releases/{id}/revoke",
            post(revoke_release),
        )
        .route(
            "/api/g14/publishing/mini/releases/{id}/reconcile",
            post(reconcile_release),
        )
        .route("/api/g14/publishing/services", get(list_services))
        .route("/api/g14/publishing/services/{id}", put(upsert_service))
}

/// 商务：商家、订单、退款、对账、日记账。
fn commerce_routes() -> Router<Shared> {
    Router::new()
        .route("/api/g14/commerce/merchants", get(list_merchants))
        .route("/api/g14/commerce/orders", get(list_orders))
        .route("/api/g14/commerce/orders/export.csv", get(export_orders))
        .route(
            "/api/g14/commerce/orders/{id}/refunds",
            post(request_refund),
        )
        .route("/api/g14/commerce/refunds", get(list_refunds))
        .route(
            "/api/g14/commerce/refunds/{id}/approve",
            post(approve_refund),
        )
        .route("/api/g14/commerce/recon", get(list_recon))
        .route("/api/g14/commerce/recon/{id}/resolve", post(resolve_recon))
        .route(
            "/api/g14/commerce/journal",
            get(list_journal).post(post_journal),
        )
}

/// 作业与隐私请求。
fn jobs_privacy_routes() -> Router<Shared> {
    Router::new()
        .route("/api/g14/jobs", get(list_jobs))
        .route("/api/g14/jobs/{id}/retry", post(retry_job))
        .route("/api/g14/jobs/{id}/cancel", post(cancel_job))
        .route(
            "/api/g14/privacy/requests",
            get(list_privacy).post(request_privacy),
        )
        .route(
            "/api/g14/privacy/requests/{id}/fulfill",
            post(fulfill_privacy),
        )
        .route(
            "/api/g14/privacy/requests/{id}/refresh",
            post(refresh_privacy),
        )
        .route(
            "/api/g14/privacy/requests/{id}/download",
            get(download_privacy),
        )
}

// ---------------------------------------------------------------------------
// 准入
// ---------------------------------------------------------------------------

/// 一个请求的凭据解析结果。
struct Caller {
    session: Session,
}

/// 追踪 id 用 `Arc<str>`：handler 把准入/域调用整段搬进 blocking 池（ADR-28）时，
/// 闭包要拿走一份 trace，响应里还要回显同一份——clone 的是指针，不是字符串。
fn new_trace() -> Arc<str> {
    Arc::from(format!("g14_{}", wxlike_platform::random_hex(8)))
}

// ---------------------------------------------------------------------------
// 认证（一处实现，一种接法）
// ---------------------------------------------------------------------------
//
// [`auth::from_parts`] 是唯一的凭据→身份判定，两条路共用：
//
// * 路由层的 `auth::gate`：跑在**任何 body 解析之前**（#245 的顺序契约由它保证）；
// * handler 参数上的 `auth::AdminAuth`：本卡全部路由都用这种。结论由门那里
//   复用（见 `from_parts` 开头的 extensions 检查），不重复查会话表。
//
// 以前还有一条"老接法"：handler 收 `HeaderMap`、自己调 `admit()`。整条删掉，
// 因为它有三个问题：
//
// 1. `auth::authenticate` 是**同步**的，会碰 SQLite——它跑在 async 上下文里，
//    违反 ADR-28（会碰库的那一段必须整段进阻塞池）；
// 2. 门已经查过一次会话表，它再查一次，纯多一次锁竞争；
// 3. "凭据先于请求体"在它那里靠 handler 自己把准入写在体第一行——而 axum
//    的参数提取发生在 handler 体之前，那一行其实跑在 `ApiJson` 之后，
//    等于没有（#245 就是这么被发现的）。
//
// 提取器按参数顺序执行，所以 `incoming: auth::AdminAuth` 必须写在任何
// `ApiJson` 之前——本卡所有 handler 都已经是这个顺序。

/// 读面的角色：静态令牌按 `viewer` 的读面处理——能看运营面板，
/// 但看不到隐私请求这类逐人数据。
fn read_via(incoming: &auth::AdminAuth, resource: Resource) -> Result<Role> {
    match &incoming.session {
        None => Ok(Role::Viewer),
        Some(session) => {
            auth::require(session.role, resource, Action::Read)?;
            Ok(session.role)
        }
    }
}

/// 留痕用的 `(actor, role)`。静态令牌给 [`auth::OPERATOR_ACTOR`]，不留空串。
fn actor_role(incoming: &auth::AdminAuth) -> (String, Role) {
    (incoming.actor().to_string(), incoming.role())
}

/// 写：必须是后台会话 + 角色矩阵 + 限流。`incoming` 已经认证过。
fn write_via(
    app: &Shared,
    incoming: &auth::AdminAuth,
    resource: Resource,
    action: Action,
    trace: &str,
) -> Result<Caller> {
    let session = match incoming.writer() {
        Ok(session) => session.clone(),
        Err(err) => {
            // 静态令牌试着写也是越权尝试：同样要留痕，否则"运维令牌被人捡到
            // 后试过哪些动作"这条线索根本不存在。
            let actor = incoming.actor();
            let role = incoming.audience.as_str();
            return Err(denial(app, actor, role, resource, action, trace, err));
        }
    };
    let caller = Caller { session };
    app.g14().limiter.check(&caller.session.actor)?;
    // H-08：G14 的所有写入口统一要求本次登录真的验过动态码。旧 /api/op
    // 路径早已把 session.mfa 传进 rbac，新路径以前漏了这一步。
    if !caller.session.mfa {
        let err = AdminError::MfaRequired(
            "G14 写操作需要 MFA 会话：请重新登录并完成动态码验证（POST /api/login）".into(),
        );
        return Err(denial(
            app,
            &caller.session.actor,
            caller.session.role.as_str(),
            resource,
            action,
            trace,
            err,
        ));
    }
    if let Err(err) = auth::require(caller.session.role, resource, action) {
        return Err(denial(
            app,
            &caller.session.actor,
            caller.session.role.as_str(),
            resource,
            action,
            trace,
            err,
        ));
    }
    // H-08：角色够 ≠ 可以写。上面已经确认 mfa，无需要求第二次。
    Ok(caller)
}

/// 记录越权尝试并原样返回错误，避免每个分支重复展开。
fn denial(
    app: &Shared,
    actor: &str,
    role: &str,
    resource: Resource,
    action: Action,
    trace: &str,
    err: AdminError,
) -> AdminError {
    record_denial(app, actor, role, resource, action, trace, &err);
    err
}

/// 越权尝试落一条 `Denied` 审计。
///
/// 写失败**不改变准入结论**（该 403 还是 403），但绝不静默：
/// [`crate::audit::AuditLog::append_denied`] 会计数，
/// `/api/g14/audit/verify` 的 `append_failures` 能看到掉了几条。
fn record_denial(
    app: &Shared,
    actor: &str,
    role: &str,
    resource: Resource,
    action: Action,
    trace: &str,
    err: &AdminError,
) {
    app.g14().audit.append_denied(
        crate::audit::Draft::new(actor, role, "g14.denied", resource.as_str(), "")
            .reason("权限不足")
            .trace(trace)
            .outcome(crate::audit::Outcome::Denied)
            .detail(serde_json::json!({
                "action": action.as_str(),
                "error": err.to_string(),
            })),
    );
}

/// 只校验"是后台会话"：步进验证管的是会话本身，不针对某个资源。
/// 用资源矩阵去卡它会让"publisher 想签包先要 audit 读权限"这种荒唐事发生。
fn session_via(app: &Shared, incoming: &auth::AdminAuth) -> Result<Caller> {
    if incoming.audience == Audience::Operator {
        return Err(AdminError::Forbidden(
            "静态令牌不能开步进验证窗口：用登录后的会话".into(),
        ));
    }
    let session = incoming.session.clone().ok_or(AdminError::SessionExpired)?;
    app.g14().limiter.check(&session.actor)?;
    Ok(Caller { session })
}

// --- 判定薄壳：身份结论由提取器给，这里只做"角色够不够" ---
//
// `trace` 只用于越权留痕（`record_denial`），不是认证参数。

fn write_caller(
    app: &Shared,
    incoming: &auth::AdminAuth,
    resource: Resource,
    action: Action,
    trace: &str,
) -> Result<Caller> {
    write_via(app, incoming, resource, action, trace)
}

/// 读也要角色够（`viewer` 能看的面里没有 `privacy`）。
///
/// **被拒的读同样留痕**：写路径早就调 [`record_denial`]，读路径以前只
/// `let _ = trace;` 把追踪 id 丢掉——于是"谁试过看哪些面"这条线索根本不存在，
/// 而越权探测恰恰多半是读。这里 actor / role / trace 全都拿得到，没有借口。
fn read_role(
    app: &Shared,
    incoming: &auth::AdminAuth,
    resource: Resource,
    trace: &str,
) -> Result<Role> {
    read_via(incoming, resource).inspect_err(|err| {
        let (actor, role) = actor_role(incoming);
        record_denial(
            app,
            &actor,
            role.as_str(),
            resource,
            Action::Read,
            trace,
            err,
        );
    })
}

/// 只需要"是后台会话 + 拿 actor/role"的面（读侧的作用域由调用点自己判）。
///
/// 这里没有任何授权判定，也就没有该留痕的拒绝，所以既不要 `trace` 也不要
/// `app`——以前那版把 `trace` 收下再 `let _ = trace;` 丢掉，只会让人以为
/// 拒绝已经进了审计。
fn actor_of(incoming: &auth::AdminAuth) -> (String, Role) {
    actor_role(incoming)
}

// ---------------------------------------------------------------------------
// 身份与审计（本卡的路由：凭据由提取器给，handler 不再自己刨 header）
// ---------------------------------------------------------------------------

async fn matrix(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let ttl = offload(move || {
        read_via(&incoming, Resource::Audit)?;
        Ok(app.g14().stepup.ttl_ms())
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "grants": auth::grants(),
        "roles": Role::NAMES,
        "step_up_ttl_ms": ttl,
    })))
}

#[derive(Deserialize)]
struct StepUpBody {
    code: String,
}

/// 步进验证。这条路由的 body 里有**动态码**，所以顺序尤其重要：
/// 提取器先跑，未认证的请求只会拿到 401/403，不会拿到
/// `missing field \`code\``（那等于告诉外人"这里的字段叫 code"）。
async fn stepup_verify(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<StepUpBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let state = offload(move || {
        let caller = session_via(&app, &incoming)?;
        app.g14()
            .stepup
            .verify(app.accounts(), &caller.session.actor, &body.code)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "stepup": state}),
    ))
}

async fn stepup_state(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let state = offload(move || {
        let caller = session_via(&app, &incoming)?;
        app.g14().stepup.state(&caller.session.actor)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "stepup": state}),
    ))
}

async fn audit_query(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let page = offload(move || {
        read_via(&incoming, Resource::Audit)?;
        let filter = AuditFilter {
            actor: qstr(&q, "actor"),
            action: qstr(&q, "action"),
            object_kind: qstr(&q, "object_kind"),
            object_id: qstr(&q, "object_id"),
            outcome: qstr(&q, "outcome").and_then(|v| match v.as_str() {
                "ok" => Some(crate::audit::Outcome::Ok),
                "denied" => Some(crate::audit::Outcome::Denied),
                "failed" => Some(crate::audit::Outcome::Failed),
                _ => None,
            }),
            from: qint(&q, "from"),
            to: qint(&q, "to"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().audit.query(&filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}

async fn audit_verify(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let report = offload(move || {
        read_via(&incoming, Resource::Audit)?;
        app.g14().audit.verify()
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "chain": report}),
    ))
}

async fn health(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let summary = offload(move || {
        read_role(&app, &incoming, Resource::Health, &t)?;
        health_summary(app.store(), app.g14().store_audit(), app.uptime_ms())
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "health": summary}),
    ))
}

// ---------------------------------------------------------------------------
// 身份
// ---------------------------------------------------------------------------

async fn list_cases(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        read_role(&app, &incoming, Resource::Case, &t)?;
        let filter = CaseFilter {
            state: qstr(&q, "state").and_then(|v| CaseState::parse(&v)),
            kind: qstr(&q, "kind"),
            subject_id: qstr(&q, "subject_id"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().identity.cases(&filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}

#[derive(Deserialize)]
struct NewCaseBody {
    kind: String,
    subject_kind: String,
    subject_id: String,
    #[serde(default)]
    reporter: String,
    reason: String,
    #[serde(default)]
    appeal_of: Option<String>,
}

async fn create_case(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<NewCaseBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let case = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Case, Action::Write, &t)?;
        app.g14().identity.create_case(
            &caller.session.actor,
            caller.session.role,
            &t,
            NewCase {
                kind: body.kind,
                subject_kind: body.subject_kind,
                subject_id: body.subject_id,
                reporter: body.reporter,
                reason: body.reason,
                appeal_of: body.appeal_of,
            },
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "case": case}),
    ))
}

async fn get_case(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let case = offload(move || {
        read_role(&app, &incoming, Resource::Case, &t)?;
        app.g14().identity.case(&id)?.ok_or(AdminError::NotFound)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "case": case}),
    ))
}

#[derive(Deserialize)]
struct TransitionBody {
    state: String,
    reason: String,
    #[serde(default)]
    assignee: Option<String>,
}

async fn transition_case(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<TransitionBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let case = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Case, Action::Write, &t)?;
        let next = CaseState::parse(&body.state).ok_or_else(|| {
            AdminError::bad_input("state 只能是 open/triaged/actioned/rejected/closed")
        })?;
        app.g14().identity.transition(
            &caller.session.actor,
            caller.session.role,
            &t,
            &id,
            next,
            &body.reason,
            body.assignee.as_deref(),
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "case": case}),
    ))
}

#[derive(Deserialize)]
struct DangerBody {
    reason: String,
    #[serde(default)]
    until_ms: Option<i64>,
    #[serde(default)]
    confirm: Option<String>,
    #[serde(default)]
    action: Option<String>,
}

fn danger_request(
    app: &Shared,
    incoming: &auth::AdminAuth,
    id: &str,
    body: DangerBody,
    trace: &str,
) -> Result<DangerRequest> {
    let caller = write_caller(
        app,
        incoming,
        Resource::Identity,
        Action::Destructive,
        trace,
    )?;
    Ok(DangerRequest {
        actor: caller.session.actor,
        role: caller.session.role,
        trace: trace.to_string(),
        target: id.to_string(),
        reason: body.reason,
        until_ms: body.until_ms,
        confirm: body.confirm,
    })
}

async fn suspend_user(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DangerBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let svc = app.g14().identity.clone();
    let t = trace.clone();
    let req = offload(move || danger_request(&app, &incoming, &id, body, &t)).await?;
    let out = svc.suspend(req).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "result": out}),
    ))
}

async fn unsuspend_user(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DangerBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let svc = app.g14().identity.clone();
    let t = trace.clone();
    let req = offload(move || danger_request(&app, &incoming, &id, body, &t)).await?;
    let out = svc.unsuspend(req).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "result": out}),
    ))
}

async fn revoke_device(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DangerBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let svc = app.g14().identity.clone();
    let t = trace.clone();
    let req = offload(move || danger_request(&app, &incoming, &id, body, &t)).await?;
    let out = svc.revoke_device(req).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "result": out}),
    ))
}

async fn govern_group(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DangerBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let verb = body.action.clone().unwrap_or_default();
    if !["freeze", "unfreeze", "transfer", "dissolve"].contains(&verb.as_str()) {
        return Err(AdminError::bad_input(
            "action 只能是 freeze/unfreeze/transfer/dissolve",
        ));
    }
    let svc = app.g14().identity.clone();
    let t = trace.clone();
    let req = offload(move || danger_request(&app, &incoming, &id, body, &t)).await?;
    let out = svc.govern_group(req, &verb).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "result": out}),
    ))
}

#[derive(Deserialize)]
struct BatchBody {
    reason: String,
    targets: Vec<String>,
    #[serde(default)]
    confirm: Option<String>,
}

async fn batch_suspend(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<BatchBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let (actor, role, prep) = prepare_batch(
        app.clone(),
        incoming,
        body.reason.clone(),
        body.targets,
        body.confirm,
        trace.clone(),
    )
    .await?;
    let (targets, _target_hash) = match prep {
        crate::identity::BatchPrep::Preview(preview) => {
            return Ok(Json(
                serde_json::json!({"trace": trace.as_ref(), "result": preview}),
            ));
        }
        crate::identity::BatchPrep::Execute {
            targets,
            target_hash,
        } => (targets, target_hash),
    };
    let job = app
        .g14()
        .jobs
        .run_batch(&actor, role, &trace, &body.reason, &targets)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "job": job}),
    ))
}

async fn prepare_batch(
    app: Shared,
    incoming: auth::AdminAuth,
    reason: String,
    targets: Vec<String>,
    confirm: Option<String>,
    trace: Arc<str>,
) -> Result<(String, Role, crate::identity::BatchPrep)> {
    let gate_app = app.clone();
    let gate_trace = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(
            &gate_app,
            &incoming,
            Resource::Identity,
            Action::Destructive,
            &gate_trace,
        )?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;

    let svc = app.g14().identity.clone();
    let actor_for_prep = actor.clone();
    match offload(move || {
        svc.batch_prepare(&actor_for_prep, role, &reason, &targets, confirm.as_deref())
    })
    .await
    {
        Ok(prep) => Ok((actor, role, prep)),
        Err(err) => {
            record_denial(
                &app,
                &actor,
                role.as_str(),
                Resource::Identity,
                Action::Destructive,
                &trace,
                &err,
            );
            Err(err)
        }
    }
}

// ---------------------------------------------------------------------------
// 发布
// ---------------------------------------------------------------------------

async fn publish_rules(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    offload(move || read_role(&app, &incoming, Resource::Content, &t).map(|_| ())).await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "rules": crate::publishing::rules(),
    })))
}

async fn publish_queue(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        read_role(&app, &incoming, Resource::Content, &t)?;
        let filter = QueueFilter {
            kind: qstr(&q, "kind"),
            state: qstr(&q, "state").and_then(|v| ItemState::parse(&v)),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().publishing.queue(&filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}

#[derive(Deserialize)]
struct SubmissionBody {
    kind: String,
    subject_id: String,
    version: String,
    /// 无 `submitted_by`：归因只取会话里的 actor。客户端多塞这个字段会被
    /// serde 忽略，不能借此改写"谁提交的"（M-11）。
    idem: String,
}

async fn submit_review(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<SubmissionBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let item = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Content, Action::Write, &t)?;
        app.g14().publishing.submit(
            &caller.session.actor,
            caller.session.role,
            &t,
            crate::publishing::Submission {
                kind: body.kind,
                subject_id: body.subject_id,
                version: body.version,
                idem: body.idem,
            },
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "item": item}),
    ))
}

#[derive(Deserialize)]
struct DecideBody {
    decision: String,
    reason: String,
}

async fn decide_item(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<DecideBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let publishing = app.g14().publishing.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Content, Action::Write, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let decision = Decision::parse(&body.decision)
        .ok_or_else(|| AdminError::bad_input("decision 只能是 approve/reject/take_down/restore"))?;
    let item = publishing
        .decide(&actor, role, &trace, &id, decision, &body.reason)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "item": item}),
    ))
}

async fn list_releases(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(app_id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let releases = offload(move || {
        read_role(&app, &incoming, Resource::MiniApp, &t)?;
        app.g14().publishing.releases(Some(&app_id))
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "releases": releases}),
    ))
}

#[derive(Deserialize)]
struct ReleaseBody {
    version: String,
    idem: String,
}

async fn create_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(app_id): Path<String>,
    ApiJson(body): ApiJson<ReleaseBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let release = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t)?;
        app.g14().publishing.create_release(
            &caller.session.actor,
            caller.session.role,
            &t,
            &app_id,
            &body.version,
            &body.idem,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

async fn sign_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let publishing = app.g14().publishing.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::SignPackage, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let release = publishing.sign(&actor, role, &trace, &id).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

async fn publish_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let publishing = app.g14().publishing.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let release = publishing.publish(&actor, role, &trace, &id).await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

#[derive(Deserialize)]
struct ReasonBody {
    #[serde(default)]
    reason: String,
}

async fn revoke_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ReasonBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let publishing = app.g14().publishing.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Destructive, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let release = publishing
        .revoke(&actor, role, &trace, &id, &body.reason)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

async fn reconcile_release(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let release = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::MiniApp, Action::Write, &t)?;
        app.g14()
            .publishing
            .reconcile_release(&caller.session.actor, caller.session.role, &t, &id)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "release": release}),
    ))
}

async fn list_services(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let services = offload(move || {
        read_role(&app, &incoming, Resource::Service, &t)?;
        app.g14().publishing.services()
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "services": services,
    })))
}

async fn upsert_service(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<crate::publishing::ServicePatch>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let cfg = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Service, Action::Write, &t)?;
        app.g14().publishing.upsert_service(
            &caller.session.actor,
            caller.session.role,
            &t,
            &id,
            body,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "service": cfg}),
    ))
}

// ---------------------------------------------------------------------------
// 商务
// ---------------------------------------------------------------------------

/// 商户视野。默认全量；`?as_merchant=<id>` 只有超管能用，用来复现"商户只看自己"。
fn scope_of(q: &std::collections::HashMap<String, String>, role: Role) -> Result<MerchantScope> {
    let Some(id) = qstr(q, "as_merchant") else {
        return Ok(MerchantScope::All);
    };
    if role != Role::Superadmin {
        return Err(AdminError::Forbidden(
            "as_merchant 只有 superadmin 能用（商户自助账号走独立的 scope 绑定）".into(),
        ));
    }
    upstream::check_target(&id)?;
    Ok(MerchantScope::Only(id))
}

async fn list_merchants(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let merchants = offload(move || {
        read_role(&app, &incoming, Resource::Merchant, &t)?;
        app.g14().commerce.merchants()
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "merchants": merchants,
    })))
}

async fn list_orders(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        let role = read_role(&app, &incoming, Resource::Order, &t)?;
        let scope = scope_of(&q, role)?;
        let filter = OrderFilter {
            merchant_id: qstr(&q, "merchant_id"),
            state: qstr(&q, "state"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().commerce.orders(&scope, &filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}

async fn export_orders(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Response> {
    let trace = new_trace();
    let t = trace.clone();
    let csv = offload(move || {
        let (actor, role) = actor_of(&incoming);
        let scope = scope_of(&q, role)?;
        let filter = OrderFilter {
            merchant_id: qstr(&q, "merchant_id"),
            state: qstr(&q, "state"),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14()
            .commerce
            .export_orders(&actor, role, &t, &scope, &filter)
    })
    .await?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8")],
        csv,
    )
        .into_response())
}

#[derive(Deserialize)]
struct RefundBody {
    amount_cents: i64,
    reason: String,
    idem: String,
}

async fn request_refund(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<RefundBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let refund = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Order, Action::Write, &t)?;
        app.g14().commerce.request_refund(
            &caller.session.actor,
            caller.session.role,
            &t,
            &MerchantScope::All,
            &id,
            body.amount_cents,
            &body.reason,
            &body.idem,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "refund": refund}),
    ))
}

async fn list_refunds(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let refunds = offload(move || {
        read_role(&app, &incoming, Resource::Order, &t)?;
        app.g14().commerce.refunds()
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "refunds": refunds,
    })))
}

#[derive(Deserialize)]
struct ApproveBody {
    note: String,
}

async fn approve_refund(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ApproveBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let commerce = app.g14().commerce.clone();
    let t = trace.clone();
    let (actor, role) = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Order, Action::ApproveMoney, &t)?;
        Ok((caller.session.actor, caller.session.role))
    })
    .await?;
    let refund = commerce
        .approve_refund(&actor, role, &trace, &id, &body.note)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "refund": refund}),
    ))
}

async fn list_recon(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let diffs = offload(move || {
        read_role(&app, &incoming, Resource::Recon, &t)?;
        let batch = qstr(&q, "batch");
        app.g14().commerce.diffs(batch.as_deref())
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "diffs": diffs,
    })))
}

#[derive(Deserialize)]
struct ResolveBody {
    decision: String,
    note: String,
}

async fn resolve_recon(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ResolveBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let diff = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Recon, Action::ApproveMoney, &t)?;
        app.g14().commerce.resolve_diff(
            &caller.session.actor,
            caller.session.role,
            &t,
            &id,
            &body.decision,
            &body.note,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "diff": diff}),
    ))
}

async fn list_journal(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let entries = offload(move || {
        read_role(&app, &incoming, Resource::Journal, &t)?;
        app.g14().commerce.journal()
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "entries": entries,
    })))
}

#[derive(Deserialize)]
struct JournalBody {
    entry_no: String,
    memo: String,
    source: String,
    lines: Vec<JournalLine>,
}

async fn post_journal(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<JournalBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let entries = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Journal, Action::ApproveMoney, &t)?;
        app.g14().commerce.post_journal(
            &caller.session.actor,
            caller.session.role,
            &t,
            &body.entry_no,
            &body.memo,
            &body.source,
            &body.lines,
        )
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "entries": entries}),
    ))
}

// ---------------------------------------------------------------------------
// 作业与隐私
// ---------------------------------------------------------------------------

async fn list_jobs(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let page = offload(move || {
        read_role(&app, &incoming, Resource::Job, &t)?;
        let filter = JobFilter {
            kind: qstr(&q, "kind"),
            state: qstr(&q, "state").and_then(|v| JobState::parse(&v)),
            limit: qusize(&q, "limit"),
            offset: qint(&q, "offset"),
        };
        app.g14().jobs.list(&filter)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "page": page}),
    ))
}

async fn retry_job(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let job = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Job, Action::Write, &t)?;
        app.g14()
            .jobs
            .retry(&caller.session.actor, caller.session.role, &t, &id)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "job": job}),
    ))
}

async fn cancel_job(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let job = offload(move || {
        let caller = write_caller(&app, &incoming, Resource::Job, Action::Write, &t)?;
        app.g14()
            .jobs
            .cancel(&caller.session.actor, caller.session.role, &t, &id)
    })
    .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "job": job}),
    ))
}

async fn list_privacy(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let requests = offload(move || {
        read_role(&app, &incoming, Resource::Privacy, &t)?;
        let user = qstr(&q, "user_id");
        app.g14().privacy.list(user.as_deref())
    })
    .await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "requests": requests,
    })))
}

#[derive(Deserialize)]
struct PrivacyBody {
    user_id: String,
    kind: String,
    reason: String,
}

async fn request_privacy(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    ApiJson(body): ApiJson<PrivacyBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let caller = write_caller(&app, &incoming, Resource::Privacy, Action::Write, &t)?;
    let kind = PrivacyKind::parse(&body.kind)
        .ok_or_else(|| AdminError::bad_input("kind 只能是 export 或 delete"))?;
    let action = match kind {
        PrivacyKind::Export => Action::ExportPii,
        PrivacyKind::Delete => Action::Destructive,
    };
    auth::require(caller.session.role, Resource::Privacy, action)?;
    let actor = caller.session.actor.clone();
    let role = caller.session.role;
    // M-07：这一步会把作业真发起给域侧；域侧不可达时票据会被回滚，绝不留下
    // "排队中"却永远不动的请求。
    let (request, token) = app
        .g14()
        .privacy
        .request(&actor, role, &t, &body.user_id, kind, &body.reason)
        .await?;
    // 令牌只在这一条响应里出现一次
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "request": request,
        "download_token": token,
        "next": "域侧作业 done 且 fulfill 之后，用 download_token 取件；GET /api/g14/privacy/requests/{id}/download?token=…",
    })))
}

/// 复读域侧终态（作业 `done` 时顺手取回产物并落证据）。
async fn refresh_privacy(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    read_role(&app, &incoming, Resource::Privacy, &t)?;
    let request = app.g14().privacy.refresh(&id).await?;
    Ok(Json(serde_json::json!({
        "trace": trace.as_ref(),
        "request": request,
    })))
}

async fn fulfill_privacy(
    State(app): State<Shared>,
    incoming: auth::AdminAuth,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<ReasonBody>,
) -> Result<Json<serde_json::Value>> {
    let trace = new_trace();
    let t = trace.clone();
    let caller = write_caller(&app, &incoming, Resource::Privacy, Action::Write, &t)?;
    let actor = caller.session.actor.clone();
    let role = caller.session.role;
    let request = app
        .g14()
        .privacy
        .fulfill(&actor, role, &t, &id, &body.reason)
        .await?;
    Ok(Json(
        serde_json::json!({"trace": trace.as_ref(), "request": request}),
    ))
}

/// 取件：**响应体就是产物原文**，不再是"请求元数据 + 一句 note"。
///
/// 令牌单次：第二次来这里会拿到 403（见 `PrivacyService::claim`）；未交付时
/// 是 422，不会有人先把空壳当导出交出去。
async fn download_privacy(
    State(app): State<Shared>,
    Path(id): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Response> {
    // 这条路由**不要**会话令牌：申请者手里只有 download_token。
    let token = qstr(&q, "token")
        .ok_or_else(|| AdminError::bad_input("缺少 token：用申请时返回的 download_token"))?;
    let id_for_name = id.clone();
    let (request, bytes) = offload(move || app.g14().privacy.claim(&id, &token)).await?;
    let filename = format!("wxlike-privacy-{}-{id_for_name}.json", request.kind);
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        bytes,
    )
        .into_response())
}

// ---------------------------------------------------------------------------
// 查询参数（与 http.rs 同一套宽容度）
// ---------------------------------------------------------------------------

fn qstr(q: &std::collections::HashMap<String, String>, key: &str) -> Option<String> {
    q.get(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn qint(q: &std::collections::HashMap<String, String>, key: &str) -> Option<i64> {
    qstr(q, key).and_then(|v| v.parse().ok())
}

fn qusize(q: &std::collections::HashMap<String, String>, key: &str) -> Option<usize> {
    qstr(q, key).and_then(|v| v.parse().ok())
}

/// 响应里带 trace 的统一形状（供文档与前端约定）。
#[derive(Serialize)]
pub struct Traced<T: Serialize> {
    pub trace: String,
    pub data: T,
}

/// 供测试与文档引用的一句话说明：这套路由的准入模型是什么。
pub const ACCESS_MODEL: &str = concat!(
    "读：运营静态令牌或后台会话；写：后台会话 + 资源矩阵 + 限流；",
    "敏感动作：额外步进验证（TOTP，窗口 15 分钟）",
);

/// 仅用于编译期检查 `Audience` 与准入说明一致（防止有人删掉 audience 判定却留着文档）。
pub fn audiences() -> [Audience; 4] {
    [
        Audience::Operator,
        Audience::AdminSession,
        Audience::EndUser,
        Audience::Unknown,
    ]
}
