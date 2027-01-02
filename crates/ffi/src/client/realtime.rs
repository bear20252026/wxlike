//! 实时长连接：WS 入站消息与连接态事件经既有 [`crate::EventSink`] 回调推给原生壳。
//!
//! 传输实现全部在 `wxlike-transport-client`（纯客户端、零 axum/tower）；
//! 这里只负责：连接生命周期（`start_realtime` / `stop_realtime` / `realtime_status`）、
//! 事件 JSON 帧（`EventSink` 回调与专用分发线程）、
//! 入站消息写入本地渲染缓存。

use super::panic_guard::{catch_or, catch_result};
use super::*;

use crate::types::RealtimeInfo;
use wxlike_transport_client::{
    spawn_realtime, RealtimeConfig, RealtimeEvent, RealtimeHandle, RealtimeStatus,
};

/// 一次实时长连接会话：传输层句柄。
///
/// 后台任务跑在进程级共享 Tokio runtime（[`crate::runtime`]）上；会话停止只
/// abort 自己的连接任务（[`RealtimeHandle::stop`]），**不关闭共享 runtime**。
pub(crate) struct RealtimeSession {
    handle: RealtimeHandle,
}

impl RealtimeSession {
    pub(super) fn stop(&mut self) {
        // RealtimeHandle::stop 已置停止标志并 abort 后台任务；共享 runtime
        // 进程级常驻，绝不在此 shutdown（否则会连带关掉 outbox 等任务）。
        self.handle.stop();
    }
}

impl Drop for RealtimeSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(serde::Serialize)]
struct ConnectedFrame<'a> {
    kind: &'static str,
    user_id: &'a str,
    session_id: &'a str,
}

#[derive(serde::Serialize)]
struct MessageFrame<'a> {
    kind: &'static str,
    message: &'a ChatMessage,
}

#[derive(serde::Serialize)]
struct ReasonFrame<'a> {
    kind: &'static str,
    reason: &'a str,
}

#[derive(serde::Serialize)]
struct ReconnectingFrame {
    kind: &'static str,
    attempt: u32,
}

fn event_json<T: serde::Serialize>(frame: &T) -> String {
    serde_json::to_string(frame)
        .unwrap_or_else(|_| "{\"kind\":\"realtime.serialization_failed\"}".to_string())
}

/// 把传输层事件转成 FFI 事件帧：连接态直接推，入站消息先落本地缓存再推。
///
/// `my_id` 初始取本地知识，收到 `Connected{user_id}` 后以服务端 `HelloAck`
/// 返回的身份为准，保证 `ChatMessage.mine` 的判断在 Rust 侧完成。
fn realtime_callback(
    cache: Arc<Cache>,
    sinks: Arc<crate::events::Sinks>,
    initial_my_id: String,
) -> impl Fn(RealtimeEvent) + Send + Sync + 'static {
    let my_id = Mutex::new(initial_my_id);
    move |event| {
        let text = match event {
            RealtimeEvent::Connected {
                user_id,
                session_id,
            } => {
                *my_id.lock().unwrap_or_else(PoisonError::into_inner) = user_id.clone();
                event_json(&ConnectedFrame {
                    kind: "realtime.connected",
                    user_id: &user_id,
                    session_id: &session_id,
                })
            }
            RealtimeEvent::Message(env) => {
                let me = my_id.lock().unwrap_or_else(PoisonError::into_inner).clone();
                match envelope_message(env.as_ref(), &me) {
                    Some(message) => {
                        let _ = cache.put_messages(std::slice::from_ref(&message));
                        event_json(&MessageFrame {
                            kind: "realtime.message",
                            message: &message,
                        })
                    }
                    // 瞬态 high_priority 帧不落缓存、不产生渲染行；回调层直接忽略。
                    None => return,
                }
            }
            RealtimeEvent::Disconnected { reason } => event_json(&ReasonFrame {
                kind: "realtime.disconnected",
                reason: &reason,
            }),
            RealtimeEvent::Reconnecting { attempt } => event_json(&ReconnectingFrame {
                kind: "realtime.reconnecting",
                attempt,
            }),
            RealtimeEvent::Rejected { reason } => event_json(&ReasonFrame {
                kind: "realtime.rejected",
                reason: &reason,
            }),
        };
        sinks.fan_out(&text);
    }
}

#[uniffi::export]
impl WxlikeClient {
    /// 注册实时事件回调（沿用既有 [`crate::EventSink`] 接口；每个 sink 一条分发线程）。
    ///
    /// 事件 JSON 的 `kind`：
    /// * `realtime.connected` — `{user_id, session_id}`（WS 握手成功）；
    /// * `realtime.message` — `{message: ChatMessage}`（入站消息，同时写入本地缓存）；
    /// * `realtime.disconnected` — `{reason}`（断线，随后会自动重连）；
    /// * `realtime.reconnecting` — `{attempt}`（第 N 次重连尝试）；
    /// * `realtime.rejected` — `{reason}`（凭据被拒，不再重连）。
    pub fn subscribe_events(&self, sink: Box<dyn crate::EventSink>) -> Result<(), WxlikeError> {
        catch_result(|| {
            self.sinks.register(Arc::from(sink), &self.stop);
            Ok(())
        })
    }

    /// 启动实时长连接：连接 `<base>/ws`，按 protocol v3 发 `ClientHello{device_id}` +
    /// `Hello{token}`，收到 `Auth` 后 `Subscribe` 并按游标 `Resume`，成功后通过
    /// [`WxlikeClient::subscribe_events`] 回调推送入站消息与连接态；断线自动退避重连。
    ///
    /// 要求已有 access token；重复调用幂等（已在运行时直接返回 `Ok`）。
    pub fn start_realtime(&self) -> Result<(), WxlikeError> {
        catch_result(|| {
            let token = self
                .token()
                .ok_or_else(|| WxlikeError::unauthorized("还没有登录：先 register 或 login"))?;
            if !usable_token(&token) {
                return Err(WxlikeError::invalid("token 不可用，无法建立实时连接"));
            }
            let mut slot = self.realtime.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(existing) = slot.as_ref() {
                // 后台任务仍存活（握手成功或断线重连中）时幂等复用。
                // 旧连接已被服务端拒绝（Rejected 后任务退出）或异常退出时，
                // is_alive=false：必须停掉残留句柄并重建，不能直接 Ok(()) 假装在线。
                if existing.handle.is_alive() {
                    return Ok(());
                }
                // 旧连接已退出：取出并停止残留句柄。此处处于 `if let Some(existing)` 分支，
                // slot 必为 Some；用 if let 而非 expect，避免任何 panic 路径（unwrap 基线只降不升）。
                if let Some(mut stale) = slot.take() {
                    stale.handle.stop();
                    // 显式 drop 以尽快释放 abort 后的 JoinHandle；共享 runtime 不受影响。
                    drop(stale);
                }
            }
            // 实时任务 spawn 到进程级共享 runtime：`handle.enter()` 让传输层内部
            // 的 `tokio::spawn` 落在共享 executor 上；停止时只 abort 任务，不关 runtime。
            let rt_handle = crate::runtime::handle().map_err(|err| {
                WxlikeError::unexpected(format!("共享 tokio 运行时不可用：{err}"))
            })?;
            let config =
                RealtimeConfig::new(self.base.clone(), token).with_device_id(self.device_id());
            let callback = realtime_callback(
                Arc::clone(&self.cache),
                Arc::clone(&self.sinks),
                self.my_id(),
            );
            let session_handle = {
                let _enter = rt_handle.enter();
                spawn_realtime(config, callback)
            };
            *slot = Some(RealtimeSession {
                handle: session_handle,
            });
            Ok(())
        })
    }

    /// 停止实时长连接（幂等）。凭据与本地缓存不受影响。
    pub fn stop_realtime(&self) {
        // 无 Result 方法：panic 也不得跨 FFI，降级为 no-op（句柄 drop 时仍会兜底停止）。
        catch_or(
            || {
                let session = self
                    .realtime
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                if let Some(mut session) = session {
                    session.stop();
                }
            },
            (),
        );
    }

    /// 实时长连接状态快照（不联网）。
    pub fn realtime_status(&self) -> RealtimeInfo {
        // 无 Result 方法：panic 时返回"未运行"安全快照，绝不跨 FFI 展开。
        let fallback = RealtimeInfo {
            running: false,
            connected: false,
            attempts: 0,
            last_error: String::new(),
        };
        catch_or(
            || {
                let slot = self.realtime.lock().unwrap_or_else(PoisonError::into_inner);
                match slot.as_ref() {
                    Some(session) => {
                        let status: RealtimeStatus = session.handle.status();
                        RealtimeInfo {
                            running: true,
                            connected: status.connected,
                            attempts: i64::from(status.attempts),
                            last_error: status.last_error,
                        }
                    }
                    None => RealtimeInfo {
                        running: false,
                        connected: false,
                        attempts: 0,
                        last_error: String::new(),
                    },
                }
            },
            fallback,
        )
    }
}
