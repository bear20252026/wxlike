//! 直连客户端离线测试（从 direct.rs 目录化拆分迁移，行为不变）。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::hunyuan::{HttpResponse, HttpTransport, TransportError, MAX_CHARS};

/// 脚本化传输：内部用 `Arc<Mutex<_>>`，克隆句柄共享同一份请求记录，
/// 这样把 transport move 进 client 后，测试仍可经克隆句柄断言请求体。
#[derive(Clone, Default)]
struct ScriptedTransport {
    script: Arc<Mutex<VecDeque<Result<HttpResponse, TransportError>>>>,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

#[derive(Clone)]
struct RecordedRequest {
    url: String,
    body: Vec<u8>,
}

impl ScriptedTransport {
    fn enqueue(&self, response: Result<HttpResponse, TransportError>) {
        self.script.lock().unwrap().push_back(response);
    }
    fn request_count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }
    fn last_body(&self) -> serde_json::Value {
        self.requests
            .lock()
            .unwrap()
            .last()
            .map(|r| serde_json::from_slice(&r.body).unwrap_or_default())
            .unwrap_or_default()
    }
    fn last_url(&self) -> String {
        self.requests
            .lock()
            .unwrap()
            .last()
            .map(|r| r.url.clone())
            .unwrap_or_default()
    }
}

impl HttpTransport for ScriptedTransport {
    fn post_json(
        &self,
        url: &str,
        _headers: &[(&str, String)],
        body: &[u8],
        _timeout: Duration,
    ) -> Result<HttpResponse, TransportError> {
        self.requests.lock().unwrap().push(RecordedRequest {
            url: url.to_string(),
            body: body.to_vec(),
        });
        self.script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(TransportError::connect()))
    }
}

fn login_response() -> HttpResponse {
    HttpResponse {
        status: 200,
        content_type: "application/json".to_string(),
        body: serde_json::json!({"userId":"u-1","token":"tok-secret","maxAge":3600})
            .to_string()
            .into_bytes(),
    }
}

fn sse_translation(text: &str) -> HttpResponse {
    let event = format!(
        "data: {}\n\n",
        serde_json::json!({"choices":[{"delta":{"content":text}}]})
    );
    HttpResponse {
        status: 200,
        content_type: "text/event-stream".to_string(),
        body: event.into_bytes(),
    }
}

fn json_response(status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        content_type: "application/json".to_string(),
        body: body.as_bytes().to_vec(),
    }
}

fn client(
    mode: TranslationMode,
    transport: ScriptedTransport,
) -> DirectTranslationClient<ScriptedTransport> {
    DirectTranslationClient::with_transport(mode, transport, DirectClientConfig::default())
}

fn req(text: &str, target: &str) -> DirectTranslateRequest {
    DirectTranslateRequest {
        text: text.to_string(),
        source: Some("en".to_string()),
        target: target.to_string(),
    }
}

// ---- 模式开关 ----------------------------------------------------------

#[test]
fn mode_parse_accepts_aliases_and_defaults_local_direct() {
    assert_eq!(
        TranslationMode::parse("local_direct"),
        Some(TranslationMode::LocalDirect)
    );
    assert_eq!(
        TranslationMode::parse("LOCAL"),
        Some(TranslationMode::LocalDirect)
    );
    assert_eq!(
        TranslationMode::parse("direct"),
        Some(TranslationMode::LocalDirect)
    );
    assert_eq!(
        TranslationMode::parse("server_proxy"),
        Some(TranslationMode::ServerProxy)
    );
    assert_eq!(
        TranslationMode::parse("proxy"),
        Some(TranslationMode::ServerProxy)
    );
    assert_eq!(TranslationMode::parse("off"), Some(TranslationMode::Off));
    assert_eq!(TranslationMode::parse("0"), Some(TranslationMode::Off));
    assert_eq!(TranslationMode::parse("weird"), None);
    assert_eq!(TranslationMode::default(), TranslationMode::LocalDirect);
    assert_eq!(TranslationMode::LocalDirect.as_str(), "local_direct");
    assert!(TranslationMode::LocalDirect.is_enabled());
    assert!(!TranslationMode::Off.is_enabled());
}

#[test]
fn off_mode_returns_disabled_without_any_request() {
    let transport = ScriptedTransport::default();
    let probe = transport.clone();
    let c = client(TranslationMode::Off, transport);
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::Disabled);
    assert_eq!(probe.request_count(), 0);
}

// ---- consent ----------------------------------------------------------

#[test]
fn consent_grant_expire_and_revoke() {
    let consent = LocalConsent::new(Arc::new(MemoryConsentStore::default()), 1000);
    assert!(!consent.status_at(0).granted);
    let expires = consent.grant_at(1000, None).unwrap();
    assert_eq!(expires, 2000);
    assert!(consent.status_at(1500).granted);
    assert!(!consent.status_at(2001).granted);
    consent.revoke().unwrap();
    assert!(!consent.status_at(1500).granted);
}

#[test]
fn no_consent_blocks_before_network() {
    let transport = ScriptedTransport::default();
    let probe = transport.clone();
    let c = client(TranslationMode::LocalDirect, transport);
    let err = c.translate(req("hello", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::ConsentRequired);
    assert_eq!(probe.request_count(), 0, "未授权不得发请求");
}

// ---- 本地限流 ---------------------------------------------------------

#[test]
fn local_rate_limiter_rejects_burst_and_resets_after_window() {
    let limiter = LocalRateLimiter::new(2, 1000);
    assert!(limiter.check_at(0).is_ok());
    assert!(limiter.check_at(100).is_ok());
    let err = limiter.check_at(200).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::RateLimited);
    // 窗口滑过：最早的命中过期，允许新请求。
    assert!(limiter.check_at(1101).is_ok());
    assert_eq!(limiter.remaining_at(1101), 1);
    limiter.reset();
    assert_eq!(limiter.remaining_at(1101), 2);
}

#[test]
fn local_rate_limit_triggers_before_network() {
    let transport = ScriptedTransport::default();
    let config = DirectClientConfig {
        rate_per_minute: 1,
        ..DirectClientConfig::default()
    };
    let c =
        DirectTranslationClient::with_transport(TranslationMode::LocalDirect, transport, config);
    c.grant_consent(0, Some(10_000)).unwrap();
    // 第一次会进入网络（fake 无脚本 → connect 错误），但限流计数已占用；
    // 第二次在发请求前被本地限流拦截。
    let _ = c.translate(req("a", "zh"), 100);
    let err = c.translate(req("b", "zh"), 200).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::RateLimited);
}

// ---- local_direct 成功与错误映射 --------------------------------------

fn granted_client(transport: ScriptedTransport) -> DirectTranslationClient<ScriptedTransport> {
    let c = client(TranslationMode::LocalDirect, transport);
    c.grant_consent(0, Some(10_000_000)).unwrap();
    c
}

#[test]
fn local_direct_success_uses_same_hunyuan_kernel() {
    let transport = ScriptedTransport::default();
    let probe = transport.clone();
    transport.enqueue(Ok(login_response()));
    transport.enqueue(Ok(sse_translation("你好，世界")));
    let c = granted_client(transport);
    let out = c.translate(req("Hello, world", "zh-CN"), 1_000).unwrap();
    assert_eq!(out.text, "你好，世界");
    assert_eq!(out.provider, "hunyuan");
    assert_eq!(out.mode, TranslationMode::LocalDirect);
    assert_eq!(out.target_language, "zh-CN");
    // 上游 body 用归一化语言码；结果 DTO 不含 token。
    let body = probe.last_body();
    assert_eq!(body["target_language"], "zh");
    assert!(probe.last_url().ends_with("/api/v1/translate"));
    assert!(out
        .text
        .chars()
        .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)));
    assert!(serde_json::to_value(&out).unwrap().get("token").is_none());
}

#[test]
fn local_direct_upstream_429_maps_to_upstream_rate_limited() {
    let transport = ScriptedTransport::default();
    transport.enqueue(Ok(login_response()));
    transport.enqueue(Ok(json_response(429, r#"{"error":{"code":"rate_limit"}}"#)));
    let c = granted_client(transport);
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::UpstreamRateLimited);
    assert!(err.user_message().contains("繁忙"));
}

#[test]
fn local_direct_upstream_503_maps_to_unavailable() {
    let transport = ScriptedTransport::default();
    transport.enqueue(Ok(login_response()));
    transport.enqueue(Ok(json_response(503, "{}")));
    let c = granted_client(transport);
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::UpstreamUnavailable);
}

#[test]
fn local_direct_connect_failure_is_no_network_not_fake_success() {
    let transport = ScriptedTransport::default();
    transport.enqueue(Err(TransportError::connect()));
    let c = granted_client(transport);
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::NoNetwork);
    assert!(err.user_message().contains("网络"));
}

#[test]
fn local_direct_timeout_maps_to_timeout() {
    let transport = ScriptedTransport::default();
    transport.enqueue(Ok(login_response()));
    transport.enqueue(Err(TransportError::timeout()));
    let c = granted_client(transport);
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::Timeout);
}

#[test]
fn local_direct_auth_failure_after_relogin_maps_unauthorized() {
    let transport = ScriptedTransport::default();
    transport.enqueue(Ok(login_response()));
    transport.enqueue(Ok(json_response(401, "{}")));
    transport.enqueue(Ok(login_response()));
    transport.enqueue(Ok(json_response(403, "{}")));
    let c = granted_client(transport);
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::Unauthorized);
}

#[test]
fn cancel_before_call_returns_cancelled_and_no_request() {
    let transport = ScriptedTransport::default();
    let probe = transport.clone();
    let c = granted_client(transport);
    c.cancel();
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::Cancelled);
    assert_eq!(probe.request_count(), 0);
}

#[test]
fn invalid_arguments_rejected_before_network() {
    let transport = ScriptedTransport::default();
    let probe = transport.clone();
    let c = granted_client(transport);
    assert_eq!(
        c.translate(req("   ", "zh"), 1_000)
            .unwrap_err()
            .code_enum(),
        DirectErrorCode::InvalidArgument
    );
    let mut long = req("a", "zh");
    long.text = "a".repeat(MAX_CHARS + 1);
    assert_eq!(
        c.translate(long, 1_000).unwrap_err().code_enum(),
        DirectErrorCode::InvalidArgument
    );
    assert_eq!(probe.request_count(), 0);
}

// ---- server_proxy 回退 -------------------------------------------------

fn proxy_client(
    mode: TranslationMode,
    provider_transport: ScriptedTransport,
    proxy_transport: ScriptedTransport,
) -> DirectTranslationClient<ScriptedTransport> {
    let c = DirectTranslationClient::with_transport(
        mode,
        provider_transport,
        DirectClientConfig::default(),
    );
    c.set_server_proxy(ServerProxyClient::new("http://proxy.test", proxy_transport));
    c.grant_consent(0, Some(10_000_000)).unwrap();
    c
}

#[test]
fn server_proxy_without_url_is_honest_config_error() {
    let transport = ScriptedTransport::default();
    let c = granted_client(transport); // local_direct
    c.set_mode(TranslationMode::ServerProxy);
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::ServerProxyUnconfigured);
}

#[test]
fn server_proxy_success_returns_server_mode_result() {
    let proxy = ScriptedTransport::default();
    proxy.enqueue(Ok(json_response(
        200,
        r#"{"text":"你好","source_language":"en","target_language":"zh","confidence":1.0,"provider":"hunyuan"}"#,
    )));
    let c = proxy_client(
        TranslationMode::ServerProxy,
        ScriptedTransport::default(),
        proxy,
    );
    let out = c.translate(req("hello", "zh"), 1_000).unwrap();
    assert_eq!(out.text, "你好");
    assert_eq!(out.mode, TranslationMode::ServerProxy);
    assert_eq!(out.provider, "hunyuan");
}

#[test]
fn server_proxy_429_maps_rate_limited() {
    let proxy = ScriptedTransport::default();
    proxy.enqueue(Ok(json_response(429, r#"{"error":"RATE_LIMITED"}"#)));
    let c = proxy_client(
        TranslationMode::ServerProxy,
        ScriptedTransport::default(),
        proxy,
    );
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::RateLimited);
}

#[test]
fn server_proxy_503_maps_unavailable() {
    let proxy = ScriptedTransport::default();
    proxy.enqueue(Ok(json_response(
        503,
        r#"{"error":"DEPENDENCY_UNAVAILABLE"}"#,
    )));
    let c = proxy_client(
        TranslationMode::ServerProxy,
        ScriptedTransport::default(),
        proxy,
    );
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::UpstreamUnavailable);
}

#[test]
fn server_proxy_no_network_maps_no_network() {
    let proxy = ScriptedTransport::default();
    proxy.enqueue(Err(TransportError::connect()));
    let c = proxy_client(
        TranslationMode::ServerProxy,
        ScriptedTransport::default(),
        proxy,
    );
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::NoNetwork);
}

#[test]
fn server_proxy_empty_success_body_is_rejected_not_faked() {
    let proxy = ScriptedTransport::default();
    proxy.enqueue(Ok(json_response(200, r#"{"text":""}"#)));
    let c = proxy_client(
        TranslationMode::ServerProxy,
        ScriptedTransport::default(),
        proxy,
    );
    let err = c.translate(req("hi", "zh"), 1_000).unwrap_err();
    assert_eq!(err.code_enum(), DirectErrorCode::BadResponse);
}

#[test]
fn server_url_validation_accepts_http_https_only() {
    assert!(validate_server_url("https://api.example.com").is_ok());
    assert!(validate_server_url("http://127.0.0.1:8080").is_ok());
    assert!(validate_server_url("ftp://x").is_err());
    assert!(validate_server_url("").is_err());
}
