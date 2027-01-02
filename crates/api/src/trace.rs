//! 请求级 `trace_id`：入口生成/透传 → 日志 span → 错误信封 → 响应头。
//!
//! 客户端的每个请求都带一个 `trace_id`（不传则由入口生成），错误响应体
//! 统一带 `{"error": ..., "trace_id": "<id>"}`，同一个值同时写进响应头
//! `x-request-id` 与本次请求的 tracing span。这样用户报障时只需给一个 id，
//! 就能同时定位到访问日志、处理函数日志与具体错误响应。
//!
//! 对外只接受 `x-request-id` 或 `x-trace-id`，形状限制为 1–64 位
//! `[A-Za-z0-9._-]`；不合法或缺失时服务端生成新 id，避免把控制字符/超长
//! 字符串带进日志与响应头。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{HeaderName, HeaderValue, CONTENT_TYPE};
use axum::middleware::Next;
use axum::response::Response;
use tracing::Instrument as _;

pub const REQUEST_ID_HEADER: &str = "x-request-id";
pub const TRACE_ID_HEADER: &str = "x-trace-id";
/// 错误体注入只处理 JSON；超过这个上限的非预期大错误体保持原样，只加响应头。
const MAX_ERROR_BODY_BYTES: usize = 256 * 1024;

/// 请求作用域内的 trace id，处理函数可从 request extension 取用。
#[derive(Debug, Clone)]
pub struct TraceId(pub String);

impl TraceId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(1);

fn now_unix_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// 生成一个与时间、进程内计数相关但不含敏感信息的 24 位 hex id。
fn generate_trace_id() -> String {
    let nanos = now_unix_nanos() as u64;
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!("{nanos:016x}{pid:04x}{counter:04x}")
}

/// 合法形状：非空、≤64 字符、仅 `[A-Za-z0-9._-]`。
fn valid_trace_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 从请求头取可信形状的 id；两个头都带时优先 `x-request-id`。
fn incoming_trace_id(req: &Request) -> Option<String> {
    for name in [REQUEST_ID_HEADER, TRACE_ID_HEADER] {
        if let Some(value) = req.headers().get(name).and_then(|v| v.to_str().ok()) {
            let value = value.trim();
            if valid_trace_id(value) {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// 中间件入口：包一个带 `trace_id` 的日志 span，给响应补 `x-request-id`，
/// 并给非 2xx 的 JSON 错误体补 `trace_id` 字段。
pub async fn trace_context(mut req: Request, next: Next) -> Response {
    let trace_id = incoming_trace_id(&req).unwrap_or_else(generate_trace_id);
    req.extensions_mut().insert(TraceId(trace_id.clone()));
    if let Ok(value) = HeaderValue::from_str(&trace_id) {
        req.headers_mut()
            .insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
    }

    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let span = tracing::info_span!(
        "http_request",
        trace_id = %trace_id,
        method = %method,
        path = %path
    );
    let started = Instant::now();

    let response = next.run(req).instrument(span.clone()).await;
    let status = response.status();
    let mut response = inject_trace_id(response, &trace_id).await;
    if let Ok(value) = HeaderValue::from_str(&trace_id) {
        response
            .headers_mut()
            .insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
    }

    let elapsed_ms = started.elapsed().as_millis() as u64;
    if status.is_server_error() {
        tracing::warn!(parent: &span, status = status.as_u16(), elapsed_ms, "request failed");
    } else if status.is_client_error() {
        tracing::info!(parent: &span, status = status.as_u16(), elapsed_ms, "request rejected");
    } else {
        tracing::debug!(parent: &span, status = status.as_u16(), elapsed_ms, "request done");
    }
    response
}

async fn inject_trace_id(response: Response, trace_id: &str) -> Response {
    if !response.status().is_client_error() && !response.status().is_server_error() {
        return response;
    }
    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if !is_json {
        return response;
    }

    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_ERROR_BODY_BYTES).await else {
        return Response::from_parts(
            parts,
            Body::from(
                serde_json::json!({ "error": "internal error", "trace_id": trace_id }).to_string(),
            ),
        );
    };
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    if let Some(object) = value.as_object_mut() {
        object
            .entry("trace_id")
            .or_insert_with(|| serde_json::Value::String(trace_id.to_string()));
        if let Ok(encoded) = serde_json::to_vec(&value) {
            parts.headers.remove(axum::http::header::CONTENT_LENGTH);
            parts.headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            );
            return Response::from_parts(parts, Body::from(encoded));
        }
    }
    Response::from_parts(parts, Body::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::routing::get;
    use axum::{Json, Router};
    use tower::ServiceExt as _;

    fn app() -> Router {
        Router::new()
            .route(
                "/fail",
                get(|| async { crate::ApiError::bad_request("缺参数") }),
            )
            .route(
                "/coded",
                get(|| async {
                    crate::ApiError::with_code(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "太大",
                        "payload_too_large",
                    )
                }),
            )
            .route(
                "/ok",
                get(|| async { Json(serde_json::json!({ "ok": true })) }),
            )
            .layer(axum::middleware::from_fn(trace_context))
    }

    #[test]
    fn validates_trace_id_shape() {
        assert!(valid_trace_id("abc-123_X.Y"));
        assert!(!valid_trace_id(""));
        assert!(!valid_trace_id("a b"));
        assert!(!valid_trace_id(&"a".repeat(65)));
    }

    #[tokio::test]
    async fn error_envelope_and_response_header_carry_the_same_trace_id() {
        let req = Request::builder()
            .uri("/fail")
            .header(REQUEST_ID_HEADER, "client-trace-42")
            .body(Body::empty())
            .unwrap();
        let resp = app().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            resp.headers().get(REQUEST_ID_HEADER).unwrap(),
            "client-trace-42"
        );
        let bytes = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"], "缺参数");
        assert_eq!(body["trace_id"], "client-trace-42");
    }

    #[tokio::test]
    async fn success_body_is_untouched_and_generated_trace_id_is_attached() {
        let req = Request::builder().uri("/ok").body(Body::empty()).unwrap();
        let resp = app().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let generated = resp
            .headers()
            .get(REQUEST_ID_HEADER)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(valid_trace_id(&generated));
        let bytes = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            serde_json::json!({ "ok": true })
        );
    }

    #[tokio::test]
    async fn invalid_client_trace_id_is_replaced() {
        let req = Request::builder()
            .uri("/coded")
            .header(TRACE_ID_HEADER, "bad id with spaces")
            .body(Body::empty())
            .unwrap();
        let resp = app().oneshot(req).await.unwrap();
        let generated = resp
            .headers()
            .get(REQUEST_ID_HEADER)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert_ne!(generated, "bad id with spaces");
        let bytes = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["code"], "payload_too_large");
        assert_eq!(body["trace_id"], generated);
    }
}
