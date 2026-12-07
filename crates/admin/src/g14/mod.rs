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

use axum::routing::{get, post, put};
use axum::Router;

use crate::http::App;

mod commerce;
mod helpers;
mod identity;
mod jobs_privacy;
mod model;
mod publishing;

pub use model::{audiences, Traced, ACCESS_MODEL, G14};

/// G14 路由的共享状态：整个 adminx [`App`]，handler 经 `App::g14()` 取运行时。
pub(crate) type Shared = Arc<App>;

// 路由分组装配：各组 handler 由对应子模块提供，这里只负责 method+path 挂载。
use commerce::*;
use helpers::*;
use identity::*;
use jobs_privacy::*;
use publishing::*;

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
        .route("/api/g14/commerce/cards", get(list_cards))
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
