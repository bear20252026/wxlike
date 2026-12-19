//! Q-24 / IR-074：media mount 鉴权收口到**单一闸门**（默认拒绝）。
//!
//! 旧实现里鉴权分散在三处：media crate 各 handler 的 `Principal` 提取器、
//! 本文件 parts 适配 handler 里手写的会话鉴权、download handler 的手工
//! 验签。Q-24 要求 mount 下每个入口都过同一条鉴权路径，禁止"默认放行 +
//! 个别 handler 补判断"。这里在组合根加一层 mount 级闸门：
//!
//! 1. 带有效平台会话（`actor_or_response`，读 sessions 表；存储故障回 500）→ 放行，并把 actor 注入
//!    `Extension<String>`，parts 适配 handler 直接取用，不再各自查会话；
//! 2. 命中显式登记的**等价鉴权白名单**（能力 URL：HMAC 短期签名 / 分享 token，
//!    由 media crate 的 download handler 内部校验）→ 放行；
//! 3. 其余一律 401 `UNAUTHORIZED`。
//!
//! 新增 mount 入口必须在 [`MEDIA_MOUNT_ROUTES`] 登记鉴权来源；覆盖测试
//! `registry_covers_every_media_crate_registration_point` 会遍历 media crate 的
//! `.route(...)` 注册点，漏登记即红。
//!
//! 登记表是一张静态表：运行时闸门只做"查表 + 两种情况分支"，判定逻辑与覆盖
//! 测试共用同一份数据，避免运行时与测试各写一套匹配规则。

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use wxlike_platform::PlatformState;

use crate::mount_common::{actor_or_response, err_response};

/// mount 路由的鉴权类别（Q-24 单一实现点：运行时闸门与覆盖测试共用同一张表）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MountAuth {
    /// 必须带有效平台会话：由 [`media_session_gate`] 经 `actor_or_response` 校验。
    Session,
    /// 不要求会话 Bearer，但 handler 内部用能力凭据完成等价鉴权
    /// （短期 HMAC 签名 URL / 分享 token）；无能力凭据由 handler 回 401。
    EquivalentCapability,
}

/// mount 路由 × 鉴权来源 对照表（Q-24 单一登记点）。
///
/// 这张表同时是：
/// 1. [`media_session_gate`] 的运行时判定依据（默认拒绝：未登记 / 方法不匹配
///    的请求一律 401，不存在"默认放行 + 个别补判断"分支）；
/// 2. 覆盖测试 `registry_covers_every_media_crate_registration_point` 的扫描基准。
///
/// [`MountAuth::Session`] = 经闸门的平台会话（media crate 内另有 `Principal`
/// 提取器做纵深防御，读同一张 sessions 表）；
/// [`MountAuth::EquivalentCapability`] = 能力凭据，由 download handler 内部等价鉴权。
pub(crate) const MEDIA_MOUNT_ROUTES: &[MountRouteSpec] = &[
    // ---- media crate：crates/features/media/src/http.rs MediaApp::router ----
    MountRouteSpec {
        method: "GET",
        path: "/api/v1/media/capabilities",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/uploads",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "GET",
        path: "/api/v1/uploads/{id}",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "PUT",
        path: "/api/v1/uploads/{id}/chunks",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/uploads/{id}/complete",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/uploads/{id}/cancel",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/objects/{id}/access",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/objects/{id}/revoke",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "GET",
        path: "/api/v1/objects/{id}",
        auth: MountAuth::EquivalentCapability,
    },
    MountRouteSpec {
        method: "GET",
        path: "/api/v1/files",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "PATCH",
        path: "/api/v1/files/{id}",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "DELETE",
        path: "/api/v1/files/{id}",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/files/{id}/restore",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "DELETE",
        path: "/api/v1/files/{id}/purge",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/files/{id}/shares",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "DELETE",
        path: "/api/v1/shares/{id}",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/jobs",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "GET",
        path: "/api/v1/jobs/{id}",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/jobs/{id}/cancel",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/backups/plan",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/backups",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "GET",
        path: "/api/v1/backups/{id}/package",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/backups/verify",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/backups/import",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/backups/{id}/rollback",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/backups/{id}/keys",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/cache/plan",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/cache/execute",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "GET",
        path: "/api/v1/platform/capabilities",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/platform/requests",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "GET",
        path: "/api/v1/platform/audio/indicator",
        auth: MountAuth::Session,
    },
    // ---- server 薄适配：本文件 parts_router（G05 手机分片上传）----
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/uploads/{upload_id}/parts",
        auth: MountAuth::Session,
    },
    MountRouteSpec {
        method: "POST",
        path: "/api/v1/uploads/{upload_id}/parts/complete",
        auth: MountAuth::Session,
    },
];

pub(crate) struct MountRouteSpec {
    pub(crate) method: &'static str,
    pub(crate) path: &'static str,
    pub(crate) auth: MountAuth,
}

/// 查表：方法 + 路径模式命中登记项；未登记返回 `None`（闸门据此默认拒绝）。
fn route_for(method: &str, path: &str) -> Option<&'static MountRouteSpec> {
    MEDIA_MOUNT_ROUTES
        .iter()
        .filter(|s| s.method == method)
        .find(|s| pattern_matches(s.path, path))
}

/// mount 级唯一鉴权闸门（默认拒绝 + 登记表显式声明的等价能力路由）。
///
/// 判定只认 [`MEDIA_MOUNT_ROUTES`]：
/// * 命中 [`MountAuth::Session`] → 必须有有效平台会话，actor 注入 `Extension`
///   供 parts 适配 handler 复用；
/// * 命中 [`MountAuth::EquivalentCapability`] → 放行到 handler，由其内部
///   HMAC/share 能力凭据完成等价鉴权；
/// * 未登记 / 方法不匹配 → 一律 401，不存在"默认放行 + 个别 handler 补判断"分支。
pub(crate) async fn media_session_gate(
    State(platform): State<PlatformState>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(spec) = route_for(req.method().as_str(), req.uri().path()) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    match spec.auth {
        MountAuth::Session => {
            let actor = match actor_or_response(&platform, req.headers()) {
                Ok(actor) => actor,
                Err(resp) => return *resp,
            };
            // 注入 actor 供 parts 适配 handler 复用，避免各 handler 再查一次会话。
            req.extensions_mut().insert(actor);
            next.run(req).await
        }
        MountAuth::EquivalentCapability => {
            // 能力 URL：放行到 media download handler，由其内部 HMAC/share 校验。
            next.run(req).await
        }
    }
}

/// 路径段是否为 `{param}` 占位（纯方法链判定，不引入分支关键字）。
fn is_param_segment(seg: &str) -> bool {
    seg.strip_prefix('{')
        .and_then(|inner| inner.strip_suffix('}'))
        .is_some()
}

/// 路径模式匹配：字面量段相等，`{param}` 匹配任意单段。
pub(crate) fn pattern_matches(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let q: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if p.len() != q.len() {
        return false;
    }
    p.iter()
        .zip(q.iter())
        .all(|(seg, got)| [is_param_segment(seg), seg == got].into_iter().any(|ok| ok))
}
