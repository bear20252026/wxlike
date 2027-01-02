//! 统一鉴权脊柱（#680 PR-A）：会话解析端口 + 用户/管理员 axum 提取器。
//!
//! 设计要点（对应 issue #680 与反 Goodhart 约束）：
//!
//! 1. **从类型上根除 DB 错 → 401 折叠**。[`SessionResolver::resolve`] 返回
//!    `Result<Option<SessionInfo>, AuthError>`：`Ok(None)` 才是"没登录/令牌无效"
//!    （→ 401），[`AuthError::Backend`] 是会话存储/IO 故障（→ 503），二者无法被
//!    调用方静默合并成同一个 `Option`。
//! 2. **受众在类型上互斥**。[`UserSession`] 只接受 [`Audience::User`]，
//!    [`AdminSession`] 只接受 [`Audience::Admin`]；拿错受众一律 401，不做"管理员
//!    也能当普通用户"的隐式降级。
//! 3. **经 `FromRef` 注入，不读全局状态**。提取器只要求
//!    `Arc<dyn SessionResolver>: FromRef<S>`，组合根在自己的 `AppState` 上实现该
//!    `FromRef`，测试用独立 state 注入 fixture。
//! 4. **Bearer 解析复用唯一实现** [`wxlike_types::Bearer`]（scheme 大小写不敏感、
//!    空白容忍、OWS 裁剪），本模块不另写 `strip_prefix`。
//!
//! 本模块只做"令牌 → 会话主体"的 HTTP 投影；具体会话表查询由组合根实现
//! [`SessionResolver`]（server 侧为 `PlatformSessions`）。

use std::sync::Arc;

use axum::extract::FromRef;
use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::HeaderMap;

use wxlike_types::Bearer;

use crate::ApiError;

/// 会话受众。用户与管理员在提取器层互斥，避免 Admin 会话被当成普通用户主体。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    /// 普通用户会话（`UserSession` 接受）。
    User,
    /// 管理员会话（`AdminSession` 接受）。
    Admin,
}

/// [`Audience`] 的兼容别名（部分调用方习惯叫 SessionAudience）。
pub type SessionAudience = Audience;

/// 解析成功的会话主体：可信 user_id + 受众。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// 会话所属用户/管理员 id（来自服务端会话表，绝不取自请求体）。
    pub user_id: String,
    /// 会话受众，决定该主体能通过哪个提取器。
    pub audience: Audience,
}

/// 会话解析后端错误。
///
/// 与"未认证"严格区分：[`AuthError::Backend`] 表示会话存储/IO 等依赖故障，
/// 提取器映射为 503 `AUTH_BACKEND_UNAVAILABLE`，**不**折叠成 401，也不把内部
/// 错误细节回显给客户端（细节由组合根 `tracing::error!` 记录）。
#[derive(Debug)]
pub enum AuthError {
    /// 会话后端故障（数据库/IO/序列化等）；携带仅供服务端日志使用的描述。
    Backend(String),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::Backend(detail) => write!(f, "session resolver backend error: {detail}"),
        }
    }
}

impl std::error::Error for AuthError {}

/// 会话解析端口：bearer 令牌 → 可选会话主体。
///
/// 组合根（server / feature 装配）注入真实实现；测试与轻量组合根用
/// [`FnResolver`]。实现必须是 `Send + Sync`，可经 `Arc<dyn SessionResolver>`
/// 共享给多个 axum 提取器与 handler。
#[async_trait::async_trait]
pub trait SessionResolver: Send + Sync {
    /// 解析令牌。
    ///
    /// - `Ok(Some(info))`：令牌有效且受众匹配由提取器判定；
    /// - `Ok(None)`：无此会话/令牌无效（未认证）；
    /// - `Err(AuthError::Backend(_))`：会话后端故障（依赖不可用，非凭据问题）。
    async fn resolve(&self, token: &str) -> Result<Option<SessionInfo>, AuthError>;
}

/// 用闭包实现 [`SessionResolver`]，测试与轻量组合根使用。
pub struct FnResolver<F>(pub F);

#[async_trait::async_trait]
impl<F> SessionResolver for FnResolver<F>
where
    F: Fn(&str) -> Result<Option<SessionInfo>, AuthError> + Send + Sync,
{
    async fn resolve(&self, token: &str) -> Result<Option<SessionInfo>, AuthError> {
        (self.0)(token)
    }
}

/// 从 `Authorization` 头取出唯一 Bearer 令牌（不含 `Bearer ` 前缀）。
///
/// 复用 [`wxlike_types::Bearer`]：scheme 大小写不敏感、分隔符为任意空白、
/// 两端 OWS 裁剪；缺失/非法 scheme/空令牌均返回 `None`，由调用方决定拒绝形状。
#[must_use]
pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(Bearer::parse)
        .map(Bearer::token)
}

/// 提取器共享核心：取 resolver → 解析令牌 → 判定受众，失败统一映射为 [`ApiError`]。
async fn resolve_session<S>(
    parts: &Parts,
    state: &S,
    required: Audience,
) -> Result<SessionInfo, ApiError>
where
    S: Send + Sync,
    Arc<dyn SessionResolver>: FromRef<S>,
{
    let resolver = <Arc<dyn SessionResolver> as FromRef<S>>::from_ref(state);

    // 缺失/非法 Bearer：401（不区分"没带头"与"头格式错"，避免给攻击者枚举信号）。
    let Some(token) = bearer_token(&parts.headers) else {
        return Err(ApiError::unauthorized("UNAUTHORIZED"));
    };

    let info = match resolver.resolve(token).await {
        Ok(Some(info)) => info,
        // 令牌查无会话：未认证 → 401。
        Ok(None) => return Err(ApiError::unauthorized("UNAUTHORIZED")),
        // 后端故障绝不能折叠成 401：503 让客户端/监控区分"凭据无效"与"依赖挂了"。
        Err(AuthError::Backend(_)) => {
            return Err(ApiError::unavailable("AUTH_BACKEND_UNAVAILABLE"));
        }
    };

    // 受众不匹配（UserSession 拿到 Admin，或反之）：401，不做隐式降级。
    if info.audience != required {
        return Err(ApiError::unauthorized("UNAUTHORIZED"));
    }
    Ok(info)
}

/// 普通用户会话提取器：只接受 [`Audience::User`]，匹配后暴露可信 `user_id`。
#[derive(Debug, Clone)]
pub struct UserSession(pub String);

impl<S> FromRequestParts<S> for UserSession
where
    S: Send + Sync,
    Arc<dyn SessionResolver>: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let info = resolve_session(parts, state, Audience::User).await?;
        Ok(UserSession(info.user_id))
    }
}

/// 管理员会话提取器：只接受 [`Audience::Admin`]，匹配后暴露可信 `user_id`。
#[derive(Debug, Clone)]
pub struct AdminSession(pub String);

impl<S> FromRequestParts<S> for AdminSession
where
    S: Send + Sync,
    Arc<dyn SessionResolver>: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let info = resolve_session(parts, state, Audience::Admin).await?;
        Ok(AdminSession(info.user_id))
    }
}
