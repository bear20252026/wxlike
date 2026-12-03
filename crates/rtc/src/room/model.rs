//! 房间核心领域模型：角色 / 成员状态 / 设备席位 / 参与者、房间错误与常量、
//! [`Room`] 结构体本身与只读访问器。
//!
//! 本模块只放数据形状与字段访问；状态迁移与编排见 `service` / `member` /
//! `commands` / `lifecycle` / `state` / `audit` / `engine` 各子模块。

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::sfu::EgressBitrateAllocator;

use super::*;

/// 房间内角色。
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Member,
    Moderator,
    Host,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Member => "member",
            Self::Moderator => "moderator",
            Self::Host => "host",
        }
    }

    pub(super) fn can_moderate(&self) -> bool {
        matches!(self, Self::Host | Self::Moderator)
    }
}

/// 静音维度：音频与视频独立（只关摄像头仍可说话）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Track {
    Audio,
    Video,
}

/// 成员在房间里的状态。这是**服务端事实**：客户端只能报告自己看到的，
/// 最终以这里的值为准（合同 §3.7 的"名册由服务端裁决"）。
///
/// ```text
///  ──join──► Joining ──mark_active──► Active ──disconnect──► Reconnecting
///              │                       │                        │
///              │                       │                        ├─reconnect─► Joining
///              └──────leave/timeout────┴───────leave────────────┘──► 席位清空 ⇒ Left
///                                              kick/封禁 ⇒ Removed（ban 名单）
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberState {
    /// 席位已占住，凭证已签发或待签发，sidecar 还没回报连上。
    #[default]
    Joining,
    /// 已连上，允许收发（静音只影响上行，见 `Participant::audio_muted`）。
    Active,
    /// 掉线宽限期内：席位与名册保留，但旧令牌已不可信，需要重新入房。
    Reconnecting,
    /// 已离席（可再次加入，不进 ban 名单）。
    Left,
    /// 被踢或成员资格被撤销：房间存活期间不可再进。
    Removed,
}

impl MemberState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Joining => "joining",
            Self::Active => "active",
            Self::Reconnecting => "reconnecting",
            Self::Left => "left",
            Self::Removed => "removed",
        }
    }

    /// 该状态是否可以持有媒体席位（sidecar 连接是否算数）。
    pub fn holds_media(self) -> bool {
        matches!(self, Self::Joining | Self::Active | Self::Reconnecting)
    }

    /// 是否可以再签一枚入房凭证。`Removed` 永远不行。
    pub fn may_receive_token(self) -> bool {
        matches!(self, Self::Joining | Self::Active | Self::Reconnecting)
    }
}

/// 一个设备席位的状态。设备是入房凭证的绑定对象（user + device 才唯一）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeviceSeat {
    pub state: MemberState,
    /// 最近一次状态变更的房间水印（`Room::revision`），用于拒绝重放的旧快照。
    pub revision: u64,
    /// `Reconnecting` 的宽限截止时间（毫秒）；其它状态为 0。
    pub grace_until_ms: u64,
    /// sidecar（LiveKit）自己那套参与者状态。**只前进不后退**，规则见
    /// [`SidecarParticipantState::advance`]。与 [`DeviceSeat::state`] 是两回事：
    /// 前者是"sidecar 报告到哪一步"，后者是"我们的房间决定到哪一步"。
    #[serde(default)]
    pub sidecar: SidecarParticipantState,
}

impl Default for DeviceSeat {
    fn default() -> Self {
        Self {
            state: MemberState::Joining,
            revision: 0,
            grace_until_ms: 0,
            sidecar: SidecarParticipantState::default(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Participant {
    pub user: String,
    pub role: Role,
    pub audio_muted: bool,
    pub video_muted: bool,
    pub hand_raised: bool,
    pub joined_at: u64,
    /// 设备席位表。旧的 str0m 入房路径（[`Room::join`]）不登记设备，
    /// 此时为空但 `state` 仍是 `Active`，保持既有路由行为不变。
    #[serde(default)]
    pub devices: std::collections::BTreeMap<String, DeviceSeat>,
    /// 由设备席位聚合出的用户级状态。
    #[serde(default)]
    pub state: MemberState,
}

impl Participant {
    pub(super) fn new(user: &str, role: Role, now_ms: u64, state: MemberState) -> Self {
        Self {
            user: user.to_string(),
            role,
            audio_muted: false,
            video_muted: false,
            hand_raised: false,
            joined_at: now_ms,
            devices: Default::default(),
            state,
        }
    }

    /// 该用户在指定状态下是否还可以收发媒体（无设备席位时看用户级状态）。
    pub fn holds_media(&self, device: Option<&str>) -> bool {
        match device {
            None => self.state.holds_media(),
            Some(d) => self.devices.get(d).is_some_and(|s| s.state.holds_media()),
        }
    }

    /// 刷新用户级状态（由设备席位聚合）。
    pub(super) fn refresh(&mut self) {
        self.state = aggregate(&self.devices, self.state);
    }
}

/// 席位聚合：按 Active > Joining > Reconnecting > Left/Removed 的优先级取，
/// 只要有任一设备还在房里，用户就算在房里。
fn aggregate(
    devices: &std::collections::BTreeMap<String, DeviceSeat>,
    fallback: MemberState,
) -> MemberState {
    if devices.is_empty() {
        return fallback;
    }
    for want in [
        MemberState::Active,
        MemberState::Joining,
        MemberState::Reconnecting,
    ] {
        if devices.values().any(|s| s.state == want) {
            return want;
        }
    }
    if devices.values().all(|s| s.state == MemberState::Removed) {
        MemberState::Removed
    } else {
        MemberState::Left
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RoomError {
    #[error("room is full ({0} seats)")]
    Full(usize),
    #[error("room is locked")]
    Locked,
    #[error("not a participant")]
    NotMember,
    #[error("already in the room")]
    AlreadyJoined,
    #[error("removed from this room earlier")]
    Banned,
    #[error("insufficient role")]
    Forbidden,
    #[error("no such participant")]
    NoSuchParticipant,
    #[error("cannot kick the host")]
    CannotKickHost,
    #[error("capacity must be between 2 and 1000")]
    BadCapacity,
}

pub type Result<T> = std::result::Result<T, RoomError>;

/// 离开房间的结果：主持人离开会移交，最后一人离开则房间结束。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaveOutcome {
    pub new_host: Option<String>,
    pub ended: bool,
}
/// 每个收件人的信令积压上限（ICE trickle 高峰够用，又不至于 OOM）。
pub const SIGNAL_QUEUE_CAP: usize = 64;

/// 一次入房凭证的默认寿命（毫秒）。到期必须回信令面重新入房。
pub const ACCESS_TTL_MS: u64 = 60_000;
/// 掉线宽限期：超过即释放席位（与直播侧 `RECONNECT_GRACE_MS` 同值）。
pub const RECONNECT_GRACE_MS: u64 = 60_000;
/// 待落库审计的排队上限。通话房间是短生命周期对象，超量说明有人在刷命令；
/// 溢出只丢最旧的、并计数上报，绝不静默丢弃整个房间。
pub const AUDIT_QUEUE_CAP: usize = 512;

/// 上游 proto `Room.empty_timeout` 的默认值（秒），取自服务端
/// `config-sample.yaml:246`（`#   empty_timeout: 300`）。
pub const DEFAULT_EMPTY_TIMEOUT_SECS: u64 = 300;
/// 上游 proto `Room.departure_timeout` 的默认值（秒），取自同文件 248 行
/// （`#   departure_timeout: 20`）。给"人刚走"留出重连窗口，比空房超时短得多。
pub const DEFAULT_DEPARTURE_TIMEOUT_SECS: u64 = 20;
#[derive(Clone, Debug)]
pub struct Room {
    pub(super) id: String,
    /// 房间归属（群/频道 id），空表示临时房间。
    pub(super) owner_conv: String,
    pub(super) host: String,
    pub(super) locked: bool,
    pub(super) recording: RecordingMode,
    pub(super) capacity: usize,
    pub(super) participants: BTreeMap<String, Participant>,
    /// 被踢名单：房间存活期间不可再进。
    pub(super) banned: HashSet<String>,
    /// 每个观众一个出口码率分配器（参照 atm0s 的 EgressBitrateAllocator）。
    pub(super) allocators: HashMap<String, EgressBitrateAllocator>,
    /// 通话信令队列（offer/answer/ICE），只在房间存活期间存在。
    pub(super) signals: crate::signal::SignalBox,
    pub(super) created_at: u64,
    /// ADR-25：这个房间的媒体事实由哪个引擎持有。一个房间只认一个引擎。
    pub(super) engine: MediaEngine,
    /// 名册/管控状态的水印。每次生效的变更 +1；被拒的变更不动它。
    pub(super) revision: u64,
    /// 成员代次。进出房/撤销即 +1，绑定它的凭证与媒体密钥整代失效。
    pub(super) generation: u64,
    /// sidecar 侧房间名（LiveKit room name）。
    pub(super) sidecar_room: String,
    /// 掉线宽限期（毫秒），可由 [`Room::with_reconnect_grace`] 调整（测试用）。
    pub(super) reconnect_grace_ms: u64,
    pub(super) pending_audit: std::collections::VecDeque<RoomAuditEntry>,
    pub(super) audit_seq: u64,
    pub(super) audit_dropped: u64,
    /// 上游 `Room.closed`（`pkg/rtc/room.go:136`）那根 channel 的值语义版本：
    /// `Some(reason)` 即房间已关闭且**不可逆**（`Close` 是幂等的，见
    /// [`Room::close`]）。`None` 是开放中。
    pub(super) closed: Option<RoomCloseReason>,
    /// 上游 `protoRoom.CreationTime` 对应的"空房计时起点"（毫秒）。
    pub(super) first_joined_at_ms: u64,
    /// 上游 `Room.LastLeftAt()`（秒）的毫秒版：最后一次"独立成员全部离席"的时刻。
    /// `0` 表示从未有人离开过——上游正是用 `FirstJoinedAt()>0 && LastLeftAt()>0`
    /// 来区分"空房超时"和"离席超时"两种计时起点。
    pub(super) last_left_at_ms: u64,
    /// 上游 proto `Room.empty_timeout`（秒）。默认 300，取自服务端
    /// `config-sample.yaml:246` 的 `empty_timeout: 300`。
    pub(super) empty_timeout_secs: u64,
    /// 上游 proto `Room.departure_timeout`（秒）。默认 20，取自同文件
    /// `departure_timeout: 20`。
    pub(super) departure_timeout_secs: u64,
    /// 依附参与者（上游 `ParticipantImpl.IsDependent()`，
    /// `pkg/rtc/participant.go:615-622`）：agent/egress 这类连接**不决定房间
    /// 生死**。上游是从 grants 现算，我们的 grants 只在签发那一刻过手，
    /// 所以在 [`Room::mark_dependent`] 落一次，由调用方用
    /// `AccessClaims::is_dependent` 的结论喂进来。
    pub(super) dependent: HashSet<String>,
}

/// 由会话 id 与房间 id 推出稳定且可反查的 sidecar 房间名。
/// 名字里只有 id，没有标题/用户昵称，避免房间名泄露群名。
pub(super) fn sidecar_room_name(engine: MediaEngine, conv: &str, id: &str) -> String {
    let scope = match engine {
        MediaEngine::LiveKit => "call",
        MediaEngine::Str0m => "cold",
    };
    if conv.is_empty() {
        format!("wxlike-{scope}-temp-{id}")
    } else {
        format!("wxlike-{scope}-{conv}-{id}")
    }
}
impl Room {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn owner_conv(&self) -> &str {
        &self.owner_conv
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }
    /// 名册/管控水印。客户端把它当作"我看到的房间快照版本"带回来做 CAS。
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 成员代次：凭证与媒体密钥 epoch 绑定它，进出房即前滚。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 掉线宽限期（毫秒）。
    pub fn reconnect_grace_ms(&self) -> u64 {
        self.reconnect_grace_ms
    }

    /// 测试/部署调宽限期用（0 表示掉线即释放席位）。
    pub fn with_reconnect_grace(mut self, grace_ms: u64) -> Self {
        self.reconnect_grace_ms = grace_ms;
        self
    }
    pub fn created_at(&self) -> u64 {
        self.created_at
    }

    pub fn len(&self) -> usize {
        self.participants.len()
    }

    pub fn is_empty(&self) -> bool {
        self.participants.is_empty()
    }

    pub fn participant(&self, user: &str) -> Option<&Participant> {
        self.participants.get(user)
    }

    pub fn roster(&self) -> Vec<&Participant> {
        self.participants.values().collect()
    }
}
