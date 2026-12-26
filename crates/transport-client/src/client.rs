//! Client: one long-lived bidirectional stream to a hub, with identity.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Context as _;
use tokio::sync::Mutex;
use wxlike_core::Envelope;

use crate::framing;
use crate::wire::{WireFrame, CAP_RESUME, PROTOCOL_V3};

#[derive(Clone)]
pub struct Client {
    send: Arc<Mutex<quinn::SendStream>>,
    recv: Arc<Mutex<quinn::RecvStream>>,
    /// 保留连接句柄：读 RTT 与存活状态，喂给自适应心跳
    /// （`crate::heartbeat`）。流本身不足以判断"连接是否还活着"。
    conn: quinn::Connection,
    pub user_id: String,
}

impl Client {
    /// Production constructor (WP-12): connects with trust-on-first-use and
    /// pins the server certificate fingerprint in `pins_path`.
    ///
    /// 第二个参数是**凭据**（HTTP 登录拿到的 token），不是 `user_id`：
    /// 身份由服务端解析后通过 v3 `HelloAck` + `Auth` 告知（issue #3）。
    /// `device_id` 是 v3 `ClientHello` 里由设备认领的稳定 id（桌面传
    /// `desktop-tauri`，与设备治理/E2EE 使用的设备标识一致）。
    pub async fn connect_verified(
        server_addr: SocketAddr,
        server_name: &str,
        token: impl Into<String>,
        device_id: impl Into<String>,
        pins_path: impl AsRef<std::path::Path>,
    ) -> anyhow::Result<Self> {
        let conn = crate::transport::connect_tofu(server_addr, server_name, pins_path).await?;
        Self::hello(conn, token.into(), device_id.into()).await
    }

    /// Lab constructor: skips certificate verification.
    ///
    /// **只在 cargo feature `insecure-lab` 打开时才存在**——那是 `--insecure-lab`
    /// 开关在库侧的落地（库没有 CLI）。生产代码请用
    /// [`Client::connect_verified`]（TOFU + 证书固定）。
    #[cfg(feature = "insecure-lab")]
    pub async fn connect(
        server_addr: SocketAddr,
        server_name: &str,
        user_id: impl Into<String>,
    ) -> anyhow::Result<Self> {
        let conn = crate::transport::connect_insecure(server_addr, server_name).await?;
        Self::hello(conn, user_id.into(), "lab-device".to_string()).await
    }

    /// **生产重连**：带退避重试，且每次都走 TOFU + 证书固定。
    ///
    /// 之前的生产重连助手 `connect_retry` 内部调的是跳过校验的 `connect`——
    /// 重连路径比首次连接更容易被中间人利用（攻击者只要让首次连接失败、
    /// 在重连时出现即可）。所以这里单独开一个"verified + 重试"的入口，
    /// 而不是给旧函数加参数。
    pub async fn connect_retry_verified(
        server_addr: SocketAddr,
        server_name: &str,
        token: &str,
        device_id: &str,
        pins_path: impl AsRef<std::path::Path>,
        deadline: std::time::Duration,
    ) -> anyhow::Result<Self> {
        Self::retry_with(
            deadline,
            |addr, name: String| {
                let pins = pins_path.as_ref().to_path_buf();
                let token = token.to_string();
                let device = device_id.to_string();
                async move { Self::connect_verified(addr, &name, token, device, pins).await }
            },
            server_addr,
            server_name,
        )
        .await
    }

    /// 实验室用的重连（跳过校验）。**不要在生产调用**——用
    /// [`Client::connect_retry_verified`]。
    ///
    /// 与 [`Client::connect`] 一样，只在 feature `insecure-lab` 打开时存在。
    #[cfg(feature = "insecure-lab")]
    #[doc(hidden)]
    pub async fn connect_retry_insecure(
        server_addr: SocketAddr,
        server_name: &str,
        user_id: &str,
        deadline: std::time::Duration,
    ) -> anyhow::Result<Self> {
        Self::retry_with(
            deadline,
            |addr, name: String| {
                let user = user_id.to_string();
                async move { Self::connect(addr, &name, user).await }
            },
            server_addr,
            server_name,
        )
        .await
    }

    async fn retry_with<F, Fut>(
        deadline: std::time::Duration,
        attempt_fn: F,
        server_addr: SocketAddr,
        server_name: &str,
    ) -> anyhow::Result<Self>
    where
        F: Fn(SocketAddr, String) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<Self>>,
    {
        let started = std::time::Instant::now();
        let mut backoff = std::time::Duration::from_millis(200);
        loop {
            let attempt = tokio::time::timeout(
                backoff * 4,
                attempt_fn(server_addr, server_name.to_string()),
            )
            .await;
            if let Some(result) = Self::classify_attempt(attempt) {
                return result;
            }
            if started.elapsed() >= deadline {
                anyhow::bail!("could not reconnect to {server_addr} within {:?}", deadline);
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(std::time::Duration::from_secs(2));
        }
    }

    /// 归类一次重连尝试：成功或终态凭据错误立即返回（`Some`）；可重试错误与
    /// 超时返回 `None`，由调用方退避后继续。
    fn classify_attempt<T, E>(
        attempt: Result<Result<T, anyhow::Error>, E>,
    ) -> Option<anyhow::Result<T>> {
        match attempt {
            Ok(Ok(client)) => Some(Ok(client)),
            Ok(Err(err)) => {
                let msg = err.to_string();
                // 终态凭据拒绝：重试到 deadline 也不会变好，立即失败，
                // 避免对无效凭据空转重连（issue #638 P1-6）。
                if msg.contains("credential rejected") || msg.contains("invalid credential") {
                    return Some(Err(anyhow::anyhow!("{msg}")));
                }
                tracing::debug!("reconnect attempt failed: {err:#}");
                None
            }
            Err(_) => {
                tracing::debug!("reconnect attempt timed out");
                None
            }
        }
    }

    /// 握手：v3 `ClientHello{device_id, protocol:3, caps:Resume}` → `Hello{token}`，
    /// 收齐 `HelloAck` + `Auth` 后才返回 `Client`，确保 `user_id` 已由服务端确认。
    ///
    /// 服务端只接受这一条 v3 握手路径；旧 `Hello` 直连会被 `HelloReject` 拒绝。
    async fn hello(
        conn: quinn::Connection,
        token: String,
        device_id: String,
    ) -> anyhow::Result<Self> {
        let (mut send, mut recv) = conn.open_bi().await.context("open control stream")?;
        // QUIC streams are lazy: the server only sees the stream once data
        // arrives. ClientHello materializes the stream and declares v3.
        let frames = [
            WireFrame::ClientHello {
                device_id,
                protocol: PROTOCOL_V3,
                caps: CAP_RESUME,
            },
            WireFrame::Hello { token },
        ];
        for frame in &frames {
            framing::write_frame(&mut send, &frame.to_bytes()?)
                .await
                .context("send v3 hello")?;
        }

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
        let user_id = loop {
            let frame = tokio::time::timeout_at(deadline, framing::read_frame(&mut recv))
                .await
                .context("await v3 auth timed out (认证失败时服务端会直接关连接)")?
                .context("read v3 auth")?;
            match WireFrame::from_bytes(&frame)? {
                WireFrame::HelloAck { .. } => continue,
                WireFrame::Auth { user_id, .. } => break user_id,
                WireFrame::HelloReject { reason } => {
                    anyhow::bail!("credential rejected: {reason}")
                }
                other => anyhow::bail!("expected v3 Auth, got {other:?}"),
            }
        };

        Ok(Self {
            send: Arc::new(Mutex::new(send)),
            recv: Arc::new(Mutex::new(recv)),
            conn,
            user_id,
        })
    }

    /// Back-compat constructor used by the broadcast-hub tests/examples.
    ///
    /// 同样只在 feature `insecure-lab` 打开时存在：它跳过证书校验。
    #[cfg(feature = "insecure-lab")]
    pub async fn connect_anonymous(
        server_addr: SocketAddr,
        server_name: &str,
    ) -> anyhow::Result<Self> {
        let conn = crate::transport::connect_insecure(server_addr, server_name).await?;
        let (mut send, recv) = conn.open_bi().await.context("open control stream")?;
        framing::write_frame(&mut send, &WireFrame::Ping.to_bytes()?)
            .await
            .context("materialize stream")?;
        Ok(Self {
            send: Arc::new(Mutex::new(send)),
            recv: Arc::new(Mutex::new(recv)),
            conn,
            user_id: String::new(),
        })
    }

    /// 喂一条心跳观测给自适应策略，返回**下一次**该采样的间隔。
    ///
    /// `crates/net` 不自己起定时器：要算的就是"多久采一次"，自己调度会形成
    /// 循环依赖。调用方（客户端的维护线程）按返回的间隔下次再来即可。
    pub fn sample_heartbeat(&self) -> std::time::Duration {
        let sample = match self.conn.close_reason() {
            None => crate::heartbeat::HeartSample::ok(self.conn.rtt().as_millis() as u64),
            // 连接已经关了：按超时失败处理，让策略回落到最短间隔
            Some(_) => crate::heartbeat::HeartSample::failed(true),
        };
        crate::heartbeat::Heartbeat::current().record(sample)
    }

    /// 发一次心跳。
    ///
    /// 服务端在收到 `Ping` 时会顺带复查凭据（`HubAuthenticator::is_revoked`），
    /// 所以这个函数也是"吊销能不能踢掉长连接"的触发点。客户端的维护线程
    /// 按 [`Client::sample_heartbeat`] 给出的间隔调它即可。
    pub async fn ping(&self) -> anyhow::Result<()> {
        let mut s = self.send.lock().await;
        framing::write_frame(&mut *s, &WireFrame::Ping.to_bytes()?).await?;
        Ok(())
    }

    /// 当前连接是否还活着。
    pub fn is_alive(&self) -> bool {
        self.conn.close_reason().is_none()
    }

    /// 平滑 RTT（毫秒）。没连上时是 0。
    pub fn rtt_ms(&self) -> u64 {
        self.conn.rtt().as_millis() as u64
    }

    pub async fn send(&self, env: &Envelope) -> anyhow::Result<()> {
        self.send_frame(&WireFrame::Msg(env.clone())).await
    }

    /// v3 控制面订阅：声明本连接关心的 scope（如 `conv:*`）。
    /// 所有连接都是 v3，控制帧与内容帧共用同一条双向流。
    pub async fn subscribe(&self, scopes: Vec<String>) -> anyhow::Result<()> {
        self.send_frame(&WireFrame::Subscribe { scopes }).await
    }

    /// v3 断线续传：按会话通知服务端本地已见的最高 seq，由服务端补发缺口。
    pub async fn resume(&self, conv_id: &str, cursor: u64) -> anyhow::Result<()> {
        self.send_frame(&WireFrame::Resume {
            conv_id: conv_id.to_string(),
            cursor,
        })
        .await
    }

    async fn send_frame(&self, frame: &WireFrame) -> anyhow::Result<()> {
        let bytes = frame.to_bytes()?;
        let mut s = self.send.lock().await;
        framing::write_frame(&mut *s, &bytes).await?;
        Ok(())
    }

    /// Await the next envelope relayed by the hub.
    pub async fn next_envelope(&self) -> anyhow::Result<Envelope> {
        let mut r = self.recv.lock().await;
        loop {
            let frame = framing::read_frame(&mut *r).await?;
            match WireFrame::from_bytes(&frame)? {
                WireFrame::Msg(env) => return Ok(env),
                WireFrame::Ping => continue,
                // 会话中途收到 HelloReject = 凭据被吊销/拒绝，必须上抛让调用方
                // 重连或失败；旧实现 `continue` 会把它吞掉导致客户端永久空等。
                WireFrame::HelloReject { reason } => {
                    anyhow::bail!("server rejected hello: {reason}");
                }
                // 所有连接都是 v3；握手/控制帧不是业务信封，跳过而不是当消息上抛。
                _ => continue,
            }
        }
    }
}
