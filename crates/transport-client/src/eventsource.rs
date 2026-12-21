//! 把纯客户端实时连接接到 `client-core` 的单一 [`EventSource`] 端口（#685）。
//!
//! 两条承载：
//! * [`RealtimeEventSource`]：桥接 [`spawn_realtime`] 的回调式 WS 实现
//!   （自动重连/心跳），回调事件经 unbounded channel 交给 `next()`；
//! * [`QuicEventSource`]：把已连接的 QUIC+TOFU [`Client`]（拉模式
//!   [`Client::next_envelope`]）包成同一个 trait，连接生命周期仍由宿主持有。
//!
//! 两者都只做"传输事件 → 规范 [`EventEnvelope`]"的适配，不实现业务过滤
//! （会话/类型过滤在核心 `EventSubscription` 按 `SubscribeRequest::accepts` 完成）。
//! 适配器所需的 tokio 运行时依赖留在本 crate；`wxlike-client-core` 不引入 tokio。

use std::sync::Arc;

use tokio::sync::mpsc::UnboundedReceiver;
use wxlike_client_core::ports::{EventSource, TransportError};
use wxlike_types::EventEnvelope;

use crate::client::Client;
use crate::event::envelope_to_event;
use crate::realtime::{spawn_realtime, RealtimeConfig, RealtimeEvent, RealtimeHandle};

/// 回调式 WS 实时连接的 [`EventSource`] 适配器。
///
/// 后台任务由 [`spawn_realtime`] 持有，本结构 drop / [`Self::close`] 时停止。
/// 原生构建下 `EventSource: MaybeSend` 要求 `Send + Sync`：接收端包在
/// `tokio::sync::Mutex` 里（`UnboundedReceiver` 本身不是 `Sync`）。
pub struct RealtimeEventSource {
    rx: tokio::sync::Mutex<UnboundedReceiver<RealtimeEvent>>,
    handle: Option<RealtimeHandle>,
    closed: bool,
}

impl RealtimeEventSource {
    /// 启动后台实时任务并立即返回事件源（**不等待握手**）。
    ///
    /// 握手/建连失败会在 `next()` 中以 [`TransportError`] 或流结束体现；
    /// 需要在订阅建立阶段就拿到建连结果的调用方用 [`Self::connect`]。
    #[must_use]
    pub fn spawn(config: RealtimeConfig) -> Self {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let handle = spawn_realtime(config, move |event| {
            // 回调在后台任务线程同步执行：unbounded send 不阻塞、不丢事件。
            let _ = tx.send(event);
        });
        Self {
            rx: tokio::sync::Mutex::new(rx),
            handle: Some(handle),
            closed: false,
        }
    }

    /// 启动并等待**首次握手结果**：成功返回事件源；建连/凭据失败返回
    /// [`TransportError`] 并停止后台重连任务（不在失败路径上空转）。
    ///
    /// 等待上限覆盖 `connect_and_hello` 的三段串行超时
    /// （TCP connect + Hello send + HelloAck 读取），超时按
    /// [`TransportError::Timeout`] 处理。
    pub async fn connect(config: RealtimeConfig) -> Result<Self, TransportError> {
        let ready_timeout = config
            .connect_timeout
            .saturating_add(config.send_timeout)
            .saturating_add(config.connect_timeout);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
        let ready = Arc::new(std::sync::Mutex::new(Some(ready_tx)));
        let ready_cb = ready.clone();
        let handle = spawn_realtime(config, move |event| {
            let _ = tx.send(event.clone());
            // 首次 Connected / Rejected / 初始 Disconnected 决定建连成败；
            // oneshot 只 send 一次，握手成功后的断线事件不会再触发。
            if let Some(sender) = ready_cb
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                let signal = match &event {
                    RealtimeEvent::Connected { .. } => Some(Ok(())),
                    RealtimeEvent::Rejected { reason } => Some(Err(reason.clone())),
                    RealtimeEvent::Disconnected { reason } => Some(Err(reason.clone())),
                    _ => None,
                };
                if let Some(result) = signal {
                    let _ = sender.send(result);
                }
            }
        });
        let mut source = Self {
            rx: tokio::sync::Mutex::new(rx),
            handle: Some(handle),
            closed: false,
        };
        match tokio::time::timeout(ready_timeout, ready_rx).await {
            Ok(Ok(Ok(()))) => Ok(source),
            Ok(Ok(Err(reason))) => {
                source.stop_handle();
                Err(classify_connect_failure(&reason))
            }
            Ok(Err(_)) => {
                source.stop_handle();
                Err(TransportError::Protocol(
                    "实时握手结果通道已关闭（后台任务异常退出）".to_string(),
                ))
            }
            Err(_) => {
                source.stop_handle();
                Err(TransportError::Timeout)
            }
        }
    }

    /// 停止后台任务（幂等）。
    fn stop_handle(&mut self) {
        if let Some(mut handle) = self.handle.take() {
            handle.stop();
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl EventSource for RealtimeEventSource {
    async fn next(&mut self) -> Result<Option<EventEnvelope>, TransportError> {
        if self.closed {
            return Ok(None);
        }
        let mut rx = self.rx.lock().await;
        loop {
            match rx.recv().await {
                Some(event) => {
                    if let Some(outcome) = map_realtime_event(event) {
                        return outcome.map(Some);
                    }
                    // 连接态/重连控制事件跳过，继续等下一条消息。
                }
                // 后台任务结束（sender 全部 drop）：流正常结束，调用方据此重连。
                None => return Ok(None),
            }
        }
    }

    async fn close(&mut self) {
        self.closed = true;
        self.stop_handle();
    }
}

/// 把一条回调事件映射成 [`EventSource::next`] 的返回。
///
/// 返回 `None` 表示控制事件（`Connected`/`Disconnected`/`Reconnecting`），
/// 调用方应跳过；`Some(Ok(event))` 交付一条规范事件；`Some(Err(_))` 是致命
/// 协议/凭据错误（如 `Rejected`）。
fn map_realtime_event(event: RealtimeEvent) -> Option<Result<EventEnvelope, TransportError>> {
    match event {
        RealtimeEvent::Message(env) => Some(Ok(envelope_to_event(&env))),
        RealtimeEvent::Rejected { reason } => Some(Err(TransportError::Protocol(format!(
            "实时凭据被拒：{reason}"
        )))),
        RealtimeEvent::Connected { .. }
        | RealtimeEvent::Disconnected { .. }
        | RealtimeEvent::Reconnecting { .. } => None,
    }
}

/// 建连阶段失败原因 → 端口错误分类。
///
/// `connect_and_hello` 的错误文案来自 WS/握手层（anyhow 字符串），这里按稳定
/// 特征串区分网络故障（Offline）与协议/凭据故障（Protocol）。
fn classify_connect_failure(reason: &str) -> TransportError {
    let lower = reason.to_ascii_lowercase();
    const NETWORK_MARKERS: &[&str] = &[
        "connect failed",
        "connect timed out",
        "connection failed",
        "connection refused",
        "connection reset",
        "network unreachable",
        "host unreachable",
        "dns",
        "timed out",
        "io error",
        "connection closed",
        "unexpected eof",
        "broken pipe",
        "closed by peer",
    ];
    if NETWORK_MARKERS.iter().any(|marker| lower.contains(marker)) {
        TransportError::Offline(reason.to_string())
    } else {
        TransportError::Protocol(reason.to_string())
    }
}

/// 把已连接的 QUIC+TOFU [`Client`] 包装成 [`EventSource`]。
///
/// `next()` 拉一条信封并映射；连接/协议错误按网络或协议分类返回
/// [`TransportError`]，由调用方决定重连/失败。建连与
/// 重连生命周期仍由宿主通过 [`Client::connect_verified`] /
/// [`Client::connect_retry_verified`] 持有。
pub struct QuicEventSource {
    client: Client,
    closed: bool,
}

impl QuicEventSource {
    /// 用一个已连接的 QUIC 客户端构造事件源。
    #[must_use]
    pub fn new(client: Client) -> Self {
        Self {
            client,
            closed: false,
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl EventSource for QuicEventSource {
    async fn next(&mut self) -> Result<Option<EventEnvelope>, TransportError> {
        if self.closed {
            return Ok(None);
        }
        match self.client.next_envelope().await {
            Ok(env) => Ok(Some(envelope_to_event(&env))),
            Err(err) => Err(classify_connect_failure(&format!("{err:#}"))),
        }
    }

    async fn close(&mut self) {
        self.closed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_core::{Envelope, MsgBody, MsgKind};
    use wxlike_types::EventKind;

    fn message_envelope(conv: &str, seq: u64, msg_id: [u8; 16]) -> Envelope {
        Envelope {
            version: 2,
            conv_id: conv.to_string(),
            sender: "u-sender".to_string(),
            to: vec![],
            seq,
            kind: MsgKind::Text,
            body: MsgBody::Text("hi".into()),
            sent_at_ms: 1_700_000_000_000,
            msg_id,
            quote_of: None,
            receipt: None,
        }
    }

    #[test]
    fn message_event_maps_to_canonical_envelope() {
        let env = message_envelope("d-alice~bob", 9, [0xab; 16]);
        let outcome = map_realtime_event(RealtimeEvent::Message(Box::new(env)));
        let Some(Ok(event)) = outcome else {
            panic!("Message 事件应映射为 Ok(Some)");
        };
        assert_eq!(event.kind, EventKind::MessageNew);
        assert_eq!(event.seq.get(), 9);
        assert!(event.event_id.as_str().starts_with("ab"));
    }

    #[test]
    fn control_events_are_skipped() {
        for event in [
            RealtimeEvent::Connected {
                user_id: "u".into(),
                session_id: "s".into(),
            },
            RealtimeEvent::Disconnected {
                reason: "bye".into(),
            },
            RealtimeEvent::Reconnecting { attempt: 2 },
        ] {
            assert!(map_realtime_event(event).is_none(), "控制事件应跳过");
        }
    }

    #[test]
    fn rejected_event_is_protocol_error() {
        let outcome = map_realtime_event(RealtimeEvent::Rejected {
            reason: "bad token".into(),
        });
        match outcome {
            Some(Err(TransportError::Protocol(detail))) => {
                assert!(detail.contains("bad token"), "{detail}");
            }
            other => panic!("Rejected 必须映射为 Protocol 错误，实际：{other:?}"),
        }
    }

    #[test]
    fn connect_failure_classification() {
        assert!(matches!(
            classify_connect_failure("connect failed: connection refused (os error 111)"),
            TransportError::Offline(_)
        ));
        assert!(matches!(
            classify_connect_failure("connect timed out"),
            TransportError::Offline(_)
        ));
        assert!(matches!(
            classify_connect_failure("hello failed: unexpected frame"),
            TransportError::Protocol(_)
        ));
    }

    #[tokio::test]
    async fn close_is_idempotent_and_next_ends() {
        let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut source = RealtimeEventSource {
            rx: tokio::sync::Mutex::new(rx),
            handle: None,
            closed: false,
        };
        source.close().await;
        // 重复 close 不得 panic（幂等）。
        source.close().await;
        assert!(source.next().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn next_returns_none_when_channel_closed() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut source = RealtimeEventSource {
            rx: tokio::sync::Mutex::new(rx),
            handle: None,
            closed: false,
        };
        drop(tx);
        assert!(source.next().await.unwrap().is_none());
    }
}
