//! 出站回调投递：签名、固定 IP 解析、状态码分流与一次性结论。

use super::*;

/// 出站回调的共享令牌头（与 `wxlike_platform::video_refs::CALLBACK_TOKEN_HEADER` 同值）。
pub const CALLBACK_TOKEN_HEADER: &str = "x-wxlike-video-token";

/// 回调体：作业号 + 结果。平台侧拿到这一份就能把消息里的视频引用补齐。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CallbackBody {
    /// 作业号（== video_id）
    pub job_id: String,
    pub state: JobState,
    pub result: Option<Ingested>,
    pub attempts: u32,
    pub updated_at: i64,
}

impl CallbackBody {
    /// 从作业构造回调体。
    pub fn from_job(job: &Job) -> Self {
        Self {
            job_id: job.job_id.clone(),
            state: job.state,
            result: job.result.clone(),
            attempts: job.attempts,
            updated_at: job.updated_at,
        }
    }
}

/// 一次出站回调的结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// 2xx，别再发了
    Delivered,
    /// 对端限流：**不烧尝试次数**
    Throttled,
    /// 值得再试（网络/超时/5xx）
    Retryable(String),
    /// 别再试了（4xx：对端明确拒绝）
    Permanent(String),
}

/// 从 URL 里取小写 host（只用于 PinnedResolver 的 host 断言）。
fn url_host(url: &str) -> String {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = authority
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(authority);
    host.trim_matches(['[', ']']).to_ascii_lowercase()
}

/// 只返回预解析地址的 ureq resolver。
///
/// 校验时解析过一遍，connector 这里不允许再查 DNS：URI host 必须和校验时的
/// host 一致，返回的地址只能是校验通过的 IP 列表。
#[derive(Debug)]
struct PinnedResolver {
    host: String,
    addrs: Vec<std::net::IpAddr>,
}

impl ureq::unversioned::resolver::Resolver for PinnedResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let host = uri.host().unwrap_or_default().trim_matches(['[', ']']);
        if !host.eq_ignore_ascii_case(&self.host) {
            return Err(ureq::Error::HostNotFound);
        }
        let port = uri
            .port_u16()
            .unwrap_or(if uri.scheme_str() == Some("https") {
                443
            } else {
                80
            });
        let mut out = <Self as ureq::unversioned::resolver::Resolver>::empty(self);
        for ip in &self.addrs {
            if out.try_push(std::net::SocketAddr::new(*ip, port)).is_err() {
                break;
            }
        }
        if out.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(out)
    }
}

/// 阻塞 IO 的分类结果（小枚举：把 `ureq::Error` 直接带回 `Result` 的
/// `Err` 变体是 272 字节，clippy 会拦，而且调用方本来也不需要整个错误结构）。
enum Sent {
    /// 对端回的状态码（含 ureq 当作错误返回的 4xx/5xx）
    Status(u16),
    /// 地址本身不可能对（协议不认识 / URL 看不懂）
    Unusable(String),
    /// 这次没连通（DNS、连接被拒、超时）
    Transport(String),
}

/// 发一次回调（不带令牌；测试与内部调用用）。
pub async fn deliver_callback(url: &str, body: &CallbackBody) -> Delivery {
    deliver_callback_signed(url, body, None).await
}

/// 发一次回调，带上服务间共享令牌。
///
/// 平台侧的 `/api/video/callback` 是"未配置令牌 = 接口关闭"，所以视频侧不带
/// 这个头的话，配了令牌的部署里回调永远是 401——两边必须成对配置
/// （`WXLIKE_VIDEO_CALLBACK_TOKEN`）。
pub async fn deliver_callback_signed(
    url: &str,
    body: &CallbackBody,
    token: Option<&str>,
) -> Delivery {
    deliver_callback_signed_to(url, body, token, &[]).await
}

/// 固定连接地址的回调发送。`pinned` 为空时退回系统 DNS（仅测试/内部调用）；
/// 生产 worker 必须传 [`crate::CallbackPolicy::resolve`] 的结果。
pub async fn deliver_callback_signed_to(
    url: &str,
    body: &CallbackBody,
    token: Option<&str>,
    pinned: &[std::net::IpAddr],
) -> Delivery {
    let json = match serde_json::to_string(body) {
        Ok(json) => json,
        Err(err) => return Delivery::Permanent(format!("serialize callback: {err}")),
    };
    let url = url.to_string();
    let token = token.map(str::to_string);
    let pinned = pinned.to_vec();
    let sent =
        tokio::task::spawn_blocking(move || send_callback_blocking(url, json, token, pinned)).await;
    match sent {
        Err(err) => Delivery::Retryable(format!("callback task: {err}")),
        Ok(Err(err)) => Delivery::Retryable(err),
        Ok(Ok(Sent::Unusable(message))) => Delivery::Permanent(message),
        Ok(Ok(Sent::Transport(message))) => Delivery::Retryable(message),
        Ok(Ok(Sent::Status(status))) => classify_status(status),
    }
}

fn send_callback_blocking(
    url: String,
    json: String,
    token: Option<String>,
    pinned: Vec<std::net::IpAddr>,
) -> Result<Sent, String> {
    let host = url_host(&url);
    // ureq 3：超时是 agent 级配置（顺带白拿连接池），body 用 `send()`。
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(CALLBACK_TIMEOUT_MS)))
        // 4xx/5xx 不当错误：状态码要交给 `classify_status` 分流
        // （429 是限流、5xx 才重试），当成错误就分不出来了。
        .http_status_as_error(false)
        // **不跟随重定向**（issue #8）：跟随等于把"目标白名单"交给对端决定。
        // ureq 2 对 POST 本来就不跟；3 默认会跟（还把 POST 改成 GET），
        // 所以这里显式关掉，顺便让 3xx 落回 `classify_status` 的永久档。
        .max_redirects(0)
        // 出站回调不能吃环境里的 HTTP(S)_PROXY：代理会自己解析目标，
        // 我们固定的 IP/白名单就失效了。回调要么直连，要么显式配置。
        .proxy(None)
        .build();
    let agent: ureq::Agent = if pinned.is_empty() {
        config.into()
    } else {
        ureq::Agent::with_parts(
            config,
            ureq::unversioned::transport::DefaultConnector::default(),
            PinnedResolver {
                host,
                addrs: pinned,
            },
        )
    };
    let mut request = agent.post(&url).header("content-type", "application/json");
    if let Some(token) = token.as_deref() {
        request = request.header(CALLBACK_TOKEN_HEADER, token);
    }
    match request.send(json.as_str()) {
        Ok(response) => Ok(Sent::Status(response.status().as_u16())),
        Err(ureq::Error::BadUri(_)) => {
            // 配置错误重试一万次也是错的
            Ok(Sent::Unusable("callback url is unusable".to_string()))
        }
        Err(err) => Ok(Sent::Transport(format!("callback transport: {err}"))),
    }
}

/// 状态码 → 结论。
///
/// 429 单独一档是有原因的：限流不是"这条回调发不出去"，是"现在别发"。算成失败
/// 会把额度烧光，最后显示成"回调永久失败"，而实际上再等一秒就到了。
/// 3xx 判永久：ureq 不跟 POST 的重定向，对端"搬家"不是重试能解决的。
fn classify_status(status: u16) -> Delivery {
    if (200..300).contains(&status) {
        Delivery::Delivered
    } else if status == 429 {
        Delivery::Throttled
    } else if (500..600).contains(&status) {
        Delivery::Retryable(format!("callback returned {status}"))
    } else {
        Delivery::Permanent(format!("callback rejected with {status}"))
    }
}
