//! G00 服务端挂载入口（G14 收尾）。
//!
//! 本模块**不修改** G00 组合根契约（`composition/registration-map.json`、
//! `contracts/common/contract-versions.json`），只在 adminx crate 内暴露：
//!
//! * [`router`]：把已装配的 [`App`] 路由器交给 G00 挂进它自己的 axum 应用
//!   （`nest`/`merge` 均可）；
//! * [`registration_descriptor`]：登记 / 自省用的服务描述符，形状对齐 G00 注册协议；
//! * [`registration`]：`GET /api/admin/registration` 自省 handler。
//!
//! 登记状态**不伪造**：只有运维通过 `WXLIKE_ADMIN_REGISTRATION_ID` 显式提供 G00
//! 登记 id 时才报 `available:true`；否则 `available:false` +
//! `G00_REGISTRATION_PENDING`，由 G00/R1/W1 按注册协议串行登记后回填。

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use crate::http::App;

/// 服务名（与 G00 注册描述符对齐）。
pub const SERVICE: &str = "adminx";
/// 管理台独立 audience 的默认值；可由 `WXLIKE_ADMIN_AUDIENCE` 覆盖。
pub const DEFAULT_AUDIENCE: &str = "admin";
/// crate 版本，作为描述符 `version`。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// G00 调用入口：返回可直接 `nest`/`merge` 的 adminx 路由器。
///
/// 用法（G00 侧，示意）：
/// ```ignore
/// let app = wxlike_admin::App::open(&cfg)?;
/// let router = wxlike_admin::mount::router(app);
/// g00_router = g00_router.merge(router);
/// ```
pub fn router(app: Arc<App>) -> axum::Router {
    app.router()
}

/// 注册描述符。`audience` 取运行配置（默认 `admin`，可由 `WXLIKE_ADMIN_AUDIENCE`
/// 覆盖）。`routes` 是**契约摘要**（权威路由以 [`App::router`] 为准），供 G00
/// 登记与运维核对，不参与运行时路由匹配。
pub fn registration_descriptor(audience: &str) -> Value {
    json!({
        "service": SERVICE,
        "audience": audience,
        "version": VERSION,
        "routes": [
            {"method": "GET", "path": "/", "auth": "public", "note": "SPA 入口；未配置 dist 时为旧内联页"},
            {"method": "GET", "path": "/assets/{*path}", "auth": "public", "note": "SPA 静态产物，路径穿越在 handler 内拦截"},
            {"method": "GET", "path": "/health", "auth": "public"},
            {"method": "POST", "path": "/api/login", "auth": "public", "note": "后台会话换发"},
            {"method": "GET", "path": "/api/admin/registration", "auth": "public", "note": "G00 登记自省（本端点）"},
            {"method": "GET", "path": "/api/g14/*", "auth": "admin-session-or-operator-token", "note": "G14 运营域：资源矩阵 + 敏感动作 step-up"},
            {"method": "GET", "path": "/api/*", "auth": "admin-session-or-operator-token", "note": "其余管理读面；未命中返回 JSON 404 ADMIN_API_NOT_FOUND"}
        ],
        "requires": [
            "WXLIKE_ADMIN_TOKEN（运维只读静态令牌；写操作必须用登录会话）",
            "同版本 wxlike-server 已迁移的平台库（adminx 只读，不建表；缺表 fail-closed）",
            "G00 组合根登记与独立 audience 挂载（registration-map.json 由 G00/R1/W1 串行注册，adminx 不自行改契约文件）",
            "apps/admin/dist 构建产物，或 WXLIKE_ADMIN_WEB_DIR 指向的目录（可选；显式配置但缺失时 / 与 SPA 回退返回 503 ADMIN_WEB_DIR_MISSING）"
        ]
    })
}

/// `GET /api/admin/registration` 自省端点。
///
/// 选 **HTTP 200 + `available:false`**（而非 503）：这是"尚未登记"的**可解析状态**，
/// G00 探测方应直接读 `descriptor` 与 `reason` 决定是否走注册流程；503 会被当成
/// 传输/依赖故障反复重试，语义不符。端点公开（与 `/health` 同类的自描述探针），
/// 响应不含令牌、库内容或主机路径之外的敏感信息。
///
/// 已登记的判定**只**来自显式配置 `WXLIKE_ADMIN_REGISTRATION_ID`：不探测 G00 文件、
/// 不写注册结果、不伪造 id。
pub async fn registration(State(app): State<Arc<App>>) -> Response {
    let audience = app.config().audience.clone();
    let descriptor = registration_descriptor(&audience);
    match app.config().registration_id.clone() {
        Some(id) if !id.trim().is_empty() => (
            StatusCode::OK,
            Json(json!({
                "available": true,
                "service": SERVICE,
                "audience": audience,
                "version": VERSION,
                "registration_id": id,
                "descriptor": descriptor,
            })),
        )
            .into_response(),
        _ => (
            StatusCode::OK,
            Json(json!({
                "available": false,
                "reason": "G00_REGISTRATION_PENDING",
                "service": SERVICE,
                "audience": audience,
                "version": VERSION,
                "descriptor": descriptor,
            })),
        )
            .into_response(),
    }
}
