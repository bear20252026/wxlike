//! G09-05 直播观看/恢复状态机（观众端）与断流重连策略。
//!
//! 服务端直播裁决（房间制、观众计数、断流宽限、回放状态）在 [`crate::live_session`]
//! 与 `wxlike_sfu::live`；本模块是**观众端观看会话**的本地状态机，供桌面桥
//! `call.live.watch/stop` 处理器与前端直播观看页共用：
//!
//! ```text
//!  Idle ─watch(require_gesture=false)─► Connecting ─media_buffering─► Buffering
//!    │                                     │                              │
//!    │                                     │                         media_playing(真实媒体平面)
//!    │                                     │                              ▼
//!    │                                     │                          Playing ─stalled/network_lost─► Reconnecting
//!    │                                     │                              ▲                              │
//!    │                                     └────────────── reconnect_succeeded ─► Buffering ───────────┘
//!    │                                                                 │
//!    │                                              reconnect_failed/宽限超时 → Ended(ReconnectFailed/HostLost)
//!    └─ watch(require_gesture=true) ─► AwaitingGesture ─user_gesture─► Connecting
//! 任意活动态 ─stop─► Ended(Stopped)
//! ```
//!
//! 诚实口径：
//! * 只有真实媒体平面（[`LiveMediaPlane`]）报告 `is_playing` 后才允许进入 [`WatchPhase::Playing`]；
//!   信令连上、缓冲开始都**不等于**正在播放。
//! * 媒体平面缺失时（当前桌面端未接 WebRTC/LiveKit 观众订阅），[`WatchSession::confirm_playing`]
//!   返回 [`WatchError::MediaPlaneNotImplemented`]，状态停在 `Buffering`/`Connecting`，
//!   桥/UI 必须展示真实原因，不得写死播放成功。
//! * 重连采用指数退避（[`WatchConfig::next_backoff_ms`]），超过最大次数或宽限超时进入终态，
//!   不无限重试、不伪造恢复。

use serde::{Deserialize, Serialize};

/// 观众观看阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchPhase {
    Idle,
    Connecting,
    Buffering,
    Playing,
    Stalled,
    Reconnecting,
    /// 自动播放策略要求用户手势后才能起播。
    AwaitingGesture,
    Ended,
}

/// 重连/观看配置。默认值与服务端 `RECONNECT_GRACE_MS`（30s）口径对齐。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchConfig {
    pub max_attempts: u32,
    pub base_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub reconnect_grace_ms: u64,
}

impl Default for WatchConfig {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_backoff_ms: 500,
            max_backoff_ms: 8_000,
            reconnect_grace_ms: 30_000,
        }
    }
}

impl WatchConfig {
    /// 第 `attempt` 次重连前的退避毫秒：`base * 2^(attempt-1)`，封顶 `max`。
    /// `attempt` 从 1 开始；0 视为首次立即重连（返回 0）。
    pub fn next_backoff_ms(&self, attempt: u32) -> u64 {
        if attempt == 0 {
            return 0;
        }
        let exp = attempt.saturating_sub(1);
        let factor = 1u64.checked_shl(exp.min(63)).unwrap_or(u64::MAX);
        self.base_backoff_ms
            .saturating_mul(factor)
            .min(self.max_backoff_ms)
    }
}

/// 一次重连计划，供 UI 展示"第 n 次重连，x ms 后"。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconnectPlan {
    pub attempt: u32,
    pub delay_ms: u64,
    pub exhausted: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WatchError {
    #[error("观看状态非法：{0}")]
    BadState(String),
    #[error("直播媒体平面尚未接入（G09-05 桌面端 WebRTC/LiveKit 媒体缺失）：{0}")]
    MediaPlaneNotImplemented(String),
    #[error("重连已耗尽（{attempt} 次）：{reason}")]
    ReconnectExhausted { attempt: u32, reason: String },
    #[error("观看会话已结束：{0}")]
    Ended(String),
}

/// 观众端直播媒体平面端口。真实实现由 G10/R1 接入桌面 WebRTC/LiveKit；
/// 缺省 [`UnimplementedLiveMediaPlane`] 全部返回 `MediaPlaneNotImplemented`。
pub trait LiveMediaPlane: Send + Sync {
    fn attach(&self, stream_id: &str, device: &str) -> Result<(), WatchError>;
    fn play(&self, stream_id: &str) -> Result<(), WatchError>;
    fn stop(&self, stream_id: &str) -> Result<(), WatchError>;
    /// 媒体平面是否真的在出画/出声。状态机只在 `true` 时进入 Playing。
    fn is_playing(&self, stream_id: &str) -> bool;
}

/// 缺省媒体平面：明确未实现，不伪造播放。
#[derive(Debug, Default)]
pub struct UnimplementedLiveMediaPlane;

impl LiveMediaPlane for UnimplementedLiveMediaPlane {
    fn attach(&self, _stream_id: &str, _device: &str) -> Result<(), WatchError> {
        Err(WatchError::MediaPlaneNotImplemented(
            "桌面端直播媒体平面（WebRTC/LiveKit 观众订阅）未接入，无法 attach 流".into(),
        ))
    }

    fn play(&self, _stream_id: &str) -> Result<(), WatchError> {
        Err(WatchError::MediaPlaneNotImplemented(
            "桌面端直播媒体平面未接入，无法起播；信令/观看状态不代表已播放".into(),
        ))
    }

    fn stop(&self, _stream_id: &str) -> Result<(), WatchError> {
        // stop 是清理动作，即使媒体面缺失也视为幂等成功（没有可停的媒体）。
        Ok(())
    }

    fn is_playing(&self, _stream_id: &str) -> bool {
        false
    }
}

/// 单路直播观看会话状态机。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchSession {
    pub stream_id: Option<String>,
    pub device: Option<String>,
    pub phase: WatchPhase,
    /// 重连代次：每次成功重连推进，旧代次的迟到事件不得覆盖新会话。
    pub generation: u64,
    pub attempt: u32,
    pub last_error: Option<String>,
    pub reconnect_deadline_ms: Option<u64>,
    pub started_at_ms: Option<u64>,
    pub playing_at_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
    pub end_reason: Option<String>,
    pub config: WatchConfig,
}

impl Default for WatchSession {
    fn default() -> Self {
        Self::new(WatchConfig::default())
    }
}

impl WatchSession {
    pub fn new(config: WatchConfig) -> Self {
        Self {
            stream_id: None,
            device: None,
            phase: WatchPhase::Idle,
            generation: 1,
            attempt: 0,
            last_error: None,
            reconnect_deadline_ms: None,
            started_at_ms: None,
            playing_at_ms: None,
            ended_at_ms: None,
            end_reason: None,
            config,
        }
    }

    pub fn stream_id(&self) -> Option<&str> {
        self.stream_id.as_deref()
    }

    pub fn is_terminal(&self) -> bool {
        self.phase == WatchPhase::Ended
    }

    /// 开始观看。`require_gesture=true` 时先停在 AwaitingGesture（自动播放策略）。
    pub fn watch(
        &mut self,
        stream_id: impl Into<String>,
        device: impl Into<String>,
        now_ms: u64,
        require_gesture: bool,
    ) -> Result<(), WatchError> {
        if self.phase != WatchPhase::Idle && self.phase != WatchPhase::Ended {
            return Err(WatchError::BadState(format!(
                "watch 在 {:?} 阶段被调用",
                self.phase
            )));
        }
        self.stream_id = Some(stream_id.into());
        self.device = Some(device.into());
        self.started_at_ms = Some(now_ms);
        self.generation = 1;
        self.attempt = 0;
        self.last_error = None;
        self.end_reason = None;
        self.ended_at_ms = None;
        self.phase = if require_gesture {
            WatchPhase::AwaitingGesture
        } else {
            WatchPhase::Connecting
        };
        Ok(())
    }

    /// 用户手势（点击播放）后从 AwaitingGesture 进入 Connecting。
    pub fn user_gesture(&mut self) -> Result<(), WatchError> {
        if self.phase != WatchPhase::AwaitingGesture {
            return Err(WatchError::BadState(format!(
                "user_gesture 在 {:?} 阶段被调用",
                self.phase
            )));
        }
        self.phase = WatchPhase::Connecting;
        Ok(())
    }

    /// 媒体开始缓冲（信令/订阅已建立，但还没出画）。
    pub fn media_buffering(&mut self) -> Result<(), WatchError> {
        match self.phase {
            WatchPhase::Connecting | WatchPhase::Reconnecting => self.phase = WatchPhase::Buffering,
            WatchPhase::Buffering => {}
            other => {
                return Err(WatchError::BadState(format!(
                    "media_buffering 在 {other:?} 阶段被调用"
                )))
            }
        }
        Ok(())
    }

    /// 媒体平面报告正在播放：Buffering → Playing。
    pub fn media_playing(&mut self, now_ms: u64) -> Result<(), WatchError> {
        if self.phase != WatchPhase::Buffering && self.phase != WatchPhase::Playing {
            return Err(WatchError::BadState(format!(
                "media_playing 在 {:?} 阶段被调用",
                self.phase
            )));
        }
        self.phase = WatchPhase::Playing;
        self.playing_at_ms = Some(now_ms);
        self.attempt = 0;
        self.last_error = None;
        self.reconnect_deadline_ms = None;
        Ok(())
    }

    /// 由真实媒体平面确认播放：平面 `is_playing` 为真才迁移；否则返回明确错误，
    /// 状态停在缓冲/连接阶段，绝不伪造 Playing。
    pub fn confirm_playing(
        &mut self,
        plane: &dyn LiveMediaPlane,
        now_ms: u64,
    ) -> Result<(), WatchError> {
        let id = self.stream_id.clone().unwrap_or_default();
        if !plane.is_playing(&id) {
            return Err(WatchError::MediaPlaneNotImplemented(
                "媒体平面未报告 is_playing，不能进入播放态".into(),
            ));
        }
        self.media_playing(now_ms)
    }

    /// 播放卡顿：Playing → Stalled（等待媒体恢复或网络丢失事件）。
    pub fn stalled(&mut self) -> Result<(), WatchError> {
        if self.phase != WatchPhase::Playing {
            return Err(WatchError::BadState(format!(
                "stalled 在 {:?} 阶段被调用",
                self.phase
            )));
        }
        self.phase = WatchPhase::Stalled;
        Ok(())
    }

    /// 网络丢失/断流：进入 Reconnecting，attempt+1，设置宽限截止与退避计划。
    pub fn network_lost(&mut self, now_ms: u64) -> Result<ReconnectPlan, WatchError> {
        if matches!(
            self.phase,
            WatchPhase::Ended | WatchPhase::Idle | WatchPhase::AwaitingGesture
        ) {
            return Err(WatchError::BadState(format!(
                "network_lost 在 {:?} 阶段被调用",
                self.phase
            )));
        }
        self.attempt = self.attempt.saturating_add(1);
        if self.attempt > self.config.max_attempts {
            self.finish(
                WatchPhase::Ended,
                now_ms,
                Some(format!("重连次数超过上限 {} 次", self.config.max_attempts)),
            );
            return Err(WatchError::ReconnectExhausted {
                attempt: self.attempt,
                reason: "超过最大重连次数".into(),
            });
        }
        self.phase = WatchPhase::Reconnecting;
        self.reconnect_deadline_ms = Some(now_ms.saturating_add(self.config.reconnect_grace_ms));
        let delay = self.config.next_backoff_ms(self.attempt);
        Ok(ReconnectPlan {
            attempt: self.attempt,
            delay_ms: delay,
            exhausted: false,
        })
    }

    /// 重连成功（信令/订阅恢复）：Reconnecting → Buffering，必须重新缓冲，不直接 Playing。
    pub fn reconnect_succeeded(&mut self, now_ms: u64) -> Result<(), WatchError> {
        if self.phase != WatchPhase::Reconnecting {
            return Err(WatchError::BadState(format!(
                "reconnect_succeeded 在 {:?} 阶段被调用",
                self.phase
            )));
        }
        self.generation = self.generation.saturating_add(1);
        self.phase = WatchPhase::Buffering;
        self.reconnect_deadline_ms = None;
        self.last_error = None;
        let _ = now_ms;
        Ok(())
    }

    /// 单次重连失败：仍在宽限内则保持 Reconnecting 并给出下一次退避；超限则终态。
    pub fn reconnect_failed(
        &mut self,
        now_ms: u64,
        reason: &str,
    ) -> Result<ReconnectPlan, WatchError> {
        if self.phase != WatchPhase::Reconnecting {
            return Err(WatchError::BadState(format!(
                "reconnect_failed 在 {:?} 阶段被调用",
                self.phase
            )));
        }
        self.last_error = Some(reason.to_string());
        self.attempt = self.attempt.saturating_add(1);
        if self.attempt > self.config.max_attempts {
            self.finish(
                WatchPhase::Ended,
                now_ms,
                Some(format!("重连耗尽：{reason}")),
            );
            return Err(WatchError::ReconnectExhausted {
                attempt: self.attempt,
                reason: reason.to_string(),
            });
        }
        let delay = self.config.next_backoff_ms(self.attempt);
        Ok(ReconnectPlan {
            attempt: self.attempt,
            delay_ms: delay,
            exhausted: false,
        })
    }

    /// 定时器：重连宽限超时 → Ended(HostLost)。
    pub fn tick(&mut self, now_ms: u64) -> Option<WatchError> {
        if self.phase == WatchPhase::Reconnecting
            && self.reconnect_deadline_ms.is_some_and(|d| now_ms >= d)
        {
            self.finish(
                WatchPhase::Ended,
                now_ms,
                Some("重连宽限超时，主播可能已断流".into()),
            );
            return Some(WatchError::Ended("重连宽限超时".into()));
        }
        None
    }

    /// 观众主动停止观看：任意活动态 → Ended(Stopped)，幂等。
    pub fn stop(&mut self, now_ms: u64) {
        if self.phase == WatchPhase::Ended {
            return;
        }
        self.finish(WatchPhase::Ended, now_ms, Some("观众主动停止".into()));
    }

    fn finish(&mut self, phase: WatchPhase, now_ms: u64, reason: Option<String>) {
        self.phase = phase;
        self.ended_at_ms = Some(now_ms);
        self.end_reason = reason;
        self.reconnect_deadline_ms = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_is_exponential_and_capped() {
        let cfg = WatchConfig::default();
        assert_eq!(cfg.next_backoff_ms(1), 500);
        assert_eq!(cfg.next_backoff_ms(2), 1000);
        assert_eq!(cfg.next_backoff_ms(3), 2000);
        assert_eq!(cfg.next_backoff_ms(10), 8000);
    }

    #[test]
    fn watch_to_playing_requires_media_plane() {
        let mut s = WatchSession::default();
        s.watch("live-1", "dev", 1000, false).unwrap();
        assert_eq!(s.phase, WatchPhase::Connecting);
        s.media_buffering().unwrap();
        assert_eq!(s.phase, WatchPhase::Buffering);
        let plane = UnimplementedLiveMediaPlane;
        assert!(matches!(
            s.confirm_playing(&plane, 1100),
            Err(WatchError::MediaPlaneNotImplemented(_))
        ));
        assert_eq!(s.phase, WatchPhase::Buffering);
    }

    #[test]
    fn reconnect_backoff_then_rebuffer_not_direct_playing() {
        let mut s = WatchSession::default();
        s.watch("live-1", "dev", 1000, false).unwrap();
        s.media_buffering().unwrap();
        struct FakePlane;
        impl LiveMediaPlane for FakePlane {
            fn attach(&self, _: &str, _: &str) -> Result<(), WatchError> {
                Ok(())
            }
            fn play(&self, _: &str) -> Result<(), WatchError> {
                Ok(())
            }
            fn stop(&self, _: &str) -> Result<(), WatchError> {
                Ok(())
            }
            fn is_playing(&self, _: &str) -> bool {
                true
            }
        }
        s.confirm_playing(&FakePlane, 1200).unwrap();
        assert_eq!(s.phase, WatchPhase::Playing);
        let plan = s.network_lost(2000).unwrap();
        assert_eq!(s.phase, WatchPhase::Reconnecting);
        assert_eq!(plan.attempt, 1);
        assert_eq!(plan.delay_ms, 500);
        s.reconnect_succeeded(2600).unwrap();
        assert_eq!(s.phase, WatchPhase::Buffering, "重连成功必须重新缓冲");
        assert_eq!(s.generation, 2);
    }

    #[test]
    fn gesture_gate_and_stop_idempotent() {
        let mut s = WatchSession::default();
        s.watch("live-2", "dev", 1000, true).unwrap();
        assert_eq!(s.phase, WatchPhase::AwaitingGesture);
        s.user_gesture().unwrap();
        assert_eq!(s.phase, WatchPhase::Connecting);
        s.stop(3000);
        assert_eq!(s.phase, WatchPhase::Ended);
        s.stop(3100);
        assert_eq!(s.ended_at_ms, Some(3000));
    }
}
