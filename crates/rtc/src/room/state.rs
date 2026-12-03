//! ADR-25 sidecar（LiveKit）状态机移植：参与者 / 连接状态、断开原因、房间关闭
//! 原因、名册事件规划，以及 [`Room::report_sidecar_state`] 等上报入口。

use super::*;

// ==================== ADR-25：sidecar 侧状态机（借自 LiveKit） ====================
//
// 本节的四个类型是对 LiveKit 官方实现的**移植**，不是"参考思路"：
//
// * [`SidecarParticipantState`] ← `livekit/rust-sdks` 的
//   `livekit/src/room/participant/mod.rs:39-45`（枚举成员）与
//   `livekit-protocol/src/livekit.rs` 的 `participant_info::State`
//   （数值 tag 与 `as_str_name`/`from_str_name`）；
// * [`SidecarConnectionState`] ← 同库 `livekit/src/room/mod.rs:290-295`；
// * [`DisconnectReason`] ← `livekit-protocol/src/livekit.rs` 的 `DisconnectReason`；
// * [`RoomCloseReason`] 与其到 `DisconnectReason` 的映射 ← 服务端
//   `livekit/livekit` 的 `pkg/rtc/types/interfaces.go:311-375`；
// * 状态"只前进"的 CAS 规则 ← 服务端 `pkg/rtc/participant.go:2333-2358`
//   （`updateState`）；房间关闭/空房判定 ← `pkg/rtc/room.go:754-822`
//   （`IsClosed`/`CloseIfEmpty`/`Close`）；依附参与者 ← `pkg/rtc/participant.go:615-622`。
//
// 逐段差异、改动与"没拿什么"见
// `third_party/reviews/patches/UP-LIVEKIT-RUSTSDK-room-participant.md`。

/// 上游 `livekit.ParticipantInfo_State`：sidecar 眼里这个连接走到哪一步了。
///
/// 顺序即 proto 的数值顺序（`JOINING=0 → JOINED=1 → ACTIVE=2 → DISCONNECTED=3`）。
/// 上游 `ParticipantImpl.updateState`（`pkg/rtc/participant.go:2333`）依赖的正是
/// 这个数值序：`state <= oldState` 一律当"乱序"忽略。所以 `PartialOrd` 不是
/// 顺手加的装饰，而是那条规则的载体——**不要**调整成员顺序。
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SidecarParticipantState {
    /// websocket 已连，但 sidecar 还没收到 offer（proto `JOINING = 0`）。
    #[default]
    Joining,
    /// sidecar 收到了 client offer（proto `JOINED = 1`）。
    Joined,
    /// ICE 连通性建立（proto `ACTIVE = 2`）。
    Active,
    /// WS 断开（proto `DISCONNECTED = 3`）。
    Disconnected,
}

impl SidecarParticipantState {
    /// proto 的枚举数值。与 sidecar/遥测对表时用这个，不要用我们内部的排序。
    pub fn tag(self) -> i32 {
        match self {
            Self::Joining => 0,
            Self::Joined => 1,
            Self::Active => 2,
            Self::Disconnected => 3,
        }
    }

    /// 上游 proto 的 `State::as_str_name()`（`livekit.rs` participant_info）。
    pub fn as_str_name(self) -> &'static str {
        match self {
            Self::Joining => "JOINING",
            Self::Joined => "JOINED",
            Self::Active => "ACTIVE",
            Self::Disconnected => "DISCONNECTED",
        }
    }

    /// 上游 proto 的 `State::from_str_name()`：认不出来即 `None`，不猜。
    pub fn from_str_name(raw: &str) -> Option<Self> {
        match raw {
            "JOINING" => Some(Self::Joining),
            "JOINED" => Some(Self::Joined),
            "ACTIVE" => Some(Self::Active),
            "DISCONNECTED" => Some(Self::Disconnected),
            _ => None,
        }
    }

    /// 上游 `updateState` 的核心一条：`if state <= oldState { 忽略 }`。
    ///
    /// 返回 `Some(old)` 表示这次报告应当生效，`None` 表示是乱序/重复报告，
    /// 调用方必须**原样保留旧状态**（上游连日志都只打 debug，不改状态）。
    /// 注意 `DISCONNECTED` 之后任何报告都会被判为乱序——这与上游一致，
    /// 一个已经结束的会话不会被迟到信令复活。
    pub fn advance(current: Self, next: Self) -> Option<Self> {
        if next <= current {
            None
        } else {
            Some(current)
        }
    }

    /// 上游 `ParticipantImpl.IsReady()`（`pkg/rtc/participant.go:632-641`）的
    /// 非迁移分支："JOINED 或 ACTIVE 才算ready"。上游注释写明了这条迁移路径
    /// （`JOINING -> ACTIVE -> DISCONNECTED`，没有 JoinResponse）不在此函数覆盖内，
    /// 我们不做连接迁移，所以只取非迁移分支。
    pub fn is_ready(self) -> bool {
        matches!(self, Self::Joined | Self::Active)
    }

    pub fn is_disconnected(self) -> bool {
        self == Self::Disconnected
    }

    /// `DISCONNECTED` 且上一站是 `ACTIVE` —— 上游据此才记录会话时长
    /// （`participant.go:2354-2357`），从 `JOINING` 直接掉线的不算一次完整会话。
    pub fn is_clean_disconnect_from(self, old: Self) -> bool {
        self == Self::Disconnected && old == Self::Active
    }

    /// sidecar 状态 → 我们的成员状态。
    ///
    /// `Disconnected` 落到 [`MemberState::Reconnecting`]（带宽限期），**不是**
    /// 上游的"立即移除参与者"（`pkg/rtc/room.go:1279-1280` 直接
    /// `RemoveParticipant`）。这是 ADR-25 下刻意的偏离：客户端网络抖动不该把
    /// 名册打散、把 `generation` 前滚一轮；宽限期结束后由 [`Room::tick`] 回收。
    pub fn to_member_state(self) -> MemberState {
        match self {
            Self::Joining | Self::Joined => MemberState::Joining,
            Self::Active => MemberState::Active,
            Self::Disconnected => MemberState::Reconnecting,
        }
    }

    /// 反向：我们的成员状态映射回 sidecar 语义（`Removed` 无对应值，
    /// 上游没有"被踢"这个参与者状态，只有 `DISCONNECTED` + 关闭原因）。
    pub fn from_member_state(state: MemberState) -> Self {
        match state {
            MemberState::Joining => Self::Joining,
            MemberState::Active => Self::Active,
            MemberState::Reconnecting | MemberState::Removed => Self::Disconnected,
            MemberState::Left => Self::Disconnected,
        }
    }
}

/// 上游 `livekit.ConnectionState`（`livekit/src/room/mod.rs:290-295`）：
/// **客户端**侧的连接状态，只有三值。注意它没有 `Disconnected` 之外的粒度，
/// 房间状态与参与者状态是三套不同的表，不能混用。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidecarConnectionState {
    #[default]
    Disconnected,
    Connected,
    Reconnecting,
}

/// 上游 `Room::update_connection_state`（`livekit/src/room/mod.rs:1224-1236`）
/// 的两条规则，原样落地：
///
/// 1. 状态没变 → 返回 `false`，**不发事件**（上游靠这个把重复的
///    `Reconnected` 折成一条）；
/// 2. 一旦进入 `Disconnected` 即**终态锁存**：后续任何状态变化都不再上报
///    （上游 `if ... || self.disconnected.load() { return false }`）。
///    断线后还能"复活"等于两份房间事实并存。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConnectionStateTracker {
    state: SidecarConnectionState,
    disconnected: bool,
}

impl ConnectionStateTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> SidecarConnectionState {
        self.state
    }

    /// `true` = 状态确实变了（调用方据此派发 `ConnectionStateChanged`）。
    pub fn update(&mut self, next: SidecarConnectionState) -> bool {
        if self.state == next || self.disconnected {
            return false;
        }
        if next == SidecarConnectionState::Disconnected {
            self.disconnected = true;
        }
        self.state = next;
        true
    }

    pub fn is_disconnected(&self) -> bool {
        self.disconnected
    }
}

/// 上游 proto 的 `DisconnectReason`（`livekit-protocol/src/livekit.rs`，
/// tag 0..=16，注释即上游原文的中文摘要）。这是 sidecar 给出的**关闭原因**，
/// 我们把它原样记进房间审计：`Removed`/`Left` 这类内部状态说不清"为什么"，
/// 而排障要的正是这个。
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
#[repr(i32)]
pub enum DisconnectReason {
    /// 判别值即上游 proto 的 tag：变体顺序 0..=16 与 proto 一一对应，
    /// 只显式锚定 0，其余由编译器顺序编号（见 [`Self::tag`]）。
    #[default]
    UnknownReason = 0,
    /// 客户端主动断开
    ClientInitiated,
    /// 同名 identity 的另一个参与者进来了（顶号）
    DuplicateIdentity,
    /// 服务实例正在下线
    ServerShutdown,
    /// RoomService.RemoveParticipant 被调用（即我们的 kick）
    ParticipantRemoved,
    /// RoomService.DeleteRoom 被调用
    RoomDeleted,
    /// 客户端想恢复一个服务端并不认识的会话
    StateMismatch,
    /// 客户端没能完成入房
    JoinFailure,
    /// 服务端要求把连接迁到别处（我们不迁移）
    Migration,
    /// 信令 WS 意外关闭
    SignalClose,
    /// 所有 Standard/Ingress 参与者都走了，房间被关闭
    RoomClosed,
    /// SIP 被叫没应答
    UserUnavailable,
    /// SIP 被叫拒接（忙线）
    UserRejected,
    /// SIP 信令失败或响应异常
    SipTrunkFailure,
    /// 服务端判定该会话超时
    ConnectionTimeout,
    /// 媒体流失败或媒体超时
    MediaFailure,
    /// agent 侧出错
    AgentError,
}

impl DisconnectReason {
    /// proto 数值（与 sidecar 对齐用）。就是 `#[repr(i32)]` 的判别值本身，
    /// 不再有第二份数字表可以走偏。
    pub fn tag(self) -> i32 {
        self as i32
    }

    /// 上游 proto 的 `as_str_name()`：稳定的 SCREAMING_SNAKE 字符串，
    /// 直接进审计表的 `code`/`detail` 列。
    pub fn as_str_name(self) -> &'static str {
        match self {
            Self::UnknownReason => "UNKNOWN_REASON",
            Self::ClientInitiated => "CLIENT_INITIATED",
            Self::DuplicateIdentity => "DUPLICATE_IDENTITY",
            Self::ServerShutdown => "SERVER_SHUTDOWN",
            Self::ParticipantRemoved => "PARTICIPANT_REMOVED",
            Self::RoomDeleted => "ROOM_DELETED",
            Self::StateMismatch => "STATE_MISMATCH",
            Self::JoinFailure => "JOIN_FAILURE",
            Self::Migration => "MIGRATION",
            Self::SignalClose => "SIGNAL_CLOSE",
            Self::RoomClosed => "ROOM_CLOSED",
            Self::UserUnavailable => "USER_UNAVAILABLE",
            Self::UserRejected => "USER_REJECTED",
            Self::SipTrunkFailure => "SIP_TRUNK_FAILURE",
            Self::ConnectionTimeout => "CONNECTION_TIMEOUT",
            Self::MediaFailure => "MEDIA_FAILURE",
            Self::AgentError => "AGENT_ERROR",
        }
    }

    /// 上游 proto 的 `from_str_name()`。未知值 → `None`（审计宁缺不猜）。
    pub fn from_str_name(raw: &str) -> Option<Self> {
        Some(match raw {
            "UNKNOWN_REASON" => Self::UnknownReason,
            "CLIENT_INITIATED" => Self::ClientInitiated,
            "DUPLICATE_IDENTITY" => Self::DuplicateIdentity,
            "SERVER_SHUTDOWN" => Self::ServerShutdown,
            "PARTICIPANT_REMOVED" => Self::ParticipantRemoved,
            "ROOM_DELETED" => Self::RoomDeleted,
            "STATE_MISMATCH" => Self::StateMismatch,
            "JOIN_FAILURE" => Self::JoinFailure,
            "MIGRATION" => Self::Migration,
            "SIGNAL_CLOSE" => Self::SignalClose,
            "ROOM_CLOSED" => Self::RoomClosed,
            "USER_UNAVAILABLE" => Self::UserUnavailable,
            "USER_REJECTED" => Self::UserRejected,
            "SIP_TRUNK_FAILURE" => Self::SipTrunkFailure,
            "CONNECTION_TIMEOUT" => Self::ConnectionTimeout,
            "MEDIA_FAILURE" => Self::MediaFailure,
            "AGENT_ERROR" => Self::AgentError,
            _ => return None,
        })
    }
}

/// 上游 `types.RoomCloseReason`（服务端 `pkg/rtc/types/interfaces.go:311-320`）。
/// 六个值、`String()` 的名字、以及"房间关闭原因 ⇒ 参与者关闭原因"那张表
/// （同文件 360-375 行，注释写明目的是"两边永远不能对不上"）都照抄。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RoomCloseReason {
    #[default]
    Unknown,
    /// RoomService.DeleteRoom
    ApiDelete,
    /// 空房超时（`empty_timeout` / `departure_timeout` 到点）
    IdleTimeout,
    /// 服务实例下线
    ServerShutdown,
    /// 被新的同名房间顶掉
    Superseded,
    /// 房间没能开起来
    OpenFailed,
}

impl RoomCloseReason {
    /// 上游 `RoomCloseReason.String()`。
    pub fn as_str_name(self) -> &'static str {
        match self {
            Self::Unknown => "UNKNOWN",
            Self::ApiDelete => "API_DELETE",
            Self::IdleTimeout => "IDLE_TIMEOUT",
            Self::ServerShutdown => "SERVER_SHUTDOWN",
            Self::Superseded => "SUPERSEDED",
            Self::OpenFailed => "OPEN_FAILED",
        }
    }

    pub fn from_str_name(raw: &str) -> Option<Self> {
        Some(match raw {
            "UNKNOWN" => Self::Unknown,
            "API_DELETE" => Self::ApiDelete,
            "IDLE_TIMEOUT" => Self::IdleTimeout,
            "SERVER_SHUTDOWN" => Self::ServerShutdown,
            "SUPERSEDED" => Self::Superseded,
            "OPEN_FAILED" => Self::OpenFailed,
            _ => return None,
        })
    }

    /// 上游 `RoomCloseReason.ToParticipantCloseReason()` 的等价表，落到
    /// Rust SDK 那一侧实际使用的 [`DisconnectReason`]（`Room::close(reason)`）：
    ///
    /// * `API_DELETE` → `ROOM_DELETED`（上游 `ServiceRequestDeleteRoom`）
    /// * `IDLE_TIMEOUT` / `SUPERSEDED` → `ROOM_CLOSED`（上游 `RoomClosed`）
    /// * `SERVER_SHUTDOWN` → `SERVER_SHUTDOWN`（上游 `RoomManagerStop`）
    /// * 其余 → `UNKNOWN_REASON`（上游 `ParticipantCloseReasonNone`）
    ///
    /// 这张表存在的意义：客户端只会看到一个原因，房间审计里是另一个，
    /// 两者必须是同一次决定的两个投影，不能各编各的。
    pub fn to_disconnect_reason(self) -> DisconnectReason {
        match self {
            Self::ApiDelete => DisconnectReason::RoomDeleted,
            Self::IdleTimeout | Self::Superseded => DisconnectReason::RoomClosed,
            Self::ServerShutdown => DisconnectReason::ServerShutdown,
            Self::Unknown | Self::OpenFailed => DisconnectReason::UnknownReason,
        }
    }
}

/// 上游 `Room.onStateChange`（服务端 `pkg/rtc/room.go:1227-1281`）在状态变更时
/// 做的两件副作用，移植成显式的结论而不是隐藏行为：
///
/// * `ACTIVE` → 订阅既有轨道 + 上报 `telemetry.ParticipantActive`；
/// * `DISCONNECTED` → `RemoveParticipant`。
///
/// 我们的 `DISCONNECTED` 分支改成宽限期回收（见
/// [`SidecarParticipantState::to_member_state`]），所以这里只保留"要做什么"
/// 的清单，具体动作由 [`Room::report_sidecar_state`] 的调用方执行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidecarStateEffect {
    /// 该参与者现在活了：把房间里已有的轨道订阅给它（上游 `subscribeToExistingTracks`）。
    SubscribeExistingTracks,
    /// 上报入房成功指标（上游 `telemetry.ParticipantActive`）。我们落到房间审计。
    ReportActive,
    /// 掉线：席位进入宽限期。
    BeginReconnectGrace,
}

/// 一次 sidecar 状态回报的结论（[`Room::report_sidecar_state`] 的返回）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidecarStateReport {
    /// `false` = 这条回报是乱序/重复，**没有**改动任何状态（上游同法）。
    pub applied: bool,
    pub previous: SidecarParticipantState,
    pub current: SidecarParticipantState,
    /// 房间侧要跟着做的事，顺序即上游 `Room.onStateChange` 里的先后。
    pub effects: Vec<SidecarStateEffect>,
}

/// sidecar 房间事件（上游 `livekit::RoomEvent` 里与"名册"有关的那一小撮，
/// `livekit/src/room/mod.rs:107-...`）。
///
/// 只移植名册相关分支：轨道/数据通道/chat/e2ee 那些事件归 sidecar 自己，
/// ADR-25 下 Rust 侧不重复派发（否则同一件事会有两个订阅者、两份事实）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidecarRoomEvent {
    /// 新参与者进房（上游 `ParticipantConnected`）。
    ParticipantConnected(String),
    /// 参与者变为可用、可以收数据（上游 `ParticipantActive`：**边沿**触发）。
    ParticipantActive(String),
    /// 参与者离房（上游 `ParticipantDisconnected`）。
    ParticipantDisconnected(String, DisconnectReason),
    /// 一批名册更新结束（上游 `ParticipantsUpdated`：**每批只发一次**）。
    ParticipantsUpdated(Vec<String>),
    /// 房间连接状态变化（上游 `ConnectionStateChanged`）。
    ConnectionStateChanged(SidecarConnectionState),
}

/// 上游 `Room` 名册更新的事件序（`livekit/src/room/mod.rs:1292-1350`）。
///
/// 这四条顺序规则是**实测出来的**，不是我们发明的：
///
/// 1. `state == DISCONNECTED` 且这个 sid 我们根本不认识 → 什么都不发
///    （上游注释："Ignore, just received the ParticipantInfo but the
///    participant is already disconnected"）；认识的话**只**发
///    `ParticipantDisconnected` 就返回 —— 上游那一支没有把参与者 push 进
///    `participants`，所以批尾的 `ParticipantsUpdated` 也不发；
/// 2. 已认识：**只在"从非 Active 变 Active"的边沿**发 `ParticipantActive`，
///    重复的 ACTIVE 不再发（上游先记 `already_active` 再 `update_info`）；
/// 3. 不认识：**先** `ParticipantConnected`，**再**（若已经是 ACTIVE）**补一条**
///    `ParticipantActive`，然后才 `update_info` 补轨道；
/// 4. 整批处理完才发**一条** `ParticipantsUpdated`，不是每人一条。
pub fn plan_participant_events(
    known: bool,
    already_active: bool,
    reported: SidecarParticipantState,
    identity: &str,
) -> Vec<SidecarRoomEvent> {
    let mut out = Vec::new();
    let active = reported == SidecarParticipantState::Active;
    if reported == SidecarParticipantState::Disconnected {
        if known {
            // 上游顺序：先 `update_info`（拿到正确的断开原因），再派发断开。
            out.push(SidecarRoomEvent::ParticipantDisconnected(
                identity.to_string(),
                DisconnectReason::UnknownReason,
            ));
        }
        return out;
    }
    if known {
        if !already_active && active {
            out.push(SidecarRoomEvent::ParticipantActive(identity.to_string()));
        }
    } else {
        out.push(SidecarRoomEvent::ParticipantConnected(identity.to_string()));
        if active {
            // 上游：新参与者一进来就是 ACTIVE，Connected 之后紧跟一条 Active。
            out.push(SidecarRoomEvent::ParticipantActive(identity.to_string()));
        }
    }
    out.push(SidecarRoomEvent::ParticipantsUpdated(vec![
        identity.to_string()
    ]));
    out
}
/// sidecar 状态迁移生效之后的房间副作用，与上游 `Room.onStateChange`
/// （`pkg/rtc/room.go:1227-1281`）一一对应。
fn sidecar_effects(next: SidecarParticipantState) -> Vec<SidecarStateEffect> {
    match next {
        // ACTIVE 分支：先订阅既有轨道，再上报指标。
        SidecarParticipantState::Active => vec![
            SidecarStateEffect::SubscribeExistingTracks,
            SidecarStateEffect::ReportActive,
        ],
        SidecarParticipantState::Disconnected => vec![SidecarStateEffect::BeginReconnectGrace],
        SidecarParticipantState::Joining | SidecarParticipantState::Joined => Vec::new(),
    }
}
impl Room {
    /// sidecar 房间名（发给 LiveKit 的那个）。
    pub fn sidecar_room(&self) -> &str {
        &self.sidecar_room
    }
    /// sidecar 回报某个设备席位的参与者状态。
    ///
    /// 这里是上游 `ParticipantImpl.updateState`（`pkg/rtc/participant.go:2333-2358`）
    /// 的行为移植：**乱序报告被忽略且不改任何状态**，只有严格前进才生效。
    /// 数值序即 proto 序（JOINING < JOINED < ACTIVE < DISCONNECTED），所以
    /// 已经 `ACTIVE` 的席位不会再被一条迟到的 `JOINED` 打回去，已经
    /// `DISCONNECTED` 的席位也不会被迟到的 `ACTIVE` 复活。
    ///
    /// 生效之后的房间副作用见 [`SidecarStateEffect`]，与上游
    /// `Room.onStateChange`（`pkg/rtc/room.go:1227-1281`）一一对应：
    /// `ACTIVE` → 订阅既有轨道 + 上报入房成功；`DISCONNECTED` → 上游立刻移除，
    /// 我们改为进入重连宽限期（刻意的偏离，理由见
    /// [`SidecarParticipantState::to_member_state`]）。
    pub fn report_sidecar_state(
        &mut self,
        user: &str,
        device: &str,
        next: SidecarParticipantState,
        at_ms: u64,
    ) -> std::result::Result<SidecarStateReport, MemberError> {
        if let Some(reason) = self.closed {
            return Err(MemberError::RoomClosed(reason));
        }
        let p = self.participants.get(user).ok_or(MemberError::NotMember)?;
        let seat = p
            .devices
            .get(device)
            .ok_or_else(|| MemberError::NoSuchDevice(device.to_string()))?;
        let current = seat.sidecar;
        let Some(old) = SidecarParticipantState::advance(current, next) else {
            // 上游对乱序只打 debug 日志、不动状态；我们把"被忽略"这件事留痕，
            // 因为它正是排障时想知道的"sidecar 报晚了还是报错了"。
            return Ok(self.record_ignored_sidecar_state(user, device, current, at_ms));
        };
        let effects = sidecar_effects(next);
        self.commit_sidecar_state(user, device, next, at_ms)?;
        // 上游只在 `ACTIVE -> DISCONNECTED` 时记一次会话时长
        // （`participant.go:2354-2357`）：从 JOINING 直接掉线的不算完整会话。
        let detail = if next.is_clean_disconnect_from(old) {
            "active_to_disconnected"
        } else {
            next.as_str_name()
        };
        self.audit_at(
            RoomAuditAction::MemberChanged,
            None,
            user,
            Some(user),
            Some(device),
            Some(at_ms),
            Some(detail),
        );
        Ok(SidecarStateReport {
            applied: true,
            previous: old,
            current: next,
            effects,
        })
    }

    /// 生效那一步：proto 状态、我们的席位状态、宽限截止三张表一起前滚。
    /// `DISCONNECTED` 起宽限期，其余状态一律清零。
    fn commit_sidecar_state(
        &mut self,
        user: &str,
        device: &str,
        next: SidecarParticipantState,
        at_ms: u64,
    ) -> std::result::Result<(), MemberError> {
        let p = self
            .participants
            .get_mut(user)
            .ok_or(MemberError::NotMember)?;
        let seat = p
            .devices
            .get_mut(device)
            .ok_or_else(|| MemberError::NoSuchDevice(device.to_string()))?;
        seat.sidecar = next;
        seat.state = next.to_member_state();
        if next == SidecarParticipantState::Disconnected {
            seat.grace_until_ms = at_ms.saturating_add(self.reconnect_grace_ms);
        } else {
            seat.grace_until_ms = 0;
        }
        p.refresh();
        self.bump();
        Ok(())
    }

    /// 一条被判定为乱序的回报：留 `OutOfOrderSidecarState` 审计，状态不变。
    fn record_ignored_sidecar_state(
        &mut self,
        user: &str,
        device: &str,
        current: SidecarParticipantState,
        at_ms: u64,
    ) -> SidecarStateReport {
        self.audit_at(
            RoomAuditAction::MemberChanged,
            Some(MemberErrorCode::OutOfOrderSidecarState),
            user,
            Some(user),
            Some(device),
            Some(at_ms),
            Some(current.as_str_name()),
        );
        SidecarStateReport {
            applied: false,
            previous: current,
            current,
            effects: Vec::new(),
        }
    }

    /// 该席位当前对 sidecar 报的状态（诊断/给客户端的快照）。
    pub fn sidecar_state(&self, user: &str, device: &str) -> Option<SidecarParticipantState> {
        self.participants
            .get(user)
            .and_then(|p| p.devices.get(device))
            .map(|seat| seat.sidecar)
    }
}
