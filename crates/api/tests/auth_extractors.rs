//! #680 PR-A：`UserSession` / `AdminSession` 提取器契约测试。
//!
//! 直接调用 `FromRequestParts::from_request_parts`（不经过 HTTP 路由），钉死：
//! - 后端 `Err(AuthError::Backend)` 必须是 503，绝不能折叠成 401，且不回显内部细节；
//! - 受众互斥：UserSession 拒 Admin、AdminSession 拒 User；
//! - 缺失/非法 Bearer、`Ok(None)` 一律 401；
//! - User/Admin 正常路径返回可信 user_id；
//! - `Arc<dyn SessionResolver>: FromRef<S>` 注入路径；
//! - `FnResolver` 闭包转发与 `bearer_token` 复用唯一解析实现。

use std::sync::Arc;

use axum::body::Body;
use axum::extract::FromRef;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{Request, StatusCode};
use wxlike_api::{
    bearer_token, AdminSession, Audience, AuthError, FnResolver, SessionInfo, SessionResolver,
    UserSession,
};

/// 测试组合根 state：只持有一个 `Arc<dyn SessionResolver>`，并实现提取器要求的
/// `FromRef<TestState> for Arc<dyn SessionResolver>` 注入。
#[derive(Clone)]
struct TestState {
    resolver: Arc<dyn SessionResolver>,
}

impl FromRef<TestState> for Arc<dyn SessionResolver> {
    fn from_ref(state: &TestState) -> Self {
        state.resolver.clone()
    }
}

fn state_with(resolver: impl SessionResolver + 'static) -> TestState {
    TestState {
        resolver: Arc::new(resolver),
    }
}

fn parts_with_authorization(value: Option<&str>) -> Parts {
    let mut builder = Request::builder().uri("/api/v1/whatever");
    if let Some(value) = value {
        builder = builder.header("authorization", value);
    }
    builder.body(Body::empty()).unwrap().into_parts().0
}

fn parts_with_token(token: Option<&str>) -> Parts {
    parts_with_authorization(token.map(|t| format!("Bearer {t}")).as_deref())
}

/// fixture：`user-1` → User/u1，`admin-1` → Admin/a1，其余 `Ok(None)`。
fn audience_resolver(
) -> FnResolver<impl Fn(&str) -> Result<Option<SessionInfo>, AuthError> + Send + Sync> {
    FnResolver(|token: &str| match token {
        "user-1" => Ok(Some(SessionInfo {
            user_id: "u1".to_owned(),
            audience: Audience::User,
        })),
        "admin-1" => Ok(Some(SessionInfo {
            user_id: "a1".to_owned(),
            audience: Audience::Admin,
        })),
        _ => Ok(None),
    })
}

/// 后端故障 fixture：任何令牌都返回 `Err(Backend)`。
fn backend_resolver(
) -> FnResolver<impl Fn(&str) -> Result<Option<SessionInfo>, AuthError> + Send + Sync> {
    FnResolver(|_token: &str| Err(AuthError::Backend("sqlite disk I/O failure".to_owned())))
}

#[tokio::test]
async fn user_session_accepts_user_audience_and_returns_user_id() {
    let state = state_with(audience_resolver());
    let mut parts = parts_with_token(Some("user-1"));
    let session = UserSession::from_request_parts(&mut parts, &state)
        .await
        .expect("User 受众应通过 UserSession");
    assert_eq!(session.0, "u1");
}

#[tokio::test]
async fn admin_session_accepts_admin_audience_and_returns_user_id() {
    let state = state_with(audience_resolver());
    let mut parts = parts_with_token(Some("admin-1"));
    let session = AdminSession::from_request_parts(&mut parts, &state)
        .await
        .expect("Admin 受众应通过 AdminSession");
    assert_eq!(session.0, "a1");
}

#[tokio::test]
async fn user_session_rejects_admin_audience_with_401() {
    let state = state_with(audience_resolver());
    let mut parts = parts_with_token(Some("admin-1"));
    let err = UserSession::from_request_parts(&mut parts, &state)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::UNAUTHORIZED);
    assert_eq!(err.message, "UNAUTHORIZED");
}

#[tokio::test]
async fn admin_session_rejects_user_audience_with_401() {
    let state = state_with(audience_resolver());
    let mut parts = parts_with_token(Some("user-1"));
    let err = AdminSession::from_request_parts(&mut parts, &state)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::UNAUTHORIZED);
    assert_eq!(err.message, "UNAUTHORIZED");
}

#[tokio::test]
async fn missing_or_invalid_bearer_is_401() {
    let state = state_with(audience_resolver());

    // 完全没有 Authorization 头。
    let mut parts = parts_with_token(None);
    let err = UserSession::from_request_parts(&mut parts, &state)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::UNAUTHORIZED);

    // 非法 scheme（Basic）。
    let mut parts = parts_with_authorization(Some("Basic abc"));
    let err = UserSession::from_request_parts(&mut parts, &state)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::UNAUTHORIZED);

    // 合法 Bearer 但 resolver 查无会话（Ok(None)）。
    let mut parts = parts_with_token(Some("unknown-token"));
    let err = UserSession::from_request_parts(&mut parts, &state)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::UNAUTHORIZED);

    // AdminSession 同样拒绝缺失凭据。
    let mut parts = parts_with_token(None);
    let err = AdminSession::from_request_parts(&mut parts, &state)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn backend_error_is_503_not_401_and_does_not_echo_detail() {
    let state = state_with(backend_resolver());

    let mut parts = parts_with_token(Some("user-1"));
    let err = UserSession::from_request_parts(&mut parts, &state)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err.message, "AUTH_BACKEND_UNAVAILABLE");
    // 内部存储错误细节绝不能回显给客户端。
    assert!(!err.message.contains("sqlite"), "不得回显后端内部错误");
    assert!(!err.message.contains("disk I/O"));

    // AdminSession 走同一后端故障路径，也必须 503。
    let mut parts = parts_with_token(Some("admin-1"));
    let err = AdminSession::from_request_parts(&mut parts, &state)
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn from_ref_injection_path_uses_state_resolver() {
    let state = state_with(audience_resolver());
    // 提取器绑定要求的注入形状：Arc<dyn SessionResolver>: FromRef<TestState>。
    let resolver = <Arc<dyn SessionResolver> as FromRef<TestState>>::from_ref(&state);
    let info = resolver
        .resolve("user-1")
        .await
        .expect("resolver 不应返回 Err")
        .expect("user-1 应有会话");
    assert_eq!(info.user_id, "u1");
    assert_eq!(info.audience, Audience::User);
}

#[tokio::test]
async fn fn_resolver_forwards_token_and_result() {
    let resolver = FnResolver(|token: &str| {
        assert_eq!(token, "tok-xyz");
        Ok(Some(SessionInfo {
            user_id: "u9".to_owned(),
            audience: Audience::User,
        }))
    });
    let info = resolver
        .resolve("tok-xyz")
        .await
        .expect("闭包结果应透出")
        .expect("有会话");
    assert_eq!(info.user_id, "u9");

    // Err 原样透出（不被适配器吞成 Ok(None)）。
    let failing = FnResolver(|_: &str| Err(AuthError::Backend("boom".to_owned())));
    assert!(matches!(
        failing.resolve("t").await,
        Err(AuthError::Backend(ref detail)) if detail == "boom"
    ));
}

#[test]
fn bearer_token_reuses_shared_parser() {
    let mut headers = axum::http::HeaderMap::new();
    headers.insert("authorization", "  bearer  abc.def  ".parse().unwrap());
    assert_eq!(bearer_token(&headers), Some("abc.def"));

    let mut headers = axum::http::HeaderMap::new();
    headers.insert("authorization", "Bearer\ttab-token".parse().unwrap());
    assert_eq!(bearer_token(&headers), Some("tab-token"));

    let mut headers = axum::http::HeaderMap::new();
    headers.insert("authorization", "Basic abc".parse().unwrap());
    assert_eq!(bearer_token(&headers), None);

    assert_eq!(bearer_token(&axum::http::HeaderMap::new()), None);
}
