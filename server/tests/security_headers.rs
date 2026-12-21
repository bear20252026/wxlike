//! #680 PR-B：全局安全响应头中间件的真实组合根集成测试。
//!
//! 经 `start_stack` 起真实 HTTP 栈（不 mock 路由），断言：
//! 1. 匿名 `GET /health`（200）带齐四头；
//! 2. 未认证 `GET /api/v1/media/capabilities`（media 网关默认拒绝 → 401）也带齐四头，
//!    证明中间件挂在所有 `.merge(...)` 之后（最外层），覆盖错误响应。

use std::time::Duration;

use wxlike_server::{start_stack, Stack, StackOptions};

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build()
        .into()
}

async fn boot() -> (String, Stack) {
    let stack = start_stack(StackOptions::test_in_memory())
        .await
        .expect("start_stack 应成功");
    let base = format!("http://{}", stack.http_addr);
    (base, stack)
}

fn assert_four_headers(headers: &axum::http::HeaderMap, context: &str) {
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    };
    assert_eq!(
        get("x-content-type-options").as_deref(),
        Some("nosniff"),
        "{context} 缺少 X-Content-Type-Options"
    );
    assert_eq!(
        get("x-frame-options").as_deref(),
        Some("DENY"),
        "{context} 缺少 X-Frame-Options"
    );
    assert_eq!(
        get("referrer-policy").as_deref(),
        Some("no-referrer"),
        "{context} 缺少 Referrer-Policy"
    );
    let csp = get("content-security-policy").expect("{context} 必须有基线 CSP");
    assert!(
        csp.contains("default-src 'none'"),
        "{context} CSP 过弱: {csp}"
    );
    assert!(
        csp.contains("frame-ancestors 'none'"),
        "{context} CSP 缺 frame-ancestors: {csp}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn health_carries_security_headers() {
    let (base, _stack) = boot().await;
    let resp = agent()
        .get(format!("{base}/health"))
        .call()
        .expect("GET /health");
    assert_eq!(resp.status(), 200);
    assert_four_headers(resp.headers(), "/health");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unauthenticated_media_capabilities_401_carries_headers() {
    let (base, _stack) = boot().await;
    let resp = agent()
        .get(format!("{base}/api/v1/media/capabilities"))
        .call()
        .expect("GET /api/v1/media/capabilities");
    assert_eq!(
        resp.status(),
        401,
        "未认证 media capabilities 必须由网关拒绝为 401"
    );
    assert_four_headers(resp.headers(), "/api/v1/media/capabilities");
}
