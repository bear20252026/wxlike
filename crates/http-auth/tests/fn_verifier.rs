//! `FnVerifier` 契约测试：闭包转发、`None` 透出、`Arc<dyn SessionVerifier>`
//! 动态派发。`SessionVerifier` trait 本身只有一个方法，真正有逻辑的是
//! `FnVerifier` 的闭包适配器（转发 + 所有权/生命周期），这里钉死它的行为。

use std::sync::Arc;

use axum::http::HeaderMap;
use wxlike_http_auth::{FnVerifier, SessionVerifier};

fn headers_with_test_token() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-test-token",
        "actor-123".parse().expect("valid header value"),
    );
    headers
}

#[test]
fn closure_receives_headers_and_return_value_is_passed_through() {
    // 闭包从收到的 HeaderMap 里取头并原样作为 actor id 返回：
    // 既证明入参 HeaderMap 原样到达闭包，也证明返回值原样透出。
    let verifier = FnVerifier(|headers: &HeaderMap| {
        let token = headers
            .get("x-test-token")
            .expect("闭包必须收到调用方传入的 HeaderMap")
            .to_str()
            .expect("header value is ascii");
        Some(token.to_string())
    });

    let result = verifier.verify(&headers_with_test_token());
    assert_eq!(result.as_deref(), Some("actor-123"));
}

#[test]
fn closure_returning_none_is_propagated_without_panic_or_swallow() {
    // 验证不通过的路径：闭包显式返回 None，verify 必须原样透出 None，
    // 不能 panic、不能被适配器吞成某个默认 actor。
    let verifier = FnVerifier(|_headers: &HeaderMap| None);

    let result = verifier.verify(&headers_with_test_token());
    assert!(result.is_none(), "闭包返回 None 时必须原样透出，不能被吞掉");

    // 再覆盖一次"按请求内容决定拒绝"的真实形状：缺少受信头时返回 None。
    let conditional = FnVerifier(|headers: &HeaderMap| {
        headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    });
    assert!(
        conditional.verify(&HeaderMap::new()).is_none(),
        "缺少受信头时验证不通过，应透出 None"
    );
}

#[test]
fn arc_dyn_session_verifier_dispatches_to_closure_consistently() {
    // object safety：FnVerifier 经 Arc<dyn SessionVerifier> 动态派发时，
    // 行为与静态派发一致（Some 透出 / None 透出）。
    let accepting: Arc<dyn SessionVerifier> = Arc::new(FnVerifier(|headers: &HeaderMap| {
        headers
            .get("x-test-token")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    }));
    assert_eq!(
        accepting.verify(&headers_with_test_token()).as_deref(),
        Some("actor-123")
    );

    let rejecting: Arc<dyn SessionVerifier> = Arc::new(FnVerifier(|_: &HeaderMap| None));
    assert!(
        rejecting.verify(&headers_with_test_token()).is_none(),
        "动态派发下 None 路径必须一致透出"
    );

    // 同一个 Arc 句柄可重复调用（Send + Sync 共享，闭包不持有可变状态）。
    assert_eq!(
        accepting.verify(&headers_with_test_token()).as_deref(),
        Some("actor-123")
    );
}
