//! `wxlike-push` — WP-06 system push: notify a user's *devices* that messages
//! exist while the app is not connected.
//!
//! Two hard rules shape this crate:
//!
//! 1. **The payload never contains message content.** Chat bodies are E2EE
//!    (WP-12); a push notification would bypass that entirely. So
//!    [`PushPayload`] is a closed struct with only *who* and *where* — there is
//!    no field that could hold a body, by construction rather than by policy.
//! 2. **No provider secrets in code.** [`FcmProvider::from_env`] reads
//!    credentials from the environment and returns `None` without them; the
//!    server then falls back to [`NoopProvider`]. Nothing here can "work" with
//!    baked-in credentials.
//!
//! APNs: [`ApnsProvider`] signs the ES256 provider token in-process and
//! delivers over HTTP/2 through the system `curl` binary (the offline crate
//! cache has no `h2`). Credentials come only from `WXLIKE_APNS_*`; without
//! them iOS devices route to [`NoopProvider`] until the deployment supplies a
//! real Apple key.

pub mod aggregator;
pub mod apns;
pub use aggregator::{
    should_notify, AggregatedPush, AggregatingDispatchHook, Aggregator, MuteLevel, MuteRule,
    MuteRuleDirectory, PendingPush, AGGREGATION_WINDOW_MS,
};
pub use apns::{
    ApnsProvider, APNS_CURL_BIN_ENV, APNS_ENDPOINT_ENV, APNS_KEY_ID_ENV, APNS_KEY_P8_ENV,
    APNS_KEY_PATH_ENV, APNS_TEAM_ID_ENV, APNS_TOPIC_ENV,
};

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use wxlike_core::Envelope;

/// What a provider receives. Deliberately tiny: `from_user` is all a
/// notification badge needs ("alice 发来一条消息"), and `conv_id` lets the
/// client decide whether to surface it. No message body, ever.
#[derive(serde::Serialize, Debug, Clone, PartialEq, Eq)]
pub struct PushPayload {
    pub from_user: String,
    pub conv_id: String,
    /// P3 聚合摘要：窗口内折叠的消息条数。单条实时推送为 `None`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
}

impl PushPayload {
    /// Builds the notification payload for an envelope. The envelope's body
    /// is intentionally *not* reachable from here — see the crate docs.
    pub fn of(env: &Envelope) -> Self {
        Self {
            from_user: env.sender.clone(),
            conv_id: env.conv_id.clone(),
            count: None,
        }
    }
}

/// A push transport. `send` must be idempotent from the caller's perspective:
/// delivery is best-effort and retried on the next message, never guaranteed.
#[async_trait::async_trait]
pub trait PushProvider: Send + Sync + 'static {
    async fn send(&self, device_token: &str, payload: &PushPayload) -> anyhow::Result<()>;
}

/// Does nothing, counts sends. The default provider (and handy in tests:
/// "离线时被调用、在线时不被调用" is asserted against this counter).
pub struct NoopProvider {
    sends: AtomicUsize,
}

impl NoopProvider {
    pub fn new() -> Self {
        Self {
            sends: AtomicUsize::new(0),
        }
    }

    pub fn sends(&self) -> usize {
        self.sends.load(Ordering::SeqCst)
    }
}

impl Default for NoopProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl PushProvider for NoopProvider {
    async fn send(&self, _device_token: &str, _payload: &PushPayload) -> anyhow::Result<()> {
        self.sends.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// FCM (HTTP v1)
// ---------------------------------------------------------------------------

/// Environment variables read by [`FcmProvider::from_env`]:
///
/// * `WXLIKE_FCM_PROJECT_ID` — the Firebase project the message targets.
/// * `WXLIKE_FCM_ACCESS_TOKEN` — a valid OAuth2 access token with scope
///   `https://www.googleapis.com/auth/firebase.messaging`. Token *refresh*
///   (service-account JWT exchange) is a deployment concern: a sidecar or
///   wrapper refreshes it into the environment/secret store, because baking
///   the refresh flow here would mean embedding private-key JWT signing for
///   no verifiable gain offline.
pub const FCM_PROJECT_ENV: &str = "WXLIKE_FCM_PROJECT_ID";
pub const FCM_TOKEN_ENV: &str = "WXLIKE_FCM_ACCESS_TOKEN";

/// 单次 FCM 请求的总超时（连接 + TLS 握手 + 响应），避免慢网络把推送任务挂死。
const FCM_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// 错误响应体最多读取的字节数，防止对端返回超大 body 撑爆内存。
const FCM_MAX_RESPONSE_BODY: usize = 64 * 1024;

/// hyper legacy client 使用的连接器：`http://` 走明文 TCP（本地测试），
/// `https://` 走 tokio-rustls（真实 FCM）。客户端在 [`FcmProvider`] 内复用，
/// 连接池跨请求保持，避免每次推送重新 TCP+TLS 握手。
#[derive(Clone)]
struct FcmConnector {
    tls: Arc<tokio_rustls::TlsConnector>,
    /// 仅 `#[cfg(test)]` 本地回环测试置 `true`：允许显式 `http://` 明文（且限回环、
    /// 显式端口）。生产 `build_client` 恒为 `false`，任何 `http`/未知 scheme 都 fail-closed。
    allow_plaintext: bool,
}

/// 判定主机是否为回环地址（含 `localhost` 与 `[::1]`），用于测试明文 seam 收口。
fn is_loopback_host(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    if h.eq_ignore_ascii_case("localhost") {
        return true;
    }
    h.parse::<std::net::IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// FCM URI scheme 校验：生产仅放行 `https`（默认 443）。`allow_plaintext` 仅测试
/// seam 开启，且 `http` 必须是回环主机 + 显式端口，绝不默认 80 明文（issue #653 问题 8）。
/// 返回 `(use_tls, port)`。
fn classify_fcm_scheme(
    scheme: &str,
    host: &str,
    port: Option<u16>,
    allow_plaintext: bool,
) -> Result<(bool, u16), std::io::Error> {
    match scheme {
        "https" => Ok((true, port.unwrap_or(443))),
        "http" if allow_plaintext && is_loopback_host(host) => {
            let explicit = port.ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "plaintext http FCM test endpoint requires an explicit port",
                )
            })?;
            Ok((false, explicit))
        }
        other => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("FCM only allows https; rejected scheme '{other}'"),
        )),
    }
}

/// 生产（非测试明文 seam）要求根证书库非空；测试 seam 仅走明文回环，不依赖信任锚。
fn root_store_allowed(roots: &rustls::RootCertStore, allow_plaintext: bool) -> bool {
    allow_plaintext || !roots.is_empty()
}

/// 明文 / TLS 两种底层流的统一枚举，供 hyper-util 的 `TokioIo` 包装。
enum IoStream {
    Plain(tokio::net::TcpStream),
    /// TLS 流体积远大于明文 TcpStream；装箱避免整个枚举随 TLS 状态膨胀
    /// （clippy::large_enum_variant）。
    Tls(Box<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>),
}

impl tokio::io::AsyncRead for IoStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            IoStream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            IoStream::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl tokio::io::AsyncWrite for IoStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            IoStream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            IoStream::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            IoStream::Plain(s) => Pin::new(s).poll_flush(cx),
            IoStream::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            IoStream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            IoStream::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

impl hyper_util::client::legacy::connect::Connection for IoStream {
    fn connected(&self) -> hyper_util::client::legacy::connect::Connected {
        hyper_util::client::legacy::connect::Connected::new()
    }
}

impl tower_service::Service<hyper::Uri> for FcmConnector {
    type Response = hyper_util::rt::TokioIo<IoStream>;
    type Error = std::io::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        // 自建连接器不维护就绪池，始终可发起新连接。
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, uri: hyper::Uri) -> Self::Future {
        let tls = self.tls.clone();
        let allow_plaintext = self.allow_plaintext;
        Box::pin(async move {
            // 缺 scheme 不再静默回退 https；严格校验，拒绝 http 与未知 scheme。
            let scheme = uri.scheme_str().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "FCM URI missing scheme; only https is allowed",
                )
            })?;
            let host = uri
                .host()
                .ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing host in FCM URI")
                })?
                .to_string();
            let (use_tls, port) =
                classify_fcm_scheme(scheme, &host, uri.port_u16(), allow_plaintext)?;
            let addr = format!("{host}:{port}");
            let tcp = tokio::net::TcpStream::connect(&addr).await?;
            let stream = if use_tls {
                let server_name = rustls::pki_types::ServerName::try_from(host).map_err(|e| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string())
                })?;
                let tls_stream = tls
                    .connect(server_name, tcp)
                    .await
                    .map_err(std::io::Error::other)?;
                IoStream::Tls(Box::new(tls_stream))
            } else {
                IoStream::Plain(tcp)
            };
            Ok(hyper_util::rt::TokioIo::new(stream))
        })
    }
}

type FcmHttpClient =
    hyper_util::client::legacy::Client<FcmConnector, http_body_util::Full<bytes::Bytes>>;

impl FcmConnector {
    /// 构建生产复用的 hyper client（仅 https）；TLS 配置失败或根证书库为空时返回
    /// `None`（调用方回退 Noop，绝不带空信任锚发起 https）。
    fn build_client() -> Option<FcmHttpClient> {
        Self::build_client_with(false)
    }

    /// 测试专用：允许回环明文 http（`allow_plaintext=true`），用于本地 wire 格式测试。
    #[cfg(test)]
    fn build_test_client() -> FcmHttpClient {
        Self::build_client_with(true).expect("build test FCM HTTP client")
    }

    fn build_client_with(allow_plaintext: bool) -> Option<FcmHttpClient> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut roots = rustls::RootCertStore::empty();
        let native = rustls_native_certs::load_native_certs();
        roots.add_parsable_certificates(native.certs);
        // 生产路径根证书库为空必须 fail-closed：没有信任锚不得构建 https 客户端。
        if !root_store_allowed(&roots, allow_plaintext) {
            eprintln!("[push] FCM root certificate store is empty; FCM disabled (fail-closed)");
            return None;
        }
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .ok()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let tls = Arc::new(tokio_rustls::TlsConnector::from(Arc::new(config)));
        let connector = FcmConnector {
            tls,
            allow_plaintext,
        };
        Some(
            hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
                .pool_max_idle_per_host(8)
                .build(connector),
        )
    }
}

/// Firebase Cloud Messaging over the HTTP v1 API.
pub struct FcmProvider {
    project_id: String,
    access_token: String,
    /// Injectable so tests can point at a local server instead of Google.
    endpoint: String,
    /// 复用的 HTTP(S) 客户端（连接池 + 超时）。
    client: FcmHttpClient,
}

impl FcmProvider {
    /// `None` when credentials are absent — callers substitute
    /// [`NoopProvider`], per the task book's fallback rule.
    pub fn from_env() -> Option<Self> {
        let project_id = std::env::var(FCM_PROJECT_ENV).ok()?;
        let access_token = std::env::var(FCM_TOKEN_ENV).ok()?;
        if project_id.trim().is_empty() || access_token.trim().is_empty() {
            return None;
        }
        let client = FcmConnector::build_client()?;
        Some(Self {
            project_id,
            access_token,
            endpoint: "https://fcm.googleapis.com/v1/projects".to_string(),
            client,
        })
    }

    #[cfg(test)]
    fn with_endpoint(project_id: &str, access_token: &str, endpoint: String) -> Self {
        let client = FcmConnector::build_test_client();
        Self {
            project_id: project_id.to_string(),
            access_token: access_token.to_string(),
            endpoint,
            client,
        }
    }

    fn url_of(&self) -> String {
        format!(
            "{}/{}/messages:send",
            self.endpoint.trim_end_matches('/'),
            self.project_id
        )
    }

    /// The exact JSON POSTed: a data-only message with the payload fields —
    /// no `notification.body` content beyond the sender identity, no message
    /// text.
    fn request_body(device_token: &str, payload: &PushPayload) -> serde_json::Value {
        serde_json::json!({
            "message": {
                "token": device_token,
                "android": { "priority": "high" },
                "data": {
                    "from_user": payload.from_user,
                    "conv_id": payload.conv_id,
                }
            }
        })
    }
}

#[async_trait::async_trait]
impl PushProvider for FcmProvider {
    async fn send(&self, device_token: &str, payload: &PushPayload) -> anyhow::Result<()> {
        // 整体超时覆盖连接/TLS/发送/响应头/响应体读取全过程：旧实现只 timeout
        // `client.request`，慢响应体读取不受限，可长期挂住推送任务（issue #653 问题 8）。
        match tokio::time::timeout(FCM_REQUEST_TIMEOUT, self.send_once(device_token, payload)).await
        {
            Ok(result) => result,
            Err(_) => anyhow::bail!(
                "fcm request timed out after {}s",
                FCM_REQUEST_TIMEOUT.as_secs()
            ),
        }
    }
}

impl FcmProvider {
    async fn send_once(&self, device_token: &str, payload: &PushPayload) -> anyhow::Result<()> {
        use http_body_util::BodyExt as _;

        let req = hyper::Request::builder()
            .method(hyper::Method::POST)
            .uri(self.url_of())
            .header("Authorization", format!("Bearer {}", self.access_token))
            .header("Content-Type", "application/json; charset=UTF-8")
            .body(http_body_util::Full::new(bytes::Bytes::from(
                serde_json::to_vec(&Self::request_body(device_token, payload))?,
            )))?;
        let resp = self.client.request(req).await?;
        let status = resp.status();
        // 有界读取响应体：错误体最多保留 FCM_MAX_RESPONSE_BODY 字节用于日志，
        // 成功响应读完即可复用连接；超大 body 提前停止，不整包进内存。
        let mut body = resp.into_body();
        let mut buf = Vec::new();
        while let Some(frame) = body.frame().await {
            let frame = frame?;
            if let Some(data) = frame.data_ref() {
                buf.extend_from_slice(data);
                if buf.len() > FCM_MAX_RESPONSE_BODY {
                    break;
                }
            }
        }
        if !status.is_success() {
            anyhow::bail!("fcm returned {status}: {}", String::from_utf8_lossy(&buf));
        }
        Ok(())
    }
}

/// Legacy single-provider selector: FCM when the environment has credentials,
/// [`NoopProvider`] otherwise. Real dispatch uses [`DispatchHook::from_env`],
/// which routes Android devices to FCM and iOS devices to APNs.
pub fn provider_from_env() -> std::sync::Arc<dyn PushProvider> {
    match FcmProvider::from_env() {
        Some(fcm) => std::sync::Arc::new(fcm),
        None => std::sync::Arc::new(NoopProvider::new()),
    }
}

/// Per-platform providers resolved from the environment. Any missing
/// credential pair leaves that platform on the default provider (Noop/FCM),
/// never on a fabricated success.
pub fn platform_providers_from_env() -> (
    std::sync::Arc<dyn PushProvider>,
    std::collections::HashMap<String, std::sync::Arc<dyn PushProvider>>,
) {
    let mut by_platform: std::collections::HashMap<String, std::sync::Arc<dyn PushProvider>> =
        std::collections::HashMap::new();
    let fcm =
        FcmProvider::from_env().map(|p| std::sync::Arc::new(p) as std::sync::Arc<dyn PushProvider>);
    let apns = ApnsProvider::from_env()
        .map(|p| std::sync::Arc::new(p) as std::sync::Arc<dyn PushProvider>);
    let apns_voip = ApnsProvider::voip_from_env()
        .map(|p| std::sync::Arc::new(p) as std::sync::Arc<dyn PushProvider>);
    if let Some(apns) = apns {
        by_platform.insert("ios".to_string(), apns);
    }
    if let Some(apns_voip) = apns_voip {
        by_platform.insert("ios_voip".to_string(), apns_voip);
    }
    match fcm {
        Some(fcm) => {
            by_platform.insert("android".to_string(), fcm.clone());
            (fcm, by_platform)
        }
        None => (std::sync::Arc::new(NoopProvider::new()), by_platform),
    }
}

// ---------------------------------------------------------------------------
// Hub dispatch (WP-06): the bridge between "hub noticed the user is offline"
// and "every registered device got a notification".
// ---------------------------------------------------------------------------

/// Where device tokens live (implemented over the platform's `devices` table
/// by the server; tests implement it inline).
#[async_trait::async_trait]
pub trait DeviceDirectory: Send + Sync + 'static {
    /// `(platform, device_token)` pairs registered for the user.
    async fn devices_of(&self, user_id: &str) -> anyhow::Result<Vec<(String, String)>>;
}

/// Implements [`wxlike_net::OfflinePush`]: on an offline recipient, look up
/// their devices and notify each through the provider. Failures are logged,
/// never propagated — the message itself is already parked in the offline
/// store and push is strictly best-effort.
pub struct DispatchHook {
    pub directory: std::sync::Arc<dyn DeviceDirectory>,
    /// Fallback provider for platforms without a dedicated entry.
    pub provider: std::sync::Arc<dyn PushProvider>,
    /// `android` → FCM, `ios` → APNs when configured.
    pub platform_providers: std::collections::HashMap<String, std::sync::Arc<dyn PushProvider>>,
}

impl DispatchHook {
    pub fn new(
        directory: std::sync::Arc<dyn DeviceDirectory>,
        provider: std::sync::Arc<dyn PushProvider>,
    ) -> std::sync::Arc<Self> {
        Self::routed(directory, provider, std::collections::HashMap::new())
    }

    /// Build the production hook: FCM for Android, APNs for iOS, default
    /// otherwise. Missing credentials leave that platform on Noop/FCM.
    pub fn from_env(directory: std::sync::Arc<dyn DeviceDirectory>) -> std::sync::Arc<Self> {
        let (default, routes) = platform_providers_from_env();
        Self::routed(directory, default, routes)
    }

    pub fn routed(
        directory: std::sync::Arc<dyn DeviceDirectory>,
        provider: std::sync::Arc<dyn PushProvider>,
        platform_providers: std::collections::HashMap<String, std::sync::Arc<dyn PushProvider>>,
    ) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            directory,
            provider,
            platform_providers,
        })
    }

    fn provider_for(&self, platform: &str) -> &std::sync::Arc<dyn PushProvider> {
        self.platform_providers
            .get(&platform.to_ascii_lowercase())
            .unwrap_or(&self.provider)
    }

    /// 向用户全部已注册设备发送一条已决策的通知（聚合摘要与单条实时共用）。
    pub async fn dispatch_devices(
        &self,
        user_id: &str,
        payload: &PushPayload,
    ) -> anyhow::Result<usize> {
        let devices = self.directory.devices_of(user_id).await?;
        let mut sent = 0;
        for (platform, token) in devices {
            if let Err(err) = self.provider_for(&platform).send(&token, payload).await {
                eprintln!("[push] send to {user_id} on {platform} failed: {err:#}");
            } else {
                sent += 1;
            }
        }
        Ok(sent)
    }
}

#[async_trait::async_trait]
impl wxlike_net::OfflinePush for DispatchHook {
    async fn user_offline(&self, user_id: &str, env: &Envelope) {
        let devices = match self.directory.devices_of(user_id).await {
            Ok(d) => d,
            Err(err) => {
                eprintln!("[push] device lookup for {user_id} failed: {err:#}");
                return;
            }
        };
        if devices.is_empty() {
            return; // nothing registered: no push, no error
        }
        let payload = PushPayload::of(env);
        for (platform, token) in devices {
            if let Err(err) = self.provider_for(&platform).send(&token, &payload).await {
                eprintln!("[push] send to {user_id} on {platform} failed: {err:#}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_core::{MsgBody, MsgKind};

    fn env_from_alice(body_text: &str) -> Envelope {
        Envelope {
            version: wxlike_core::PROTOCOL_VERSION,
            conv_id: "d-a~b".into(),
            sender: "alice".into(),
            to: vec!["bob".into()],
            seq: 1,
            kind: MsgKind::Text,
            body: MsgBody::Text(body_text.into()),
            sent_at_ms: 42,
            msg_id: [9; 16],
            quote_of: None,
            receipt: None,
        }
    }

    #[test]
    fn payload_carries_who_and_where_but_never_the_body() {
        let env = env_from_alice("the launch code is 0000");
        let payload = PushPayload::of(&env);
        let json = serde_json::to_string(&payload).unwrap();
        assert!(json.contains("alice"));
        assert!(
            !json.contains("launch code"),
            "message text must not leak into push payloads: {json}"
        );
        assert_eq!(payload.conv_id, "d-a~b");
    }

    #[tokio::test]
    async fn noop_provider_counts_sends_and_never_fails() {
        let provider = NoopProvider::new();
        let payload = PushPayload::of(&env_from_alice("hi"));
        for _ in 0..3 {
            provider.send("token", &payload).await.unwrap();
        }
        assert_eq!(provider.sends(), 3);
        // invalid/empty tokens are dropped by the provider side, not crashed on
        provider.send("", &payload).await.unwrap();
        assert_eq!(provider.sends(), 4);
    }

    struct PlatformDirectory;
    #[async_trait::async_trait]
    impl DeviceDirectory for PlatformDirectory {
        async fn devices_of(&self, _user_id: &str) -> anyhow::Result<Vec<(String, String)>> {
            Ok(vec![
                ("android".into(), "tok-a".into()),
                ("iOS".into(), "tok-i".into()),
                ("web".into(), "tok-w".into()),
            ])
        }
    }
    struct RecordingProvider(std::sync::Mutex<Vec<String>>);
    #[async_trait::async_trait]
    impl PushProvider for RecordingProvider {
        async fn send(&self, device_token: &str, _payload: &PushPayload) -> anyhow::Result<()> {
            self.0.lock().unwrap().push(device_token.to_string());
            Ok(())
        }
    }
    #[tokio::test]
    async fn dispatch_routes_android_ios_and_fallback_by_platform() {
        let android = Arc::new(RecordingProvider(std::sync::Mutex::new(Vec::new())));
        let ios = Arc::new(RecordingProvider(std::sync::Mutex::new(Vec::new())));
        let fallback = Arc::new(RecordingProvider(std::sync::Mutex::new(Vec::new())));
        let mut routes: std::collections::HashMap<String, Arc<dyn PushProvider>> =
            std::collections::HashMap::new();
        routes.insert("android".into(), android.clone());
        routes.insert("ios".into(), ios.clone());
        let hook = DispatchHook::routed(Arc::new(PlatformDirectory), fallback.clone(), routes);
        let payload = PushPayload::of(&env_from_alice("hi"));
        assert_eq!(hook.dispatch_devices("bob", &payload).await.unwrap(), 3);
        assert_eq!(*android.0.lock().unwrap(), vec!["tok-a"]);
        assert_eq!(*ios.0.lock().unwrap(), vec!["tok-i"]);
        assert_eq!(*fallback.0.lock().unwrap(), vec!["tok-w"]);
    }

    #[tokio::test]
    async fn fcm_env_gating() {
        // no credentials in the test environment by default
        let had_project = std::env::var(FCM_PROJECT_ENV).ok();
        let had_token = std::env::var(FCM_TOKEN_ENV).ok();
        std::env::remove_var(FCM_PROJECT_ENV);
        std::env::remove_var(FCM_TOKEN_ENV);
        assert!(FcmProvider::from_env().is_none(), "no creds -> no provider");
        let fallback = provider_from_env();
        // fallback is the noop (provable by counting)
        let p = PushPayload::of(&env_from_alice("x"));
        fallback.send("t", &p).await.unwrap();
        // restore whatever the outer environment had
        if let Some(v) = had_project {
            std::env::set_var(FCM_PROJECT_ENV, v);
        }
        if let Some(v) = had_token {
            std::env::set_var(FCM_TOKEN_ENV, v);
        }
    }

    #[test]
    fn fcm_scheme_classifier_only_allows_https_in_production() {
        // 生产：https 默认 443，显式端口保留。
        assert_eq!(
            classify_fcm_scheme("https", "fcm.googleapis.com", None, false).unwrap(),
            (true, 443)
        );
        assert_eq!(
            classify_fcm_scheme("https", "fcm.googleapis.com", Some(8443), false).unwrap(),
            (true, 8443)
        );
        // 生产：http 与未知 scheme 一律拒绝，绝不默认 80 明文。
        assert!(classify_fcm_scheme("http", "fcm.googleapis.com", Some(80), false).is_err());
        assert!(classify_fcm_scheme("ftp", "fcm.googleapis.com", None, false).is_err());
        assert!(classify_fcm_scheme("ws", "fcm.googleapis.com", None, false).is_err());
    }

    #[test]
    fn fcm_plaintext_test_seam_is_loopback_and_explicit_port_only() {
        // 测试 seam 开启时：回环 + 显式端口才允许明文。
        assert_eq!(
            classify_fcm_scheme("http", "127.0.0.1", Some(12345), true).unwrap(),
            (false, 12345)
        );
        assert_eq!(
            classify_fcm_scheme("http", "[::1]", Some(12345), true).unwrap(),
            (false, 12345)
        );
        assert_eq!(
            classify_fcm_scheme("http", "localhost", Some(12345), true).unwrap(),
            (false, 12345)
        );
        // 非回环主机即使开 seam 也拒绝（防 seam 被误用成明文外发）。
        assert!(classify_fcm_scheme("http", "fcm.googleapis.com", Some(80), true).is_err());
        // 回环但缺显式端口：不默认 80。
        assert!(classify_fcm_scheme("http", "127.0.0.1", None, true).is_err());
        // seam 关闭时回环 http 同样拒绝。
        assert!(classify_fcm_scheme("http", "127.0.0.1", Some(12345), false).is_err());
    }

    #[test]
    fn fcm_root_store_must_be_nonempty_in_production() {
        let empty = rustls::RootCertStore::empty();
        assert!(
            !root_store_allowed(&empty, false),
            "生产空根证书库必须 fail-closed"
        );
        assert!(
            root_store_allowed(&empty, true),
            "测试明文 seam 不依赖 TLS 信任锚"
        );
    }

    #[test]
    fn fcm_request_body_never_contains_message_text() {
        let payload = PushPayload::of(&env_from_alice("secret body text"));
        let body = FcmProvider::request_body("device-token", &payload);
        let json = serde_json::to_string(&body).unwrap();
        assert!(json.contains("device-token"));
        assert!(json.contains("alice"));
        assert!(!json.contains("secret body text"));
    }

    /// The real HTTP path is exercised against a local server, so the wire
    /// format and auth header are verified without Google credentials.
    #[tokio::test]
    async fn fcm_send_posts_expected_wire_format() {
        use http_body_util::BodyExt as _;
        use hyper::service::service_fn;
        use hyper::{Request, Response};

        let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = received.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            loop {
                let (stream, _) = match listener.accept().await {
                    Ok(x) => x,
                    Err(_) => break,
                };
                let sink = sink.clone();
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(
                        hyper_util::rt::TokioIo::new(stream),
                        service_fn(move |req: Request<hyper::body::Incoming>| {
                            let sink = sink.clone();
                            async move {
                                let (parts, body) = req.into_parts();
                                let bytes = body.collect().await.unwrap().to_bytes();
                                let auth = parts
                                    .headers
                                    .get("Authorization")
                                    .and_then(|v| v.to_str().ok())
                                    .unwrap_or("")
                                    .to_string();
                                sink.lock().unwrap().push(format!(
                                    "{} {} auth={}",
                                    parts.method,
                                    parts.uri.path(),
                                    auth
                                ));
                                sink.lock()
                                    .unwrap()
                                    .push(String::from_utf8_lossy(&bytes).into_owned());
                                Ok::<_, std::convert::Infallible>(Response::new(
                                    http_body_util::Full::new(bytes::Bytes::from("{}")),
                                ))
                            }
                        }),
                    )
                    .await;
            }
        });

        let provider = FcmProvider::with_endpoint("proj", "tok-1", format!("http://{addr}"));
        let payload = PushPayload::of(&env_from_alice("never in the payload"));
        provider.send("dev-1", &payload).await.unwrap();
        server.abort();

        let log = received.lock().unwrap().join("\n");
        assert!(log.contains("POST /proj/messages:send"));
        assert!(log.contains("auth=Bearer tok-1"));
        assert!(log.contains("\"from_user\":\"alice\""));
        assert!(!log.contains("never in the payload"));
    }
}
