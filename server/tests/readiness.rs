//! `/ready` 就绪探针与请求级 trace_id 在真实组合根上的接线验证。
//!
//! `/health` 只证明进程活着；`/ready` 必须真实探测数据库并返回可机读的
//! checks。trace_id 则必须同时出现在响应头 `x-request-id` 与错误 JSON
//! 信封里，证明全局中间件确实包住了所有已挂载路由。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt as _;
use wxlike_server::{start_stack, StackOptions};

fn opts() -> StackOptions {
    StackOptions {
        allow_nonpersistent_content: true,
        hub_id: "ready-test".into(),
        db_path: None,
        mq_mode: "memory".into(),
        http_bind: "127.0.0.1:0".parse().unwrap(),
        quic_bind: "127.0.0.1:0".parse().unwrap(),
        admin: None,
    }
}

#[tokio::test]
async fn ready_reports_database_health_and_request_id_header() {
    let stack = start_stack(opts()).await.expect("stack 应能启动");
    let resp = stack
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ready")
                .header("x-request-id", "ready-probe-1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get("x-request-id").unwrap(), "ready-probe-1");
    let bytes = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["ready"], true);
    assert_eq!(body["checks"]["database"], "ok");
    stack.shutdown(std::time::Duration::from_secs(5)).await;
}

#[tokio::test]
async fn error_envelope_from_mounted_route_carries_trace_id() {
    let stack = start_stack(opts()).await.expect("stack 应能启动");
    let resp = stack
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/endpoints")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let trace_id = resp
        .headers()
        .get("x-request-id")
        .expect("响应必须带 x-request-id")
        .to_str()
        .unwrap()
        .to_owned();
    let bytes = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["error"], "login required");
    assert_eq!(body["trace_id"], trace_id);
    stack.shutdown(std::time::Duration::from_secs(5)).await;
}
