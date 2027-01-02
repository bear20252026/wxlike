//! P4/P5 通话房间的 HTTP 控制面（把 `wxlike-rtc` 的纯状态机接进平台）。
//!
//! `rtc::room` 只有状态机，没有存储、没有权限来源、没有路由——这个模块补那三层：
//!
//! * **注册表**：`conv_id -> Room`，进程内（通话是瞬时状态，重启即散，符合预期）；
//! * **成员资格**：直聊按 `d-a~b` 拆分、群按成员表、频道按社群成员表；
//! * **权限**：管控动作（静音他人/踢人/锁门/录制/移交）由 `Room` 内的角色裁决，
//!   这里只负责把 `RoomError` 翻译成 HTTP 语义。
//!
//! 房间不写消息序列号（ADR-7/不变式 3）：本模块只发系统事件，不碰信箱。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::call`]。

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use wxlike_rtc::room::{
    CreateError, EgressPlan, EngineGate, MediaEngine, MemberAction, MemberCommand, MemberError,
    Participant, Room, RoomError, Track,
};
use wxlike_rtc::token::{AccessRequest, ApiKeyPair, LiveKitIssuer};

/// 默认房间容量（合同只要求"房间制"，容量取产品常见值）。
pub const DEFAULT_CAPACITY: usize = 50;

/// 进程内房间注册表。通话状态不落库：进程重启 = 所有通话结束。
#[derive(Default)]
pub struct CallRegistry {
    rooms: Mutex<HashMap<String, Room>>,
}

impl CallRegistry {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Room>> {
        self.rooms.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn remove(&self, conv: &str) -> bool {
        self.lock().remove(conv).is_some()
    }
}

#[derive(Serialize, Clone)]
pub struct ParticipantView {
    pub user: String,
    pub role: &'static str,
    pub audio_muted: bool,
    pub video_muted: bool,
    pub hand_raised: bool,
    pub joined_at: u64,
}

impl From<&Participant> for ParticipantView {
    fn from(p: &Participant) -> Self {
        Self {
            user: p.user.clone(),
            role: p.role.as_str(),
            audio_muted: p.audio_muted,
            video_muted: p.video_muted,
            hand_raised: p.hand_raised,
            joined_at: p.joined_at,
        }
    }
}

/// 对外视图（拥有数据：调用方拿到锁释放后的快照）。
#[derive(Serialize, Clone)]
pub struct CallView {
    pub conv_id: String,
    pub live: bool,
    pub host: Option<String>,
    pub locked: bool,
    pub recording: bool,
    pub participants: Vec<ParticipantView>,
}

/// 流程内 LiveKit 配置：签发器只留在服务端，客户端永远拿不到 apiSecret。
pub(crate) struct LiveKitAccess {
    url: String,
    issuer: LiveKitIssuer,
}

impl LiveKitAccess {
    pub(crate) fn from_parts(url: &str, api_key: &str, api_secret: &str) -> Result<Self> {
        let url = url.trim();
        if !(url.starts_with("ws://") || url.starts_with("wss://")) {
            return Err(PlatformError::Storage(
                "WXLIKE_LIVEKIT_URL must start with ws:// or wss://".into(),
            ));
        }
        let pair = ApiKeyPair::new(api_key.trim(), api_secret.as_bytes()).map_err(|_| {
            PlatformError::Storage(
                "WXLIKE_LIVEKIT_API_KEY/API_SECRET rejected (empty key or short secret)".into(),
            )
        })?;
        Ok(Self {
            url: url.trim_end_matches('/').to_string(),
            issuer: LiveKitIssuer::new(pair),
        })
    }
}

/// 从部署环境读 RTC 引擎：未设置时维持 str0m 兼容画像；显式
/// `WXLIKE_RTC_ENGINE=livekit` 时缺任何一项 LiveKit 配置都拒绝启动（fail-closed）。
pub(crate) fn rtc_runtime_from_env() -> Result<(EngineGate, Option<LiveKitAccess>)> {
    let raw = std::env::var("WXLIKE_RTC_ENGINE").unwrap_or_default();
    let engine = if raw.trim().is_empty() {
        MediaEngine::Str0m
    } else {
        MediaEngine::parse(&raw).ok_or_else(|| {
            PlatformError::Storage("WXLIKE_RTC_ENGINE must be `livekit` or `str0m`".into())
        })?
    };
    if engine == MediaEngine::Str0m {
        return Ok((EngineGate::cold_drill(), None));
    }
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let access = LiveKitAccess::from_parts(
        &env("WXLIKE_LIVEKIT_URL"),
        &env("WXLIKE_LIVEKIT_API_KEY"),
        &env("WXLIKE_LIVEKIT_API_SECRET"),
    )
    .map_err(|_| {
        PlatformError::Storage(
            "WXLIKE_RTC_ENGINE=livekit requires WXLIKE_LIVEKIT_URL, WXLIKE_LIVEKIT_API_KEY and WXLIKE_LIVEKIT_API_SECRET"
                .into(),
        )
    })?;
    Ok((EngineGate::production(), Some(access)))
}

fn map_member_error(e: MemberError) -> PlatformError {
    match e {
        MemberError::NotMember | MemberError::Banned | MemberError::Forbidden => {
            PlatformError::Forbidden
        }
        MemberError::Full(_) | MemberError::Locked | MemberError::WrongEngine(..) => {
            PlatformError::Conflict("call room state does not allow livekit token".into())
        }
        MemberError::RoomClosed(_) | MemberError::IllegalState { .. } => {
            PlatformError::Blocked("call room is not accepting token requests")
        }
        MemberError::NoSuchDevice(_) | MemberError::BadInput(_) => {
            PlatformError::BadInput("malformed device")
        }
        MemberError::StaleRevision { .. } | MemberError::OutOfOrderSidecarState { .. } => {
            PlatformError::Conflict("call room revision moved".into())
        }
    }
}

fn validate_device(raw: &str) -> Result<&str> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.len() > 64
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(PlatformError::BadInput("malformed device identifier"));
    }
    Ok(raw)
}

/// 客户端入房凭证视图。token 只签发一次，服务端不落盘。
#[derive(Serialize, Clone)]
pub struct LiveKitTokenView {
    pub url: String,
    pub token: String,
    pub room: String,
    pub identity: String,
    pub device: String,
    pub expires_at_ms: u64,
    pub engine: &'static str,
}

fn map_room_error(e: RoomError) -> PlatformError {
    match e {
        RoomError::Full(_) => PlatformError::Conflict("call room is full".into()),
        RoomError::Locked => PlatformError::Forbidden,
        RoomError::NotMember => PlatformError::Forbidden,
        RoomError::AlreadyJoined => PlatformError::Conflict("already in the room".into()),
        RoomError::Banned => PlatformError::Forbidden,
        RoomError::Forbidden => PlatformError::Forbidden,
        RoomError::NoSuchParticipant => PlatformError::NotFound,
        RoomError::CannotKickHost => PlatformError::Forbidden,
        RoomError::BadCapacity => PlatformError::BadInput("capacity out of range"),
    }
}

impl Platform {
    /// 通话注册表（测试与运维用）。
    pub(crate) fn calls(&self) -> &CallRegistry {
        &self.calls
    }

    /// 会话成员判定：直聊按 `d-a~b`、群按成员表、频道按社群成员表。
    pub(crate) async fn conv_member_allowed(&self, conv: &str, user: &str) -> Result<bool> {
        let conv = validate::conv(conv)?;
        if let Some(rest) = conv.strip_prefix("d-") {
            let (a, b) = rest
                .split_once('~')
                .ok_or(PlatformError::BadInput("malformed direct conversation"))?;
            return Ok(a == user || b == user);
        }
        // #684 3B-2f：群成员缓存经关系事实端口（server RelationsService 注入）。
        if let Some(members) = self.rel_cached_group_members(conv).await? {
            return Ok(members.iter().any(|m| m == user));
        }
        // 频道：先看是不是频道，再按社群成员判定
        if let Some(community) = self.channel_community(conv).await? {
            return Ok(self.require_member(&community, user).await.is_ok());
        }
        Err(PlatformError::NotFound)
    }

    async fn require_call_member(&self, conv: &str, user: &str) -> Result<()> {
        if self.conv_member_allowed(conv, user).await? {
            Ok(())
        } else {
            Err(PlatformError::Forbidden)
        }
    }

    fn with_room<T>(&self, conv: &str, f: impl FnOnce(&mut Room) -> Result<T>) -> Result<T> {
        let mut guard = self.calls.lock();
        let room = guard.get_mut(conv).ok_or(PlatformError::NotFound)?;
        f(room)
    }

    pub(crate) async fn call_state(&self, conv: &str, user: &str) -> Result<Option<CallView>> {
        self.require_call_member(conv, user).await?;
        // 借用检查：先把需要的数据复制出来，再构造视图
        let mut guard = self.calls.lock();
        let Some(room) = guard.get_mut(conv) else {
            return Ok(None);
        };
        // 清理已空房间（所有人离开后房间自然结束）
        if room.is_empty() {
            guard.remove(conv);
            return Ok(None);
        }
        Ok(Some(CallView {
            conv_id: conv.to_string(),
            live: true,
            host: Some(room.host().to_string()),
            locked: room.is_locked(),
            recording: room.is_recording(),
            participants: room.roster().into_iter().map(Into::into).collect(),
        }))
    }

    pub(crate) async fn start_call(&self, conv: &str, user: &str, capacity: usize) -> Result<()> {
        self.require_call_member(conv, user).await?;
        let conv = validate::conv(conv)?.to_string();
        {
            let mut guard = self.calls.lock();
            if guard.contains_key(&conv) {
                return Err(PlatformError::Conflict("call already in progress".into()));
            }
            let id = crate::auth::random_hex(8);
            let want = self.rtc_gate.active();
            let room = Room::through_gate(
                &self.rtc_gate,
                &id,
                &conv,
                user,
                capacity,
                wxlike_core::types::now_ms(),
                want,
            )
            .map_err(|e| match e {
                CreateError::Room(re) => map_room_error(re),
                CreateError::Engine(err) => PlatformError::Internal(format!("rtc engine: {err}")),
            })?;
            guard.insert(conv.clone(), room);
        }
        self.audit(user, "call.start", &conv, "").await;
        Ok(())
    }

    pub(crate) async fn join_call(&self, conv: &str, user: &str) -> Result<()> {
        self.require_call_member(conv, user).await?;
        let conv = validate::conv(conv)?.to_string();
        let mut guard = self.calls.lock();
        let room = guard.get_mut(&conv).ok_or(PlatformError::NotFound)?;
        // 房主本来就在房里：重复 join 视为幂等成功（客户端重连场景）
        if room.participant(user).is_some() {
            return Ok(());
        }
        room.join(user, wxlike_core::types::now_ms())
            .map_err(map_room_error)?;
        Ok(())
    }

    pub(crate) fn leave_call(&self, conv: &str, user: &str) -> Result<()> {
        let conv = validate::conv(conv)?.to_string();
        let mut guard = self.calls.lock();
        let Some(room) = guard.get_mut(&conv) else {
            return Err(PlatformError::NotFound);
        };
        let outcome = room.leave(user).map_err(map_room_error)?;
        if outcome.ended {
            guard.remove(&conv);
        }
        Ok(())
    }

    pub(crate) fn mute_in_call(
        &self,
        conv: &str,
        actor: &str,
        target: &str,
        track: Track,
        muted: bool,
    ) -> Result<()> {
        self.with_room(conv, |room| {
            room.set_mute(actor, target, track, muted)
                .map(|_| ())
                .map_err(map_room_error)
        })
    }

    /// 全员静音（参照 spreed 的 force-mute）：主持人/管理员。
    pub(crate) fn mute_all_in_call(
        &self,
        conv: &str,
        actor: &str,
        track: Track,
        muted: bool,
    ) -> Result<usize> {
        self.with_room(conv, |room| {
            room.mute_all(actor, track, muted).map_err(map_room_error)
        })
    }

    pub(crate) fn kick_from_call(&self, conv: &str, actor: &str, target: &str) -> Result<()> {
        self.with_room(conv, |room| {
            room.kick(actor, target).map_err(map_room_error)
        })
    }

    pub(crate) fn lock_call(&self, conv: &str, actor: &str, locked: bool) -> Result<()> {
        self.with_room(conv, |room| {
            room.set_locked(actor, locked).map_err(map_room_error)
        })
    }

    pub(crate) fn record_call(&self, conv: &str, actor: &str, recording: bool) -> Result<()> {
        self.with_room(conv, |room| {
            room.set_recording(actor, recording).map_err(map_room_error)
        })
    }

    pub(crate) fn hand_in_call(&self, conv: &str, user: &str, raised: bool) -> Result<()> {
        self.with_room(conv, |room| {
            room.raise_hand(user, raised).map_err(map_room_error)
        })
    }

    pub(crate) fn transfer_call(&self, conv: &str, actor: &str, target: &str) -> Result<()> {
        self.with_room(conv, |room| {
            room.transfer_host(actor, target).map_err(map_room_error)
        })
    }

    /// 出口码率分配（参照 atm0s 的分配器）。`estimate_bps` 缺省用房间上限。
    pub(crate) fn call_egress(
        &self,
        conv: &str,
        user: &str,
        estimate_bps: u64,
    ) -> Result<EgressPlan> {
        self.with_room(conv, |room| {
            room.allocate_egress(user, estimate_bps)
                .map_err(map_room_error)
        })
    }

    /// 投递通话信令（offer/answer/ICE）。返回被队列上限挤掉的条数。
    pub(crate) fn post_call_signal(
        &self,
        conv: &str,
        actor: &str,
        signal: wxlike_rtc::signal::Signal,
    ) -> Result<usize> {
        self.with_room(conv, |room| {
            room.post_signal(actor, signal).map_err(map_room_error)
        })
    }

    /// 取走发给我的信令（读即清）。
    pub(crate) fn take_call_signals(
        &self,
        conv: &str,
        user: &str,
    ) -> Result<Vec<wxlike_rtc::signal::Signal>> {
        self.with_room(conv, |room| room.take_signals(user).map_err(map_room_error))
    }

    /// 签发 LiveKit 入房凭证：先校验会话成员，再让房间状态机落设备席位并
    /// 通过 `prepare_access` 的六道裁决，最后才由服务端签发器出 JWT。
    /// str0m 房间或未配置 LiveKit 时明确拒绝，不混用两套引擎。
    pub(crate) async fn issue_livekit_token(
        &self,
        conv: &str,
        user: &str,
        raw_device: &str,
    ) -> Result<LiveKitTokenView> {
        self.require_call_member(conv, user).await?;
        let device = validate_device(raw_device)?;
        if self.rtc_gate.active() != MediaEngine::LiveKit {
            return Err(PlatformError::Blocked("rtc engine is str0m"));
        }
        let access = self
            .livekit
            .as_ref()
            .ok_or(PlatformError::Unavailable("livekit not configured"))?;
        let conv = validate::conv(conv)?.to_string();
        let now = wxlike_core::types::now_ms();
        let request: AccessRequest = self.with_room(&conv, |room| {
            let has_seat = room
                .participant(user)
                .is_some_and(|p| p.devices.contains_key(device));
            if !has_seat {
                let outcome = room
                    .member_command(&MemberCommand {
                        actor: user.to_string(),
                        action: MemberAction::Join {
                            device: device.to_string(),
                        },
                        expected_revision: None,
                        at_ms: now,
                    })
                    .map_err(map_member_error)?;
                if outcome.state != wxlike_rtc::room::MemberState::Joining {
                    return Err(PlatformError::Conflict(
                        "device seat did not enter joining".into(),
                    ));
                }
            }
            room.prepare_access(user, device, &conv, now)
                .map_err(map_member_error)
        })?;
        let issued = access
            .issuer
            .issue(&request, now)
            .map_err(|e| PlatformError::Internal(format!("livekit token issue: {e}")))?;
        Ok(LiveKitTokenView {
            url: access.url.clone(),
            token: issued.token,
            room: issued.room,
            identity: issued.identity,
            device: issued.device,
            expires_at_ms: issued.expires_at_ms,
            engine: MediaEngine::LiveKit.name(),
        })
    }

    /// 显式启用 LiveKit 引擎（测试/嵌入装配用；生产用 `WXLIKE_RTC_ENGINE=livekit`）。
    pub fn with_rtc_livekit(mut self, url: &str, api_key: &str, api_secret: &str) -> Result<Self> {
        self.livekit = Some(LiveKitAccess::from_parts(url, api_key, api_secret)?);
        self.rtc_gate = EngineGate::production();
        Ok(self)
    }
}

pub(crate) fn require_body_target(body: &TargetBody) -> Result<String> {
    validate::id(&body.target).map(|s| s.to_string())
}

#[derive(serde::Deserialize)]
pub struct TargetBody {
    pub target: String,
}
