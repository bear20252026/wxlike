//! 原生传输：[`Transport`] 在桌面/移动端的实现。
//!
//! **不重写协议层**。鉴权头、审计标记（`X-Wxlike-Command`）、4xx/5xx 的
//! 人话文案、连接层/协议层错误分类、状态后缀解析都在 `wxlike-client` 里，
//! 这里只是把它包成异步端口：`ureq` 是阻塞的，直接调用会卡住 tokio 的
//! executor 线程（表现是发消息时界面掉帧），所以每次请求都 `spawn_blocking`。
//!
//! 实时通道（WebSocket）经 `wxlike-transport-client` 的 [`RealtimeEventSource`]
//! 接到统一的 [`EventSource`] 端口（#685）：建连/握手失败在这里显式返回
//! [`TransportError`]，由核心映射成 `RealtimeUnavailable`；移动端无长连接
//! 能力时在 `NativeCore::subscribe_events` 就被 `caps.websocket=false` 拦下，
//! 宿主改走推送 + 主动拉取。

use serde_json::{json, Value};
use wxlike_client::Http;
use wxlike_client_core::ports::{
    EventSource, Transport, TransportError, TransportRequest, TransportResponse,
};
use wxlike_transport_client::{RealtimeConfig, RealtimeEventSource};
use wxlike_types::{Deadline, SubscribeRequest};

/// 基于 `wxlike-client` 的原生传输。
///
/// token 走 [`Http`] 的**共享槽**（`enable_live_token`）：传输实例被
/// `Arc` 包着塞进 [`Ports`](wxlike_client_core::ports::Ports)，登录/刷新
/// 之后宿主拿不到 `&mut`，但 `set_token(&self)` 仍然立即生效——
/// 曾经这里是 `Arc::get_mut` 的静默失败（token 换了、请求还带旧的）。
#[derive(Clone)]
pub struct HttpTransport {
    http: Http,
}

impl std::ops::Deref for HttpTransport {
    type Target = Http;

    fn deref(&self) -> &Http {
        &self.http
    }
}

impl HttpTransport {
    /// 用服务端 base URL 构造。
    #[must_use]
    pub fn new(base: impl Into<String>) -> Self {
        let mut http = Http::new(base);
        http.enable_live_token();
        Self { http }
    }

    /// 带上已有的 bearer token。
    #[must_use]
    pub fn with_token(self, token: impl Into<String>) -> Self {
        self.http.set_live_token(Some(token.into()));
        self
    }

    /// 换 token（登录/刷新之后）。`&self`：换的是共享槽，立即对
    /// 后续所有请求生效（包括塞进 `Ports` 的那份）。
    pub fn set_token(&self, token: Option<String>) {
        self.http.set_live_token(token);
    }

    /// 当前生效的 token（诊断与测试用）。
    #[must_use]
    pub fn token(&self) -> Option<String> {
        self.http.effective_token()
    }

    /// 底层 `Http`（上传/下载这类非 JSON 通道还要用它）。
    #[must_use]
    pub fn inner(&self) -> &Http {
        &self.http
    }
}

/// 把请求体字节解成 JSON。
fn body_value(body: Option<&Vec<u8>>) -> Result<Option<Value>, TransportError> {
    match body {
        None => Ok(None),
        Some(bytes) => serde_json::from_slice(bytes)
            .map(Some)
            .map_err(|err| TransportError::Protocol(format!("请求体不是合法 JSON：{err}"))),
    }
}

/// 截止时间检查：过期就别发。
fn check_deadline(deadline: Option<Deadline>, now_ms: i64) -> Result<(), TransportError> {
    match deadline {
        Some(deadline) if deadline.expired(now_ms) => Err(TransportError::Timeout),
        _ => Ok(()),
    }
}

/// 当前 unix 毫秒。
fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl Transport for HttpTransport {
    async fn send(&self, request: TransportRequest) -> Result<TransportResponse, TransportError> {
        check_deadline(request.deadline, now_ms())?;
        let http = match &request.command {
            Some(command) => self.http.with_command(command.as_str()),
            None => self.http.clone(),
        };
        let body = body_value(request.body.as_ref())?;
        let method = request.method.as_str();
        let path = request.path.clone();
        let joined =
            tokio::task::spawn_blocking(move || http.json(method, &path, body.as_ref())).await;
        match joined {
            Ok(Ok((status, value))) => Ok(TransportResponse {
                status,
                body: value.to_string().into_bytes(),
            }),
            // 按层分类：断网/DNS/拒绝/超时归 Offline（可重试、提示网络）；
            // 响应解析/请求构造等协议错误保留 Protocol，不再一律压成 Offline
            // （否则 2xx 垃圾 JSON、方法误用会被当成断网重试）。
            Ok(Err(message)) => Err(classify_send_error(&message)),
            Err(join_error) => Err(TransportError::Protocol(format!(
                "传输线程异常：{join_error}"
            ))),
        }
    }

    async fn upload_chunk(
        &self,
        upload_id: &str,
        offset: u64,
        bytes: &[u8],
        sha256: Option<&str>,
    ) -> Result<TransportResponse, TransportError> {
        // 复用协议层 Http::upload_chunk（PUT 原始字节 + x-chunk-sha256，
        // Bearer 鉴权由 prepare 统一带上）。ureq 阻塞，放 spawn_blocking。
        let http = self.http.clone();
        let id = upload_id.to_string();
        let digest = sha256.map(str::to_string);
        let data = bytes.to_vec();
        let joined = tokio::task::spawn_blocking(move || {
            http.upload_chunk(&id, offset, &data, digest.as_deref())
        })
        .await;
        match joined {
            Ok(Ok(value)) => Ok(TransportResponse {
                status: 200,
                body: value.to_string().into_bytes(),
            }),
            Ok(Err(message)) => {
                // Http::upload_chunk 在非 2xx 时把状态码拼在错误文案末尾
                // （upload_status_error 的 `({status})`）。复用 client crate 的
                // 解析器还原成带状态的响应，交给 TransportResponse::json 按
                // 状态/code 映射领域错误，而不是一律当成可重试的网络错误。
                if let Some(status) = wxlike_client::parse_trailing_status(&message) {
                    let body = serde_json::to_vec(&json!({"error": message}))
                        .unwrap_or_else(|_| message.as_bytes().to_vec());
                    Ok(TransportResponse { status, body })
                } else {
                    Err(TransportError::Protocol(message))
                }
            }
            Err(join_error) => Err(TransportError::Protocol(format!(
                "传输线程异常：{join_error}"
            ))),
        }
    }

    async fn subscribe(
        &self,
        request: SubscribeRequest,
    ) -> Result<Box<dyn EventSource>, TransportError> {
        // 会话/类型过滤由核心 `EventSubscription` 按 `SubscribeRequest::accepts`
        // 完成，这里只负责建连并把 WS 回调流桥成统一的 `EventSource`。
        let _ = request;
        let token = self
            .http
            .effective_token()
            .ok_or_else(|| TransportError::Protocol("未登录：无法建立实时事件流".to_string()))?;
        let config = RealtimeConfig::new(self.http.base.clone(), token);
        // 建连/握手失败在此显式返回 Err（端口契约：建连失败返回 TransportError），
        // 由 `Session::subscribe` 映射成 `RealtimeUnavailable`；后台重连任务在
        // 失败路径上由 `connect` 内部停止，不会空转。
        let source = RealtimeEventSource::connect(config).await?;
        Ok(Box::new(source))
    }
}

/// 把 [`wxlike_client::Http::json`] 的错误文案映射成端口错误。
///
/// 连接层（断网/DNS/拒绝/超时）保留为 [`TransportError::Offline`]，由
/// [`TransportError::into_domain`] 统一映射成可重试的 unavailable；响应解析、
/// 请求构造等协议错误保留为 [`TransportError::Protocol`]，不再一律压成 Offline。
fn classify_send_error(message: &str) -> TransportError {
    match wxlike_client::classify_http_error(message) {
        wxlike_client::HttpErrorKind::Network => TransportError::Offline(message.to_string()),
        wxlike_client::HttpErrorKind::Protocol => TransportError::Protocol(message.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_client_core::ports::HttpMethod;

    /// PATCH 在方法字符串与请求构造上完整传递给 `Http::json`（#685）。
    #[test]
    fn patch_method_passes_through_as_patch_string() {
        // `Http::json` 接受 "PATCH"（client crate `req_write` 已支持 PATCH typestate）。
        assert_eq!(HttpMethod::Patch.as_str(), "PATCH");
        let request = TransportRequest::patch_json("/api/v1/things/1", br#"{"name":"x"}"#.to_vec());
        assert_eq!(request.method, HttpMethod::Patch);
        assert_eq!(request.method.as_str(), "PATCH");
        assert_eq!(request.content_type.as_deref(), Some("application/json"));
    }

    /// 非法 JSON / 请求构造错误必须映射为 Protocol，而不是 Offline。
    #[test]
    fn invalid_json_is_protocol_not_offline() {
        let message = "PATCH /api/v1/things/1: 响应体不是合法 JSON（HTTP 200）：expected value at line 1 column 1";
        match classify_send_error(message) {
            TransportError::Protocol(detail) => {
                assert!(detail.contains("响应体不是合法 JSON"), "{detail}");
            }
            other => panic!("非法 JSON 必须映射为 Protocol，实际：{other:?}"),
        }
        match classify_send_error("GET /api/x: 读方法不该有 body") {
            TransportError::Protocol(_) => {}
            other => panic!("方法/body 误用必须是 Protocol，实际：{other:?}"),
        }
    }

    /// 真实网络失败（连接层标记）仍映射为 Offline。
    #[test]
    fn real_network_failure_stays_offline() {
        for message in [
            "GET /api/x: Connection Failed: Connect error: connection refused (os error 111)",
            "GET /api/x: Connection Failed: DNS failed",
            "GET /api/x: Connection Failed: Connect error: timed out",
            "GET /api/x: Connection Failed: connection failed",
        ] {
            match classify_send_error(message) {
                TransportError::Offline(detail) => assert_eq!(detail, message),
                other => panic!("网络故障必须是 Offline：{message} -> {other:?}"),
            }
        }
    }

    /// 分片上传的状态后缀解析复用 client crate 的共享辅助。
    #[test]
    fn upload_status_suffix_reuses_client_helper() {
        assert_eq!(
            wxlike_client::parse_trailing_status("boom (409)"),
            Some(409)
        );
        assert_eq!(
            wxlike_client::parse_trailing_status("server error (500)"),
            Some(500)
        );
        assert_eq!(wxlike_client::parse_trailing_status("no suffix"), None);
    }
}
