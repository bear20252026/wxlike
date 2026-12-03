//! 房间生命周期与既有管控编排：构造（含引擎闸）、入房 / 离房、静音 / 踢人 /
//! 锁门 / 录制旗标 / 转让主持 / 角色 / 举手等主持人动作。

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::sfu::{EgressBitrateAllocator, DEFAULT_MAX_EGRESS_BPS};

use super::model::sidecar_room_name;
use super::*;

impl Room {
    /// 兼容入口：既有路由（`/api/call/*`）创建的仍是 **str0m 冷备**房间——
    /// 它的媒体面靠 QUIC 信令里的 SDP/ICE 协商，正是 ADR-25 里要退役的那条路。
    /// 新链路请用 [`Room::livekit`]；把路由切过去的需求写在
    /// `integration-requests/G09/153-*.yaml` 里交给 G00。
    pub fn new(
        id: &str,
        owner_conv: &str,
        host: &str,
        capacity: usize,
        now_ms: u64,
    ) -> Result<Self> {
        Self::with_engine(id, owner_conv, host, capacity, now_ms, MediaEngine::Str0m)
    }

    /// ADR-25 线上房间：媒体面归 LiveKit sidecar，本对象只持名册与授权事实。
    pub fn livekit(
        id: &str,
        owner_conv: &str,
        host: &str,
        capacity: usize,
        now_ms: u64,
    ) -> Result<Self> {
        Self::with_engine(id, owner_conv, host, capacity, now_ms, MediaEngine::LiveKit)
    }

    /// 过单一在线引擎闸创建房间（推荐给服务启动时装配一个 [`EngineGate`]）。
    pub fn through_gate(
        gate: &EngineGate,
        id: &str,
        owner_conv: &str,
        host: &str,
        capacity: usize,
        now_ms: u64,
        want: MediaEngine,
    ) -> std::result::Result<Self, CreateError> {
        Ok(Self::with_engine(
            id,
            owner_conv,
            host,
            capacity,
            now_ms,
            gate.admit(want)?,
        )?)
    }

    pub fn with_engine(
        id: &str,
        owner_conv: &str,
        host: &str,
        capacity: usize,
        now_ms: u64,
        engine: MediaEngine,
    ) -> Result<Self> {
        if !(2..=1000).contains(&capacity) {
            return Err(RoomError::BadCapacity);
        }
        let (participants, allocators) = Self::host_seed(host, now_ms);
        let sidecar_room = sidecar_room_name(engine, owner_conv, id);
        let mut room = Self {
            id: id.to_string(),
            owner_conv: owner_conv.to_string(),
            host: host.to_string(),
            locked: false,
            recording: RecordingMode::Off,
            capacity,
            participants,
            banned: HashSet::new(),
            allocators,
            signals: crate::signal::SignalBox::new(SIGNAL_QUEUE_CAP),
            created_at: now_ms,
            engine,
            // 房间创建本身即第一个状态版本。
            revision: 1,
            generation: 1,
            sidecar_room,
            reconnect_grace_ms: RECONNECT_GRACE_MS,
            pending_audit: std::collections::VecDeque::new(),
            audit_seq: 0,
            audit_dropped: 0,
            closed: None,
            // 建房人即第一个到场的人：`first_joined_at` 从这一刻算，
            // 与上游 `Room.FirstJoinedAt()` 的语义一致（0 = 还没人来过）。
            first_joined_at_ms: now_ms,
            last_left_at_ms: 0,
            empty_timeout_secs: DEFAULT_EMPTY_TIMEOUT_SECS,
            departure_timeout_secs: DEFAULT_DEPARTURE_TIMEOUT_SECS,
            dependent: HashSet::new(),
        };
        room.audit(RoomAuditAction::RoomCreated, None, host, None, None);
        room.audit(
            RoomAuditAction::EnginePinned,
            None,
            host,
            None,
            Some(engine.name()),
        );
        Ok(room)
    }

    /// 建房的唯一起点：名册与出口码率分配器都只放主持人一个人。
    /// 抽出来是因为这两张表必须同进同退，漏一张就会出现"有席位没配额"。
    fn host_seed(
        host: &str,
        now_ms: u64,
    ) -> (
        BTreeMap<String, Participant>,
        HashMap<String, EgressBitrateAllocator>,
    ) {
        let mut participants = BTreeMap::new();
        participants.insert(
            host.to_string(),
            Participant::new(host, Role::Host, now_ms, MemberState::Active),
        );
        let mut allocators = HashMap::new();
        allocators.insert(
            host.to_string(),
            EgressBitrateAllocator::new(DEFAULT_MAX_EGRESS_BPS),
        );
        (participants, allocators)
    }
    /// 进房：满员拒绝、锁门拒绝（想跨过锁门请用
    /// [`MemberAction::JoinAsModerator`]）、被踢者拒绝。
    ///
    /// 这是既有的"一个用户一个席位"入口，仍走服务端裁决；带设备的入房
    /// 路径请看 [`Room::member_command`]。
    pub fn join(&mut self, user: &str, now_ms: u64) -> Result<&Participant> {
        self.join_as(user, Role::Member, now_ms)
    }

    /// 带角色的入房：`Moderator`/`Host` 可以跨过锁门（便于处置），
    /// `Member` 在锁门时被拒。角色只能由服务端指定，客户端自报无效。
    pub fn join_as(&mut self, user: &str, role: Role, now_ms: u64) -> Result<&Participant> {
        if self.participants.contains_key(user) {
            return Err(RoomError::AlreadyJoined);
        }
        if self.banned.contains(user) {
            return Err(RoomError::Banned);
        }
        if self.participants.len() >= self.capacity {
            return Err(RoomError::Full(self.capacity));
        }
        if self.locked && !role.can_moderate() {
            return Err(RoomError::Locked);
        }
        self.participants.insert(
            user.to_string(),
            Participant::new(user, role, now_ms, MemberState::Active),
        );
        // 进房即建出口分配器：订阅/结算都挂在它上面
        self.allocators.insert(
            user.to_string(),
            EgressBitrateAllocator::new(DEFAULT_MAX_EGRESS_BPS),
        );
        self.generation = self.generation.saturating_add(1);
        self.bump();
        self.audit(
            RoomAuditAction::MemberChanged,
            None,
            user,
            Some(user),
            Some("join"),
        );
        self.participants
            .get(user)
            .ok_or(RoomError::NoSuchParticipant)
    }

    /// 离房：主持人离开自动移交给最早加入的管理员/成员。
    /// 发给这个人的积压信令同时被丢弃——离席后的迟到信令不该再被投递。
    pub fn leave(&mut self, user: &str) -> Result<LeaveOutcome> {
        if self.participants.remove(user).is_none() {
            return Err(RoomError::NotMember);
        }
        self.allocators.remove(user);
        let dropped = self.signals.forget(user);
        self.generation = self.generation.saturating_add(1);
        self.bump();
        self.audit(
            RoomAuditAction::MemberChanged,
            None,
            user,
            Some(user),
            Some("leave"),
        );
        if dropped > 0 {
            self.audit(
                RoomAuditAction::SignalDropped,
                None,
                user,
                Some(user),
                Some("left_room"),
            );
        }
        if self.participants.is_empty() {
            self.audit(RoomAuditAction::RoomEnded, None, user, None, None);
            return Ok(LeaveOutcome {
                new_host: None,
                ended: true,
            });
        }
        if self.host == user {
            if let Some(next) = self.elect_successor() {
                self.host = next.clone();
                if let Some(p) = self.participants.get_mut(&next) {
                    p.role = Role::Host;
                }
                self.audit(
                    RoomAuditAction::HostTransferred,
                    None,
                    user,
                    Some(&next),
                    Some("host_left"),
                );
                return Ok(LeaveOutcome {
                    new_host: Some(next),
                    ended: false,
                });
            }
        }
        Ok(LeaveOutcome {
            new_host: None,
            ended: false,
        })
    }

    /// 主持人离席后的接任者：管理员优先，其次最早加入者。
    /// BTreeMap 按 id 排序，不能当加入序用，所以显式按 joined_at 再按 id 取最小。
    pub(super) fn elect_successor(&self) -> Option<String> {
        self.participants
            .values()
            .min_by_key(|p| (p.role != Role::Moderator, p.joined_at, p.user.clone()))
            .map(|p| p.user.clone())
    }
    /// 静音：本人可静自己；管理员/主持人可静他人。返回静音后的状态。
    ///
    /// LiveKit 房间里这不只是一个 UI 图标：下一次凭证签发的 `canPublish`
    /// 会被降级（见 [`Room::prepare_access`]），所以客户端继续发包也不会
    /// 被 sidecar 转发。
    pub fn set_mute(
        &mut self,
        actor: &str,
        target: &str,
        track: Track,
        muted: bool,
    ) -> Result<bool> {
        let actor_role = self.role_of(actor)?;
        if actor != target && !actor_role.can_moderate() {
            self.audit(
                RoomAuditAction::Mute,
                Some(MemberErrorCode::Forbidden),
                actor,
                Some(target),
                Some("mute_other"),
            );
            return Err(RoomError::Forbidden);
        }
        let p = self
            .participants
            .get_mut(target)
            .ok_or(RoomError::NoSuchParticipant)?;
        match track {
            Track::Audio => p.audio_muted = muted,
            Track::Video => p.video_muted = muted,
        }
        self.bump();
        self.audit(
            RoomAuditAction::Mute,
            None,
            actor,
            Some(target),
            Some(if muted { "muted" } else { "unmuted" }),
        );
        Ok(muted)
    }
    /// 全员静音/解除（**参照 Nextcloud Talk 的 force-mute**）：仅主持人/管理员。
    /// 返回受影响人数；主持人与管理员也会被静音（自己再解除即可，语义更简单）。
    pub fn mute_all(&mut self, actor: &str, track: Track, muted: bool) -> Result<usize> {
        if !self.role_of(actor)?.can_moderate() {
            self.audit(
                RoomAuditAction::MuteAll,
                Some(MemberErrorCode::Forbidden),
                actor,
                None,
                None,
            );
            return Err(RoomError::Forbidden);
        }
        for p in self.participants.values_mut() {
            match track {
                Track::Audio => p.audio_muted = muted,
                Track::Video => p.video_muted = muted,
            }
        }
        self.bump();
        self.audit(RoomAuditAction::MuteAll, None, actor, None, None);
        Ok(self.participants.len())
    }
    /// 踢人：主持人/管理员可踢；不能踢主持人；管理员不能踢管理员。
    pub fn kick(&mut self, actor: &str, target: &str) -> Result<()> {
        let actor_role = self.role_of(actor)?;
        if !actor_role.can_moderate() {
            self.audit(
                RoomAuditAction::Kicked,
                Some(MemberErrorCode::Forbidden),
                actor,
                Some(target),
                None,
            );
            return Err(RoomError::Forbidden);
        }
        let target_role = self.role_of(target)?;
        if target_role == Role::Host {
            self.audit(
                RoomAuditAction::Kicked,
                Some(MemberErrorCode::Forbidden),
                actor,
                Some(target),
                Some("cannot_kick_host"),
            );
            return Err(RoomError::CannotKickHost);
        }
        if actor_role == Role::Moderator && target_role == Role::Moderator {
            self.audit(
                RoomAuditAction::Kicked,
                Some(MemberErrorCode::Forbidden),
                actor,
                Some(target),
                Some("moderator_vs_moderator"),
            );
            return Err(RoomError::Forbidden);
        }
        self.participants.remove(target);
        self.allocators.remove(target);
        let dropped = self.signals.forget(target);
        self.banned.insert(target.to_string());
        self.generation = self.generation.saturating_add(1);
        self.bump();
        self.audit(RoomAuditAction::Kicked, None, actor, Some(target), None);
        if dropped > 0 {
            self.audit(
                RoomAuditAction::SignalDropped,
                None,
                actor,
                Some(target),
                Some("kicked"),
            );
        }
        Ok(())
    }
    /// 锁门：仅主持人。锁门后成员进不来；跨过锁门入房需要显式的
    /// [`MemberAction::JoinAsModerator`]（或 [`Room::join_as`]）角色入口。
    pub fn set_locked(&mut self, actor: &str, locked: bool) -> Result<()> {
        if let Err(err) = self.require_host(actor) {
            self.audit(
                RoomAuditAction::Lock,
                Some(MemberErrorCode::Forbidden),
                actor,
                None,
                Some("not_host"),
            );
            return Err(err);
        }
        self.locked = locked;
        self.bump();
        self.audit(
            RoomAuditAction::Lock,
            None,
            actor,
            None,
            Some(if locked { "locked" } else { "unlocked" }),
        );
        Ok(())
    }
    /// 转让主持。
    pub fn transfer_host(&mut self, actor: &str, target: &str) -> Result<()> {
        self.require_host(actor)?;
        if !self.participants.contains_key(target) {
            return Err(RoomError::NoSuchParticipant);
        }
        if let Some(old) = self.participants.get_mut(actor) {
            old.role = Role::Moderator;
        }
        if let Some(new) = self.participants.get_mut(target) {
            new.role = Role::Host;
        }
        self.host = target.to_string();
        self.bump();
        self.audit(
            RoomAuditAction::HostTransferred,
            None,
            actor,
            Some(target),
            None,
        );
        Ok(())
    }
    /// 提升/降级管理员（仅主持人）。
    pub fn set_role(&mut self, actor: &str, target: &str, role: Role) -> Result<()> {
        self.require_host(actor)?;
        if target == self.host {
            return Err(RoomError::Forbidden);
        }
        let p = self
            .participants
            .get_mut(target)
            .ok_or(RoomError::NoSuchParticipant)?;
        p.role = role;
        self.bump();
        self.audit(
            RoomAuditAction::RoleChanged,
            None,
            actor,
            Some(target),
            Some(role.as_str()),
        );
        Ok(())
    }
    /// 举手（主持人可看到申请发言队列）。
    pub fn raise_hand(&mut self, user: &str, raised: bool) -> Result<()> {
        let p = self
            .participants
            .get_mut(user)
            .ok_or(RoomError::NotMember)?;
        p.hand_raised = raised;
        self.bump();
        self.audit(
            RoomAuditAction::Hand,
            None,
            user,
            Some(user),
            Some(if raised { "raised" } else { "lowered" }),
        );
        Ok(())
    }
    /// 当前举手队列，按加入时间排序。
    pub fn hands_raised(&self) -> Vec<&Participant> {
        let mut raised: Vec<&Participant> = self
            .participants
            .values()
            .filter(|p| p.hand_raised)
            .collect();
        raised.sort_by_key(|p| (p.joined_at, p.user.clone()));
        raised
    }
}
