//! 原生传输：[`Transport`] 在桌面/移动端的实现。
//!
//! **不重写协议层**。鉴权头、审计标记（`X-Wxlike-Command`）、4xx/5xx 的
//! 人话文案都在 `wxlike-client` 里，这里只是把它包成异步端口：
//! `ureq` 是阻塞的，直接调用会卡住 tokio 的 executor 线程（表现是发消息时
//! 界面掉帧），所以每次请求都 `spawn_blocking`。
//!
//! 实时通道（WebSocket / 长连接）**不在这一层**：移动端的实时性由推送 +
//! 主动拉取承担（`crates/ffi` 的边界说明），桌面端的 WS 在 `ui/src-tauri`。
//! 这里返回一个明确的"未接入"错误，而不是假装订阅成功。

use serde_json::{json, Value};
use wxlike_client::Http;
use wxlike_client_core::ports::{
    EventSource, HttpMethod, Transport, TransportError, TransportRequest, TransportResponse,
};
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
        let method = method_text(request.method).to_string();
        let path = request.path.clone();
        let joined =
            tokio::task::spawn_blocking(move || http.json(&method, &path, body.as_ref())).await;
        match joined {
            Ok(Ok((status, value))) => Ok(TransportResponse {
                status,
                body: value.to_string().into_bytes(),
            }),
            // 连接层失败：断网、DNS、TLS、连接被拒——都归到 Offline，
            // 由 `TransportError::into_domain` 统一映射成 unavailable。
            Ok(Err(message)) => Err(TransportError::Offline(message)),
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
                // （upload_status_error 的 `({status})`）。还原成带状态的响应，
                // 交给 TransportResponse::json 按状态/code 映射领域错误，
                // 而不是一律当成可重试的网络错误。
                if let Some(status) = parse_status_suffix(&message) {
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
        _request: SubscribeRequest,
    ) -> Result<Box<dyn EventSource>, TransportError> {
        Err(TransportError::Protocol(
            "原生实时通道未在这一层接入：桌面端走 ui/src-tauri 的 WS，移动端走推送 + 拉取"
                .to_string(),
        ))
    }
}

/// 从 `upload_status_error` 文案末尾解析 `(NNN)` 状态码。
fn parse_status_suffix(message: &str) -> Option<u16> {
    let open = message.rfind('(')?;
    let close = message.rfind(')')?;
    if close <= open + 1 {
        return None;
    }
    message[open + 1..close].parse::<u16>().ok()
}

fn method_text(method: HttpMethod) -> &'static str {
    method.as_str()
}
