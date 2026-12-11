//! WP-09 A1 + A2: money conservation, the 100-concurrent transfer test, red
//! packet freeze/claim/refund, and the adversarial set.

// 根文件位于 tests/wallet/main.rs，共享夹具仍在 tests/common/mod.rs。
#[path = "../common/mod.rs"]
mod common;

use axum::http::StatusCode;

use common::{app, call, req, req_without_idem, signup, Recorder};

use serde_json::{json, Value};

use std::sync::Arc;

use wxlike_core::MsgBody;

use wxlike_platform::{Platform, PlatformOptions, PlatformState, WalletIdemOutcome, WalletLedger};

fn state() -> PlatformState {
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 500,
        ..Default::default()
    };
    Platform::in_memory_with(opts).unwrap().shared()
}

async fn scene() -> (PlatformState, Recorder) {
    let st = state();
    let rec = Recorder::new();
    st.set_event_sink(Arc::new(rec.clone()));
    (st, rec)
}

async fn topup(app: &axum::Router, token: &str, to_uid: &str, amount: i64) -> String {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/wallet/transfer",
            Some(json!({"to_uid": to_uid, "amount": amount, "memo": "seed"})),
            Some(token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "transfer: {body}");
    body["transfer_id"].as_str().unwrap().to_string()
}

async fn balance_of(app: &axum::Router, token: &str) -> i64 {
    let (status, body) = call(app, req("GET", "/api/wallet/balance", None, Some(token))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["balance"].as_i64().unwrap()
}

async fn ledger_rows(app: &axum::Router, token: &str) -> Vec<serde_json::Value> {
    let (status, body) = call(
        app,
        req(
            "GET",
            "/api/wallet/ledger?since=0&limit=200",
            None,
            Some(token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["entries"].as_array().unwrap().clone()
}

/// The sender's own token, re-minted (the original is moved into other calls).
async fn alice_token(app: &axum::Router, _existing: &str) -> String {
    let (_, body) = call(
        app,
        req(
            "POST",
            "/api/login",
            Some(json!({"name": "alice", "password": "pw"})),
            None,
        ),
    )
    .await;
    body["token"].as_str().unwrap().to_string()
}

// ---------------------------------------------------------------------------
// 审计第 5 轮：幂等键、红包 authz、GET 红包、ledger 回包形状
// ---------------------------------------------------------------------------

/// 带自定义头的 POST（`common::req` 不支持额外头）。
async fn post_with_header(
    app: &axum::Router,
    path: &str,
    body: Value,
    token: &str,
    header: (&str, &str),
) -> (StatusCode, Value) {
    use axum::body::Body;
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;

    let request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .header(axum::http::header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header.0, header.1)
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = app.clone().oneshot(request).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, value)
}

mod idem_tx;
mod idempotency;
mod ledger_auth;
mod redpacket;
mod transfer;
