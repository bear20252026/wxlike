//! 纯客户端实时长连接：WebSocket + protocol v3 握手 + 心跳 + 断线续传。
//!
//! 给 FFI / 原生壳用：连接态与入站消息通过回调事件推给上层，上层无需轮询。
//! 与浏览器一致：先发 `ClientHello{device_id, protocol:3, caps:Resume}`，
//! 再发 `Hello{token}`；收到 `Auth` 后 `Subscribe` 并按每会话游标 `Resume`。
//! 本模块不依赖任何服务端 crate。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::JoinHandle;
use wxlike_core::Envelope;
use wxlike_wire::{WireFrame, CAP_RESUME, PROTOCOL_V3};

use crate::ws::{ws_url, WsClient};

/// 实时连接事件。
#[derive(Debug, Clone)]
pub enum RealtimeEvent {
    /// v3 握手成功，服务端通过 `Auth` 确认了身份与协议世代。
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
    /// 设备 id（v3 `ClientHello` 认领；由宿主提供并跨重启稳定）。
    pub device_id: String,
    /// 订阅范围，默认 `conv:*`（服务端把 scope 当 opaque，授权仍按成员检查）。
    pub scopes: Vec<String>,
    /// 重连退避下限。
    pub reconnect_min: Duration,
    /// 重连退避上限。
    pub reconnect_max: Duration,
    /// 建连与握手超时。
    pub connect_timeout: Duration,
    /// 无入站流量时发送 `Ping` 的间隔。
    pub ping_interval: Duration,
    /// 单帧发送（Hello/Ping）的超时，防止半开连接写阻塞把任务挂死。
    pub send_timeout: Duration,
    /// 连续无任何入站帧的最大时长；超过即判定静默死连接并重连。
    /// 设为 `Duration::ZERO` 可关闭活动看门狗（仅靠读错误/发送失败检测）。
    pub activity_timeout: Duration,
}

impl RealtimeConfig {
    /// 以服务基址与凭据构造默认配置（`/ws`、500ms..30s 退避、10s 超时、20s 心跳）。
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            ws_path: "/ws".to_string(),
            token: token.into(),
            device_id: default_device_id(),
            scopes: vec!["conv:*".to_string()],
            reconnect_min: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(30),
            connect_timeout: Duration::from_secs(10),
            ping_interval: Duration::from_secs(20),
            send_timeout: Duration::from_secs(10),
            // 移动端 NAT/半开连接的静默上限：5 分钟无任何入站帧即重连。
            activity_timeout: Duration::from_secs(300),
        }
    }

    /// 覆盖 WebSocket 路径（默认 `/ws`）。
    pub fn with_ws_path(mut self, path: impl Into<String>) -> Self {
        self.ws_path = path.into();
        self
    }

    /// 覆盖设备 id（FFI 传持久化在本地库中的稳定 id）。
    pub fn with_device_id(mut self, device_id: impl Into<String>) -> Self {
        self.device_id = device_id.into();
        self
    }

    /// 覆盖订阅范围（测试或按会话订阅时使用）。
    pub fn with_scopes(mut self, scopes: Vec<String>) -> Self {
        self.scopes = scopes;
        self
    }
}

/// 无宿主设备 id 时的进程级兜底：仅保证同一进程内稳定，正式宿主应调用
/// [`RealtimeConfig::with_device_id`] 传入持久化的设备 id。
fn default_device_id() -> String {
    use std::sync::OnceLock;
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("native-{}-{nanos:x}", std::process::id())
    })
    .clone()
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
        /// 握手成功到本次断开的存活时长（毫秒）；未建连即失败为 0。
        connected_ms: u64,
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
    let mut cursors: HashMap<String, u64> = HashMap::new();
    while !stop.load(Ordering::SeqCst) {
        attempt = attempt.saturating_add(1);
        status.attempts.store(attempt, Ordering::SeqCst);
        match run_once(&config, &stop, &status, &mut cursors, callback).await {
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
                connected_ms,
            } => {
                status.connected.store(false, Ordering::SeqCst);
                status.set_error(&reason);
                callback(RealtimeEvent::Disconnected { reason });
                // 只有稳定存活过（达到 reconnect_max）的连接才重置退避；
                // 握手成功后秒断（服务端拒绝/网络抖动）保持指数退避，避免
                // 500ms 紧循环重连洪泛（issue #638 P1-6）。
                let stable =
                    had_connection && Duration::from_millis(connected_ms) >= config.reconnect_max;
                if stable {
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
        connected_ms: 0,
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
    let frames = [
        WireFrame::ClientHello {
            device_id: config.device_id.clone(),
            protocol: PROTOCOL_V3,
            caps: CAP_RESUME,
        },
        WireFrame::Hello {
            token: config.token.clone(),
        },
    ];
    for frame in &frames {
        match tokio::time::timeout(config.send_timeout, client.send_frame(frame)).await {
            Ok(Ok(())) => {}
            Ok(Err(send_err)) => {
                return Err(disconnected(
                    format!("send handshake failed: {send_err}"),
                    false,
                ))
            }
            Err(_) => return Err(disconnected("send handshake timed out".to_string(), false)),
        }
    }
    // 服务端在 v3 下先回 HelloAck，再回 Auth；只有 Auth 才确认协议世代与设备。
    let (user_id, session_id) = loop {
        match tokio::time::timeout(config.connect_timeout, client.read_frame()).await {
            Ok(Ok(WireFrame::HelloAck { .. })) => continue,
            Ok(Ok(WireFrame::Auth {
                user_id,
                session_id,
                ..
            })) => break (user_id, session_id),
            Ok(Ok(WireFrame::HelloReject { reason })) => return Err(AttemptEnd::Rejected(reason)),
            Ok(Ok(other)) => {
                return Err(disconnected(format!("expected Auth, got {other:?}"), false))
            }
            Ok(Err(err)) => return Err(disconnected(format!("auth failed: {err}"), false)),
            Err(_) => return Err(disconnected("auth timed out".to_string(), false)),
        }
    };
    match tokio::time::timeout(
        config.send_timeout,
        client.send_frame(&WireFrame::Subscribe {
            scopes: config.scopes.clone(),
        }),
    )
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(err)) => return Err(disconnected(format!("subscribe failed: {err}"), false)),
        Err(_) => return Err(disconnected("subscribe timed out".to_string(), false)),
    }
    Ok((client, user_id, session_id))
}

async fn run_once(
    config: &RealtimeConfig,
    stop: &AtomicBool,
    status: &SharedStatus,
    cursors: &mut HashMap<String, u64>,
    cb: &(dyn Fn(RealtimeEvent) + Send + Sync),
) -> AttemptEnd {
    let (mut client, user_id, session_id) = match connect_and_hello(config).await {
        Ok(parts) => parts,
        Err(end) => return end,
    };
    // v3 断线续传：重连后按本地已见的最大 seq 逐会话 Resume。
    for (conv_id, cursor) in cursors.iter() {
        if let Err(err) = tokio::time::timeout(
            config.send_timeout,
            client.send_frame(&WireFrame::Resume {
                conv_id: conv_id.clone(),
                cursor: *cursor,
            }),
        )
        .await
        {
            return disconnected(format!("resume {conv_id} failed: {err}"), true);
        }
    }
    status.connected.store(true, Ordering::SeqCst);
    status.attempts.store(0, Ordering::SeqCst);
    status.clear_error();
    cb(RealtimeEvent::Connected {
        user_id,
        session_id,
    });
    let connected_at = std::time::Instant::now();
    let mut last_recv = connected_at;
    // 统一构造带稳定存活时长的断开结果。
    let disc = |reason: String| AttemptEnd::Disconnected {
        reason,
        had_connection: true,
        connected_ms: connected_at.elapsed().as_millis() as u64,
    };
    loop {
        if stop.load(Ordering::SeqCst) {
            return AttemptEnd::Stopped;
        }
        match tokio::time::timeout(config.ping_interval, client.read_frame()).await {
            Err(_) => {
                // 读超时：发应用层心跳。发送本身也要有超时，否则半开连接的
                // 写阻塞会把整个重连任务挂死（issue #638 P1-6）。
                match tokio::time::timeout(config.send_timeout, client.send_frame(&WireFrame::Ping))
                    .await
                {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => return disc(format!("ping failed: {err}")),
                    Err(_) => return disc("ping send timed out".to_string()),
                }
                // 活动看门狗：长时间收不到任何入站帧（NAT 超时/半开静默死连接）
                // 时主动重连。activity_timeout=0 表示关闭。
                if !config.activity_timeout.is_zero()
                    && last_recv.elapsed() >= config.activity_timeout
                {
                    return disc(format!(
                        "activity timeout after {}s without inbound frame",
                        config.activity_timeout.as_secs()
                    ));
                }
            }
            Ok(Ok(frame)) => {
                last_recv = std::time::Instant::now();
                match frame {
                    WireFrame::Msg(env) => {
                        cursors.insert(env.conv_id.clone(), env.seq);
                        cb(RealtimeEvent::Message(Box::new(env)));
                    }
                    WireFrame::HelloReject { reason } => return AttemptEnd::Rejected(reason),
                    _ => {}
                }
            }
            Ok(Err(err)) => return disc(err.to_string()),
        }
    }
}
