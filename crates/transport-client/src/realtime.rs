//! 纯客户端实时长连接：WebSocket + `Hello` 握手 + 心跳 + 断线重连。
//!
//! 给 FFI / 原生壳用：连接态与入站消息通过回调事件推给上层，上层无需轮询。
//! 本模块不依赖任何服务端 crate。

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::JoinHandle;
use wxlike_core::Envelope;
use wxlike_wire::WireFrame;

use crate::ws::{ws_url, WsClient};

/// 实时连接事件。
#[derive(Debug, Clone)]
pub enum RealtimeEvent {
    /// 握手成功，服务端确认了身份（`HelloAck`）。
    Connected { user_id: String, session_id: String },
    /// 入站消息（服务端推送的 `Msg(Envelope)`）；装箱以压低枚举体积。
    Message(Box<Envelope>),
    /// 连接断开（之后会按退避重连）。
    Disconnected { reason: String },
    /// 即将进行第 `attempt` 次重连尝试。
    Reconnecting { attempt: u32 },
    /// 凭据被服务端明确拒绝（`HelloReject`），不再重连。
    Rejected { reason: String },
}

/// 实时连接配置。
#[derive(Debug, Clone)]
pub struct RealtimeConfig {
    /// 控制面基址（`http://host:port` 或 `https://host:port`，也接受 `ws://`）。
    pub base_url: String,
    /// WebSocket 路径，默认 `/ws`。
    pub ws_path: String,
    /// 凭据（HTTP 登录得到的 Bearer token）。
    pub token: String,
    /// 重连退避下限。
    pub reconnect_min: Duration,
    /// 重连退避上限。
    pub reconnect_max: Duration,
    /// 建连与握手超时。
    pub connect_timeout: Duration,
    /// 无入站流量时发送 `Ping` 的间隔。
    pub ping_interval: Duration,
}

impl RealtimeConfig {
    /// 以服务基址与凭据构造默认配置（`/ws`、500ms..30s 退避、10s 超时、20s 心跳）。
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            ws_path: "/ws".to_string(),
            token: token.into(),
            reconnect_min: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            ping_interval: Duration::from_secs(20),
        }
    }

    /// 覆盖 WebSocket 路径（默认 `/ws`）。
    pub fn with_ws_path(mut self, path: impl Into<String>) -> Self {
        self.ws_path = path.into();
        self
    }
}

/// 实时连接状态快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RealtimeStatus {
    /// 当前是否已完成握手并在线。
    pub connected: bool,
    /// 失败连续重连次数（握手成功后清零）。
    pub attempts: u32,
    /// 最近一次失败原因（成功握手后清空）。
    pub last_error: String,
}

#[derive(Default)]
struct SharedStatus {
    connected: AtomicBool,
    attempts: AtomicU32,
    last_error: Mutex<String>,
    /// 后台连接任务是否仍在运行（含重连等待）。任务因 `Rejected` 退出或被
    /// `stop` 中止后置 false；FFI 层据此区分"幂等复用"与"旧连接已死需重建"。
    alive: AtomicBool,
}

impl SharedStatus {
    fn snapshot(&self) -> RealtimeStatus {
        let last_error = self
            .last_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        RealtimeStatus {
            connected: self.connected.load(Ordering::SeqCst),
            attempts: self.attempts.load(Ordering::SeqCst),
            last_error,
        }
    }

    fn set_error(&self, reason: &str) {
        let mut guard = self
            .last_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = reason.to_string();
    }

    fn clear_error(&self) {
        let mut guard = self
            .last_error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clear();
    }
}

type EventCallback = Arc<dyn Fn(RealtimeEvent) + Send + Sync>;

enum AttemptEnd {
    Stopped,
    Rejected(String),
    Disconnected {
        reason: String,
        had_connection: bool,
    },
}

/// 实时长连接句柄：Drop 或 [`RealtimeHandle::stop`] 都会停止后台任务。
pub struct RealtimeHandle {
    stop: Arc<AtomicBool>,
    status: Arc<SharedStatus>,
    join: Option<JoinHandle<()>>,
}

impl RealtimeHandle {
    /// 当前状态快照。
    pub fn status(&self) -> RealtimeStatus {
        self.status.snapshot()
    }

    /// 当前是否在线。
    pub fn is_connected(&self) -> bool {
        self.status.connected.load(Ordering::SeqCst)
    }

    /// 后台连接任务是否仍存活（握手成功、重连等待都算存活；被服务端拒绝或
    /// 任务退出后为 false）。
    pub fn is_alive(&self) -> bool {
        self.status.alive.load(Ordering::SeqCst)
    }

    /// 停止后台连接任务（幂等）。
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            join.abort();
        }
        self.status.connected.store(false, Ordering::SeqCst);
        self.status.alive.store(false, Ordering::SeqCst);
    }
}

impl Drop for RealtimeHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 在当前 tokio runtime 上启动实时长连接后台任务。
///
/// 回调在后台任务线程上同步调用：实现里不要做重活（拷贝/入队/转为 FFI 回调即可）。
pub fn spawn_realtime<F>(config: RealtimeConfig, on_event: F) -> RealtimeHandle
where
    F: Fn(RealtimeEvent) + Send + Sync + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let status = Arc::new(SharedStatus::default());
    status.alive.store(true, Ordering::SeqCst);
    let cb: EventCallback = Arc::new(on_event);
    let stop_task = stop.clone();
    let status_task = status.clone();
    let join = tokio::spawn(async move {
        run_loop(config, stop_task, status_task, cb).await;
    });
    RealtimeHandle {
        stop,
        status,
        join: Some(join),
    }
}

async fn run_loop(
    config: RealtimeConfig,
    stop: Arc<AtomicBool>,
    status: Arc<SharedStatus>,
    cb: EventCallback,
) {
    let callback: &(dyn Fn(RealtimeEvent) + Send + Sync) = cb.as_ref();
    let mut attempt: u32 = 0;
    let mut backoff = config.reconnect_min;
    while !stop.load(Ordering::SeqCst) {
        attempt = attempt.saturating_add(1);
        status.attempts.store(attempt, Ordering::SeqCst);
        match run_once(&config, &stop, &status, callback).await {
            AttemptEnd::Stopped => break,
            AttemptEnd::Rejected(reason) => {
                status.connected.store(false, Ordering::SeqCst);
                status.set_error(&reason);
                callback(RealtimeEvent::Rejected { reason });
                break;
            }
            AttemptEnd::Disconnected {
                reason,
                had_connection,
            } => {
                status.connected.store(false, Ordering::SeqCst);
                status.set_error(&reason);
                callback(RealtimeEvent::Disconnected { reason });
                if had_connection {
                    attempt = 0;
                    backoff = config.reconnect_min;
                } else {
                    backoff = (backoff * 2).min(config.reconnect_max);
                }
            }
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        callback(RealtimeEvent::Reconnecting {
            attempt: attempt.saturating_add(1),
        });
        tokio::time::sleep(backoff).await;
    }
    status.connected.store(false, Ordering::SeqCst);
    status.alive.store(false, Ordering::SeqCst);
}

fn disconnected(reason: String, had_connection: bool) -> AttemptEnd {
    AttemptEnd::Disconnected {
        reason,
        had_connection,
    }
}

async fn connect_and_hello(
    config: &RealtimeConfig,
) -> Result<(WsClient, String, String), AttemptEnd> {
    let url = ws_url(&config.base_url, &config.ws_path)
        .map_err(|e| disconnected(e.to_string(), false))?;
    let mut client =
        match tokio::time::timeout(config.connect_timeout, WsClient::connect(&url)).await {
            Ok(Ok(client)) => client,
            Ok(Err(err)) => return Err(disconnected(format!("connect failed: {err}"), false)),
            Err(_) => return Err(disconnected("connect timed out".to_string(), false)),
        };
    let hello = WireFrame::Hello {
        token: config.token.clone(),
    };
    if let Err(err) = client.send_frame(&hello).await {
        return Err(disconnected(format!("send hello failed: {err}"), false));
    }
    match tokio::time::timeout(config.connect_timeout, client.read_frame()).await {
        Ok(Ok(WireFrame::HelloAck {
            user_id,
            session_id,
        })) => Ok((client, user_id, session_id)),
        Ok(Ok(WireFrame::HelloReject { reason })) => Err(AttemptEnd::Rejected(reason)),
        Ok(Ok(other)) => Err(disconnected(
            format!("expected HelloAck, got {other:?}"),
            false,
        )),
        Ok(Err(err)) => Err(disconnected(format!("hello failed: {err}"), false)),
        Err(_) => Err(disconnected("hello ack timed out".to_string(), false)),
    }
}

async fn run_once(
    config: &RealtimeConfig,
    stop: &AtomicBool,
    status: &SharedStatus,
    cb: &(dyn Fn(RealtimeEvent) + Send + Sync),
) -> AttemptEnd {
    let (mut client, user_id, session_id) = match connect_and_hello(config).await {
        Ok(parts) => parts,
        Err(end) => return end,
    };
    status.connected.store(true, Ordering::SeqCst);
    status.attempts.store(0, Ordering::SeqCst);
    status.clear_error();
    cb(RealtimeEvent::Connected {
        user_id,
        session_id,
    });
    loop {
        if stop.load(Ordering::SeqCst) {
            return AttemptEnd::Stopped;
        }
        match tokio::time::timeout(config.ping_interval, client.read_frame()).await {
            Err(_) => {
                if let Err(err) = client.send_frame(&WireFrame::Ping).await {
                    return disconnected(format!("ping failed: {err}"), true);
                }
            }
            Ok(Ok(WireFrame::Msg(env))) => cb(RealtimeEvent::Message(Box::new(env))),
            Ok(Ok(WireFrame::HelloReject { reason })) => return AttemptEnd::Rejected(reason),
            Ok(Ok(_)) => {}
            Ok(Err(err)) => return disconnected(err.to_string(), true),
        }
    }
}
