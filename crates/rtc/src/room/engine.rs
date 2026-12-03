//! ADR-25 媒体引擎归属与出口 / 录制面：[`MediaEngine`] / [`EngineGate`]、
//! [`EgressPlan`]、客户端录制模式与服务端 Egress 拒绝。

use crate::sfu::TrackId;

use super::*;

/// ADR-25 的媒体引擎。`LiveKit` 是线上引擎（sidecar 独立进程）；
/// `Str0m` 是**冷备**——代码留在仓库里，但不许拥有正在服务的房间。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaEngine {
    /// 线上：媒体转发与 sidecar 侧房间状态归 LiveKit。
    #[default]
    LiveKit,
    /// 冷备：本仓库的 str0m/SFU 路径，只用于对照与回滚演练。
    Str0m,
}

impl MediaEngine {
    pub fn name(self) -> &'static str {
        match self {
            Self::LiveKit => "livekit",
            Self::Str0m => "str0m",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "livekit" => Some(Self::LiveKit),
            "str0m" => Some(Self::Str0m),
            _ => None,
        }
    }

    /// ADR-25 的默认线上引擎。
    pub fn production() -> Self {
        Self::LiveKit
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EngineError {
    #[error("engine `{0}` is cold standby under ADR-25; it may not own a live room")]
    ColdStandby(&'static str),
    #[error("only one engine may be online; `{0}` already owns this process")]
    AlreadyOnline(&'static str),
    #[error("unknown rtc engine `{0}`")]
    Unknown(String),
}

/// 单一在线引擎闸（ADR-25：「同一时刻只允许一个引擎在线，冷备不产生第二份
/// 房间事实」）。房间创建必须过 [`EngineGate::admit`]。
///
/// 用 `std::sync::Mutex` 而非 async 锁：这里只保护一个枚举值，且不得在
/// async handler 里持有跨 await 的锁（ADR-28）。
#[derive(Debug, Default)]
pub struct EngineGate {
    active: std::sync::Mutex<MediaEngine>,
}

impl EngineGate {
    /// 线上部署：LiveKit 在线，str0m 冷备。
    pub fn production() -> Self {
        Self {
            active: std::sync::Mutex::new(MediaEngine::LiveKit),
        }
    }

    /// 回滚演练：把冷备引擎升为在线引擎（需要显式运维动作），此时
    /// 不允许再创建 LiveKit 房间，避免两套房间事实并存。
    pub fn cold_drill() -> Self {
        Self {
            active: std::sync::Mutex::new(MediaEngine::Str0m),
        }
    }

    pub fn active(&self) -> MediaEngine {
        *self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 该引擎能否在本进程里拥有房间。只有一个答案可以是"能"。
    pub fn admit(&self, want: MediaEngine) -> std::result::Result<MediaEngine, EngineError> {
        let active = self.active();
        if want == active {
            return Ok(want);
        }
        if want == MediaEngine::Str0m {
            return Err(EngineError::ColdStandby(want.name()));
        }
        Err(EngineError::AlreadyOnline(active.name()))
    }
}
/// 一次出口分配的结果（每个观众一份）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct EgressPlan {
    /// 各订阅轨的目标码率（顺序 = 订阅顺序）。
    pub tracks: Vec<(TrackId, u64)>,
    /// (current, desired) —— 交给 BWE/pacer 的目标区间。
    pub bwe: (u64, u64),
}
/// 录制来源。ADR-25 只允许 `Client`。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode")]
pub enum RecordingMode {
    /// ADR-25 下的默认态：没有任何一侧在录。
    #[default]
    Off,
    /// 客户端侧录制：旗标由服务端持有并广播给全员，媒体数据不进服务端。
    Client {
        /// 上报"我这边正在录制"的参与者（主持人权限校验在
        /// [`Room::set_recording`]）。
        reported_by: String,
    },
}

/// 服务端 Egress 的拒绝结论（ADR-25：录制只允许客户端侧）。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EgressError {
    #[error(
        "ADR-25: server-side egress recording is disabled; only client-side recording is allowed"
    )]
    Disabled,
}

/// 房间创建的两类失败：引擎闸拒绝，或参数本身不合法。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CreateError {
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error(transparent)]
    Room(#[from] RoomError),
}
impl Room {
    pub fn is_recording(&self) -> bool {
        self.recording != RecordingMode::Off
    }

    /// 录制模式。ADR-25 下只可能是 `Off` 或 `Client`：服务端 Egress
    /// 不会被打开（见 [`Room::request_server_egress`]）。
    pub fn recording_mode(&self) -> &RecordingMode {
        &self.recording
    }

    /// 当前持有客户端录制旗标的参与者。
    pub fn recording_reported_by(&self) -> Option<&str> {
        match &self.recording {
            RecordingMode::Client { reported_by } => Some(reported_by),
            RecordingMode::Off => None,
        }
    }
    /// 这个房间的媒体事实由哪个引擎持有（ADR-25 单一在线闸的落点）。
    pub fn engine(&self) -> MediaEngine {
        self.engine
    }
    /// 出口码率分配器只在本地 SFU（str0m）路径有意义：LiveKit 的带宽估计
    /// 由 sidecar 自己算，我们这边的 `allocate_egress` 结果只能当参考。
    pub fn egress_is_local(&self) -> bool {
        self.engine == MediaEngine::Str0m
    }
    /// 录制**旗标**：仅主持人（合同把录制列为会议管控动作）。
    ///
    /// ADR-25 语义：这个开关只登记"有参与者正在客户端侧录制"，用于给全员
    /// 显示知情提示并驱动 [`crate::recording::RecordingSession`] 的同意流程。
    /// 它**不会**让服务端去起 LiveKit Egress——那条路是
    /// [`Room::request_server_egress`]，且恒被拒绝。
    pub fn set_recording(&mut self, actor: &str, recording: bool) -> Result<()> {
        self.require_host(actor)?;
        self.recording = if recording {
            RecordingMode::Client {
                reported_by: actor.to_string(),
            }
        } else {
            RecordingMode::Off
        };
        self.bump();
        self.audit(
            RoomAuditAction::RecordingFlag,
            None,
            actor,
            None,
            Some(if recording { "client_on" } else { "off" }),
        );
        Ok(())
    }

    /// 服务端 Egress 自动录制（ADR-25 关闭）。任何角色请求都是拒绝 + 留痕，
    /// 不存在可以把它打开的配置项。
    pub fn request_server_egress(
        &mut self,
        actor: &str,
        at_ms: u64,
    ) -> std::result::Result<(), EgressError> {
        let _ = at_ms;
        self.audit(
            RoomAuditAction::ServerEgress,
            Some(MemberErrorCode::Disabled),
            actor,
            None,
            Some("adr25_disabled"),
        );
        Err(EgressError::Disabled)
    }
    /// 观众订阅一路视频（`priority` 是权重：主讲 3、普通 1 之类）。
    pub fn subscribe_video(&mut self, viewer: &str, track: TrackId, priority: u64) -> Result<()> {
        let allocator = self
            .allocators
            .get_mut(viewer)
            .ok_or(RoomError::NotMember)?;
        allocator.set_video_track(track, priority);
        Ok(())
    }

    pub fn unsubscribe_video(&mut self, viewer: &str, track: TrackId) -> Result<()> {
        let allocator = self
            .allocators
            .get_mut(viewer)
            .ok_or(RoomError::NotMember)?;
        allocator.del_video_track(track);
        Ok(())
    }

    /// 按当前出口估算结算一次分配。`estimate_bps` 来自 BWE（或部署上限）。
    ///
    /// 没有订阅任何轨时返回空 `tracks` 与兜底 BWE 值——调用方据此把 pacer
    /// 降到探测档位，而不是继续按满码率发。
    pub fn allocate_egress(&mut self, viewer: &str, estimate_bps: u64) -> Result<EgressPlan> {
        let allocator = self
            .allocators
            .get_mut(viewer)
            .ok_or(RoomError::NotMember)?;
        allocator.set_egress_estimate(estimate_bps);
        allocator.on_tick();
        let mut tracks = Vec::new();
        let mut bwe = (0u64, 0u64);
        while let Some(out) = allocator.pop_output() {
            match out {
                crate::sfu::Output::Track(id, crate::sfu::Action::SetBitrate(bps)) => {
                    tracks.push((id, bps));
                }
                crate::sfu::Output::BweConfig(current, desired) => bwe = (current, desired),
            }
        }
        Ok(EgressPlan { tracks, bwe })
    }
}
