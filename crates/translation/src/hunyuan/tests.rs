//! 混元供应商离线测试（从 hunyuan.rs 目录化拆分迁移，行为不变）。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::sse::parse_json_body;
use super::transport::{ANON_LOGIN_PATH, TRANSLATE_PATH};
use super::*;
use crate::ports::ProviderError;

#[derive(Default)]
struct FakeTransport {
    script: Mutex<VecDeque<Result<HttpResponse, TransportError>>>,
    requests: Mutex<Vec<RecordedRequest>>,
    login_delay: Duration,
}

#[derive(Clone)]
struct RecordedRequest {
    url: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl FakeTransport {
    fn new() -> Self {
        Self::default()
    }
    fn enqueue(&self, response: Result<HttpResponse, TransportError>) {
        self.script.lock().unwrap().push_back(response);
    }
    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }
    fn login_count(&self) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.url.ends_with(ANON_LOGIN_PATH))
            .count()
    }
    fn translate_count(&self) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.url.ends_with(TRANSLATE_PATH))
            .count()
    }
    fn last_translate_body(&self) -> serde_json::Value {
        self.requests()
            .iter()
            .rev()
            .find(|r| r.url.ends_with(TRANSLATE_PATH))
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .unwrap_or_default()
    }
    fn last_translate_header(&self, name: &str) -> Option<String> {
        self.requests()
            .iter()
            .rev()
            .find(|r| r.url.ends_with(TRANSLATE_PATH))
            .and_then(|r| {
                r.headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v.clone())
            })
    }
}

impl HttpTransport for FakeTransport {
    fn post_json(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &[u8],
        _timeout: Duration,
    ) -> Result<HttpResponse, TransportError> {
        self.requests.lock().unwrap().push(RecordedRequest {
            url: url.to_string(),
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.clone()))
                .collect(),
            body: body.to_vec(),
        });
        if self.login_delay > Duration::ZERO && url.ends_with(ANON_LOGIN_PATH) {
            std::thread::sleep(self.login_delay);
        }
        self.script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(TransportError::connect()))
    }
}

fn login_response(max_age: i64) -> HttpResponse {
    HttpResponse {
        status: 200,
        content_type: "application/json".to_string(),
        body: serde_json::json!({"userId":"u-1","token":"tok-1","maxAge":max_age})
            .to_string()
            .into_bytes(),
    }
}

fn sse_response(events: &[&str]) -> HttpResponse {
    let mut body = String::new();
    for event in events {
        body.push_str(event);
        if !event.ends_with("\n\n") {
            body.push_str("\n\n");
        }
    }
    HttpResponse {
        status: 200,
        content_type: "text/event-stream".to_string(),
        body: body.into_bytes(),
    }
}

fn delta_event(content: &str) -> String {
    format!(
        "data: {}\n",
        serde_json::json!({"choices":[{"delta":{"content":content}}]})
    )
}

fn done_event() -> String {
    "data: [DONE]\n".to_string()
}

fn json_response(status: u16, content_type: &str, body: &str) -> HttpResponse {
    HttpResponse {
        status,
        content_type: content_type.to_string(),
        body: body.as_bytes().to_vec(),
    }
}

fn provider(transport: FakeTransport) -> HunyuanProvider<FakeTransport> {
    HunyuanProvider::with_base_url_and_transport("http://hunyuan.test", transport)
}

// ---- 语言归一 ---------------------------------------------------------

#[test]
fn language_aliases_normalize_to_upstream_codes() {
    let cases = [
        ("zh-cn", "zh"),
        ("zh-hans", "zh"),
        ("zh-tw", "zh-TR"),
        ("zh-hant", "zh-TR"),
        ("zh-hk", "zh-TR"),
        ("pt-br", "pt"),
        ("tl", "fil"),
        ("in", "id"),
        ("no", "nl"),
        ("en-US", "en"),
        ("ja", "ja"),
        ("AUTO", "auto"),
        ("", "auto"),
    ];
    for (input, expected) in cases {
        assert_eq!(
            normalize_language(input).unwrap(),
            expected,
            "input={input}"
        );
    }
}

#[test]
fn unknown_language_is_rejected_not_defaulted() {
    // 注意：`zh-XX` 这类主语言已知的标签会按脚本 base 回退归一到 zh；
    // 真正未知的语言（无已知 base）必须明确报错，而不是默认英文。
    for bad in ["xx", "klingon", "e n", "zz-zz"] {
        let err = normalize_language(bad).unwrap_err();
        assert_eq!(err.kind(), HunyuanFailure::UnknownLanguage);
        // 错误文案静态，不回显输入。
        assert!(!err.message().contains(bad));
    }
}

// ---- SSE 解析 ---------------------------------------------------------

#[test]
fn sse_decoder_concatenates_deltas_and_handles_done() {
    let mut decoder = SseDecoder::new();
    decoder.feed(delta_event("你").as_bytes());
    decoder.feed(delta_event("好").as_bytes());
    decoder.feed(done_event().as_bytes());
    let outcome = decoder.finish();
    assert_eq!(outcome.text, "你好");
    assert!(outcome.done);
}

#[test]
fn sse_decoder_handles_cross_chunk_splits_and_blank_lines() {
    let full = format!(
        "{}\n{}\n{}\n",
        delta_event("Hello"),
        delta_event(" world"),
        done_event()
    );
    // 逐字节喂入，强制跨 chunk 分片（含多字节 UTF-8 场景另测）。
    let mut decoder = SseDecoder::new();
    for byte in full.as_bytes() {
        decoder.feed(std::slice::from_ref(byte));
    }
    let outcome = decoder.finish();
    assert_eq!(outcome.text, "Hello world");
    assert!(outcome.done);
}

#[test]
fn sse_decoder_handles_multibyte_char_split_across_chunks() {
    let event = delta_event("你好世界");
    let bytes = event.as_bytes();
    // 在每个多字节字符的中间切分（按 3 字节步进，必然切到 UTF-8 续字节）。
    let mut decoder = SseDecoder::new();
    for chunk in bytes.chunks(3) {
        decoder.feed(chunk);
    }
    let outcome = decoder.finish();
    assert_eq!(outcome.text, "你好世界");
}

#[test]
fn sse_decoder_ignores_non_data_lines_and_empty_lines() {
    let raw = "event: message\n\n: keep-alive\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n";
    let mut decoder = SseDecoder::new();
    decoder.feed(raw.as_bytes());
    let outcome = decoder.finish();
    assert_eq!(outcome.text, "ok");
    assert!(outcome.done);
}

#[test]
fn sse_decoder_captures_detected_language_and_finish_stop() {
    let raw = "data: {\"detected_language\":{\"code\":\"en\"},\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n\n";
    let mut decoder = SseDecoder::new();
    decoder.feed(raw.as_bytes());
    let outcome = decoder.finish();
    assert_eq!(outcome.text, "hi");
    assert_eq!(outcome.detected_language.as_deref(), Some("en"));
    assert!(outcome.done);
}

#[test]
fn json_body_fallback_parses_translated_text() {
    let body = r#"{"translated_text":"你好","detected_language":"en"}"#;
    let outcome = parse_json_body(body.as_bytes()).unwrap();
    assert_eq!(outcome.text, "你好");
    assert_eq!(outcome.detected_language.as_deref(), Some("en"));
}

// ---- 端到端（fake transport） ----------------------------------------

#[test]
fn translate_success_over_sse_with_normalized_body() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(sse_response(&[
        &delta_event("你好，世界"),
        &done_event(),
    ])));
    let provider = provider(transport);

    let result = provider
        .translate_blocking("Hello, world", Some("en-US"), "zh-CN")
        .unwrap();
    assert_eq!(result.text, "你好，世界");
    assert_eq!(result.provider, "hunyuan");
    // 回显调用方 target 标签（编排层相等校验），上游 body 用归一化代码。
    assert_eq!(result.target_language, "zh-CN");
    assert_eq!(result.source_language, "en");
    let body = provider_last_body(&provider);
    assert_eq!(body["target_language"], "zh");
    assert_eq!(body["source_language"], "en");
    assert_eq!(body["scene"], "web_auto");
    // 鉴权头齐全。
    assert_eq!(
        provider_last_header(&provider, "x-source").as_deref(),
        Some("pc_plugin")
    );
    assert_eq!(
        provider_last_header(&provider, "x-id").as_deref(),
        Some("u-1")
    );
    assert_eq!(
        provider_last_header(&provider, "x-token").as_deref(),
        Some("tok-1")
    );
}

fn provider_last_body(p: &HunyuanProvider<FakeTransport>) -> serde_json::Value {
    p.transport.last_translate_body()
}
fn provider_last_header(p: &HunyuanProvider<FakeTransport>, name: &str) -> Option<String> {
    p.transport.last_translate_header(name)
}

#[test]
fn translate_success_over_json_fallback() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(json_response(
        200,
        "application/json",
        r#"{"translated_text":"你好","detected_language":"en"}"#,
    )));
    let provider = provider(transport);
    let result = provider.translate_blocking("hi", None, "zh").unwrap();
    assert_eq!(result.text, "你好");
    assert_eq!(result.source_language, "en");
}

#[test]
fn token_cache_avoids_relogin_before_lead_window() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(sse_response(&[&delta_event("a"), &done_event()])));
    transport.enqueue(Ok(sse_response(&[&delta_event("b"), &done_event()])));
    let now = Arc::new(Mutex::new(0i64));
    let provider = provider(transport).with_now_fn({
        let now = Arc::clone(&now);
        Arc::new(move || *now.lock().unwrap())
    });

    provider.translate_blocking("a", None, "zh").unwrap();
    assert_eq!(provider.transport.login_count(), 1);
    assert_eq!(provider.transport.translate_count(), 1);

    // 30 分钟后：仍在提前 60s 续期窗口内（3600s - 60s = 3540s）。
    *now.lock().unwrap() = 30 * 60 * 1000;
    provider.translate_blocking("b", None, "zh").unwrap();
    assert_eq!(provider.transport.login_count(), 1, "有效期内不应重登");
    assert_eq!(provider.transport.translate_count(), 2);

    // 越过续期窗口：重新登录。
    *now.lock().unwrap() = 3541 * 1000;
    provider.transport.enqueue(Ok(login_response(3600)));
    provider
        .transport
        .enqueue(Ok(sse_response(&[&delta_event("c"), &done_event()])));
    provider.translate_blocking("c", None, "zh").unwrap();
    assert_eq!(provider.transport.login_count(), 2, "过期后应重登");
}

#[test]
fn concurrent_calls_dedupe_anonymous_login() {
    let mut transport = FakeTransport::new();
    transport.login_delay = Duration::from_millis(80);
    transport.enqueue(Ok(login_response(3600)));
    for _ in 0..10 {
        transport.enqueue(Ok(sse_response(&[&delta_event("x"), &done_event()])));
    }
    let provider = Arc::new(provider(transport));
    let mut handles = Vec::new();
    for _ in 0..10 {
        let provider = Arc::clone(&provider);
        // 同步内核：用真实线程并发，验证 std 登录锁的去重语义（FFI/Tauri 同路径）。
        handles.push(std::thread::spawn(move || {
            provider.translate_blocking("hello", None, "zh")
        }));
    }
    for handle in handles {
        handle.join().unwrap().unwrap();
    }
    assert_eq!(provider.transport.login_count(), 1, "并发登录必须去重");
    assert_eq!(provider.transport.translate_count(), 10);
}

#[test]
fn unauthorized_relogins_once_and_retries_once() {
    let transport = FakeTransport::new();
    // 初始登录
    transport.enqueue(Ok(login_response(3600)));
    // 第一次翻译 401
    transport.enqueue(Ok(json_response(
        401,
        "application/json",
        r#"{"error":{"message":"bad token"}}"#,
    )));
    // 强制重登
    transport.enqueue(Ok(login_response(3600)));
    // 重试成功
    transport.enqueue(Ok(sse_response(&[&delta_event("你好"), &done_event()])));
    let provider = provider(transport);

    let result = provider.translate_blocking("hi", None, "zh").unwrap();
    assert_eq!(result.text, "你好");
    assert_eq!(provider.transport.login_count(), 2);
    assert_eq!(provider.transport.translate_count(), 2);
}

#[test]
fn second_unauthorized_after_relogin_fails_without_third_login() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(json_response(401, "application/json", "{}")));
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(json_response(403, "application/json", "{}")));
    let provider = provider(transport);

    let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::Auth);
    assert_eq!(provider.transport.login_count(), 2, "只允许重登一次");
    assert_eq!(provider.transport.translate_count(), 2, "只允许重试一次");
}

#[test]
fn char_limit_enforced_on_unicode_count() {
    let transport = FakeTransport::new();
    let provider = provider(transport);

    // 10001 个 ASCII 字符 → 拒绝（不发请求）。
    let long_ascii = "a".repeat(10_001);
    let err = provider
        .translate_blocking(&long_ascii, None, "zh")
        .unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::TooLong);
    assert_eq!(provider.transport.translate_count(), 0);

    // 10001 个 CJK 字符（3 字节/字）→ 按字符数拒绝，不是字节数。
    let long_cjk = "你".repeat(10_001);
    let err = provider
        .translate_blocking(&long_cjk, None, "zh")
        .unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::TooLong);

    // 10000 个 CJK 字符通过校验（fake 返回固定 SSE）。
    provider.transport.enqueue(Ok(login_response(3600)));
    provider
        .transport
        .enqueue(Ok(sse_response(&[&delta_event("ok"), &done_event()])));
    let exactly = "你".repeat(10_000);
    let result = provider.translate_blocking(&exactly, None, "zh").unwrap();
    assert_eq!(result.text, "ok");
}

#[test]
fn upstream_5xx_maps_to_bad_gateway() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(json_response(503, "application/json", "{}")));
    let provider = provider(transport);
    let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::UpstreamBadGateway);
    // 对外 trait 错误 → BadGateway（编排层映射 503）。
    let provider_error: ProviderError = err.into();
    assert_eq!(provider_error, ProviderError::BadGateway);
}

#[test]
fn transport_timeout_maps_to_timeout() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Err(TransportError::timeout()));
    let provider = provider(transport);
    let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::Timeout);
    assert_eq!(ProviderError::from(err), ProviderError::Timeout);
}

#[test]
fn bad_json_maps_to_bad_response_without_sample_text() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(json_response(
        200,
        "application/json",
        "not-json-at-all",
    )));
    let provider = provider(transport);
    let err = provider
        .translate_blocking("ZZSECRETZZ", None, "zh")
        .unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::BadResponse);
    // 错误文案不得包含原文。
    assert!(!err.message().contains("ZZSECRETZZ"));
}

#[test]
fn empty_sse_result_is_rejected_not_faked() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(sse_response(&[&done_event()])));
    let provider = provider(transport);
    let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::EmptyResult);
    assert!(!err.message().contains("hi"));
}

#[test]
fn sse_error_event_without_text_is_rejected() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(login_response(3600)));
    transport.enqueue(Ok(sse_response(&[
        "data: {\"error\":{\"message\":\"upstream failure\"}}\n",
        &done_event(),
    ])));
    let provider = provider(transport);
    let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::BadResponse);
}

#[test]
fn unknown_target_language_fails_before_request() {
    let transport = FakeTransport::new();
    let provider = provider(transport);
    let err = provider
        .translate_blocking("hi", None, "klingon")
        .unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::UnknownLanguage);
    assert_eq!(provider.transport.translate_count(), 0);
}

#[test]
fn empty_input_rejected() {
    let transport = FakeTransport::new();
    let provider = provider(transport);
    let err = provider.translate_blocking("", None, "zh").unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::EmptyInput);
}

#[test]
fn login_failure_is_auth_error() {
    let transport = FakeTransport::new();
    transport.enqueue(Ok(json_response(500, "application/json", "{}")));
    let provider = provider(transport);
    let err = provider.translate_blocking("hi", None, "zh").unwrap_err();
    assert_eq!(err.kind(), HunyuanFailure::Auth);
}
