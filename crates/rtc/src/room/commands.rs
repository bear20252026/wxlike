//! 成员命令的逐条状态迁移：`cmd_*` 系列、席位回收、主持人移交与结果组装。

use crate::sfu::{EgressBitrateAllocator, DEFAULT_MAX_EGRESS_BPS};

use super::member::room_to_member;
use super::*;

impl Room {
    pub(super) fn seat_state(&self, user: &str, device: &str) -> Option<MemberState> {
        self.participants
            .get(user)
            .and_then(|p| p.devices.get(device))
            .map(|seat| seat.state)
    }
    /// 席位从 JOINING/RECONNECTING 走到 ACTIVE。已经是 ACTIVE 的重复上报走幂等
    /// 分支（不前滚代次），其余状态一律非法。
    pub(super) fn cmd_mark_active(
        &mut self,
        actor: &str,
        device: &str,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        if !self.participants.contains_key(actor) {
            return Err(MemberError::NotMember);
        }
        match self.seat_state(actor, device) {
            None => return Err(MemberError::NoSuchDevice(device.to_string())),
            Some(MemberState::Active) => {
                // 幂等：重复的 connected 不前滚代次。
                return Ok(self.outcome(actor, Some(device), false, None, 0));
            }
            Some(MemberState::Joining | MemberState::Reconnecting) => {}
            Some(other) => {
                return Err(MemberError::IllegalState {
                    action: "mark_active",
                    state: other,
                })
            }
        }
        let p = self
            .participants
            .get_mut(actor)
            .ok_or(MemberError::NotMember)?;
        if let Some(seat) = p.devices.get_mut(device) {
            seat.state = MemberState::Active;
            seat.grace_until_ms = 0;
            // 与 sidecar 那张表对齐：这条路径生效时，proto 侧至少到
            // ACTIVE（上游 JOINING→JOINED→ACTIVE 的最后一跳）。
            seat.sidecar = SidecarParticipantState::Active;
        }
        p.refresh();
        self.bump();
        Ok(self.outcome(actor, Some(device), false, None, 0))
    }

    /// 掉线：进重连宽限期，而不是立刻当作离席。
    pub(super) fn cmd_disconnect(
        &mut self,
        actor: &str,
        device: &str,
        at_ms: u64,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        if !self.participants.contains_key(actor) {
            return Err(MemberError::NotMember);
        }
        let current = match self.seat_state(actor, device) {
            None => return Err(MemberError::NoSuchDevice(device.to_string())),
            Some(MemberState::Removed) => {
                return Err(MemberError::IllegalState {
                    action: "disconnect",
                    state: MemberState::Removed,
                })
            }
            Some(state) => state,
        };
        let grace = at_ms.saturating_add(self.reconnect_grace_ms);
        let need_bump = current != MemberState::Reconnecting;
        if let Some(p) = self.participants.get_mut(actor) {
            if let Some(seat) = p.devices.get_mut(device) {
                if need_bump {
                    seat.state = MemberState::Reconnecting;
                }
                // 掉线在 proto 侧就是 DISCONNECTED（同一张表，不另开一套）。
                seat.sidecar = SidecarParticipantState::Disconnected;
                // 宽限期内的重复上报只顺延截止，不再前滚状态。
                seat.grace_until_ms = grace;
            }
            p.refresh();
        }
        if need_bump {
            self.bump();
        }
        Ok(self.outcome(actor, Some(device), true, None, 0))
    }

    /// 重连：席位重新从 JOINING 起步，代次 +1（旧凭证随之作废）。
    pub(super) fn cmd_reconnect(
        &mut self,
        actor: &str,
        device: &str,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        if self.banned.contains(actor) {
            return Err(MemberError::Banned);
        }
        if !self.participants.contains_key(actor) {
            return Err(MemberError::NotMember);
        }
        let current = self.seat_state(actor, device);
        match current {
            None => return Err(MemberError::NoSuchDevice(device.to_string())),
            Some(MemberState::Left | MemberState::Removed) => {
                return Err(MemberError::IllegalState {
                    action: "reconnect",
                    state: current.unwrap_or(MemberState::Left),
                })
            }
            Some(_) => {}
        }
        // 重连必须换新凭证：旧 JWT 不再代表这一次连接。
        let p = self
            .participants
            .get_mut(actor)
            .ok_or(MemberError::NotMember)?;
        if let Some(seat) = p.devices.get_mut(device) {
            seat.state = MemberState::Joining;
            seat.grace_until_ms = 0;
            // 上游重连是**新建一个 ParticipantImpl**（状态表从 JOINING
            // 重新开始），我们复用同一个席位，所以这里显式重置那台
            // 单调时钟：否则 DISCONNECTED 之后新的 JOINING 会被
            // `advance` 当成乱序丢掉，重连永远成功不了。
            seat.sidecar = SidecarParticipantState::Joining;
        }
        p.refresh();
        self.generation = self.generation.saturating_add(1);
        self.bump();
        Ok(self.outcome(actor, Some(device), true, None, 0))
    }

    /// 某个席位的离席：回收席位，空房则记 `RoomEnded`。
    pub(super) fn cmd_leave(
        &mut self,
        actor: &str,
        device: &str,
        at_ms: u64,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        if !self.participants.contains_key(actor) {
            return Err(MemberError::NotMember);
        }
        if self.seat_state(actor, device).is_none() {
            return Err(MemberError::NoSuchDevice(device.to_string()));
        }
        let dropped = self.remove_seat(actor, device, "leave", at_ms);
        let ended = self.participants.is_empty();
        if ended {
            self.audit_at(
                RoomAuditAction::RoomEnded,
                None,
                actor,
                None,
                Some(device),
                Some(at_ms),
                None,
            );
        }
        let new_host = if ended {
            None
        } else {
            self.takeover_if_host(actor)
        };
        Ok(self.outcome(actor, Some(device), false, new_host, dropped))
    }

    /// 自己静音自己：不需要主持人/管理员权限。
    pub(super) fn cmd_mute_self(
        &mut self,
        actor: &str,
        track: Track,
        muted: bool,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        if !self.participants.contains_key(actor) {
            return Err(MemberError::NotMember);
        }
        self.set_mute(actor, actor, track, muted)
            .map_err(room_to_member)?;
        Ok(self.outcome(actor, None, true, None, 0))
    }

    /// 管理员/主持人静音他人。
    pub(super) fn cmd_mute_other(
        &mut self,
        actor: &str,
        target: &str,
        track: Track,
        muted: bool,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        let allowed = self
            .participants
            .get(actor)
            .is_some_and(|p| p.role.can_moderate());
        if !allowed {
            return Err(MemberError::Forbidden);
        }
        if !self.participants.contains_key(target) {
            return Err(MemberError::NotMember);
        }
        self.set_mute(actor, target, track, muted)
            .map_err(room_to_member)?;
        Ok(self.outcome(target, None, true, None, 0))
    }

    /// 举手/放下手。
    pub(super) fn cmd_hand(
        &mut self,
        actor: &str,
        raised: bool,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        if !self.participants.contains_key(actor) {
            return Err(MemberError::NotMember);
        }
        self.raise_hand(actor, raised).map_err(room_to_member)?;
        Ok(self.outcome(actor, None, false, None, 0))
    }

    pub(super) fn cmd_join(
        &mut self,
        cmd: &MemberCommand,
        device: &str,
        role: Role,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        let actor = cmd.actor.as_str();
        if device.is_empty() {
            return Err(MemberError::BadInput("device is required"));
        }
        if self.banned.contains(actor) {
            return Err(MemberError::Banned);
        }
        let seat = DeviceSeat {
            state: MemberState::Joining,
            revision: self.revision.saturating_add(1),
            grace_until_ms: 0,
            // 上游 `ParticipantImpl` 的初始状态就是 JOINING（`participant.go:443`）。
            sidecar: SidecarParticipantState::Joining,
        };
        if let Some(p) = self.participants.get_mut(actor) {
            // 已经是成员：设备级幂等，同设备重复入房不改变任何东西。
            if let Some(existing) = p.devices.get_mut(device) {
                if existing.state.holds_media() {
                    return Ok(self.outcome(actor, Some(device), false, None, 0));
                }
                *existing = seat;
                p.refresh();
                self.generation = self.generation.saturating_add(1);
                self.bump();
                return Ok(self.outcome(actor, Some(device), true, None, 0));
            }
            if self.locked && !role.can_moderate() {
                return Err(MemberError::Locked);
            }
            p.devices.insert(device.to_string(), seat);
            p.refresh();
            self.generation = self.generation.saturating_add(1);
            self.bump();
            return Ok(self.outcome(actor, Some(device), true, None, 0));
        }
        if self.participants.len() >= self.capacity {
            return Err(MemberError::Full(self.capacity));
        }
        if self.locked && !role.can_moderate() {
            return Err(MemberError::Locked);
        }
        let mut p = Participant::new(actor, role, cmd.at_ms, MemberState::Joining);
        p.devices.insert(device.to_string(), seat);
        self.participants.insert(actor.to_string(), p);
        self.allocators.insert(
            actor.to_string(),
            EgressBitrateAllocator::new(DEFAULT_MAX_EGRESS_BPS),
        );
        self.generation = self.generation.saturating_add(1);
        self.bump();
        Ok(self.outcome(actor, Some(device), true, None, 0))
    }
    /// 席位回收的公共部分：清席位、清积压、必要时清名册并前滚代次。
    /// 返回被丢弃的积压信令条数。
    pub(super) fn remove_seat(
        &mut self,
        user: &str,
        device: &str,
        reason: &str,
        at_ms: u64,
    ) -> usize {
        // 上游 `Room.LastLeftAt()`：离席时刻要记住，`close_if_empty` 用它决定
        // 走 `departure_timeout` 还是 `empty_timeout`。
        self.last_left_at_ms = at_ms;
        let mut became_empty = false;
        if let Some(p) = self.participants.get_mut(user) {
            p.devices.remove(device);
            if p.devices.is_empty() {
                p.state = MemberState::Left;
                became_empty = true;
            } else {
                p.refresh();
            }
        }
        self.generation = self.generation.saturating_add(1);
        self.bump();
        let dropped = if became_empty {
            self.participants.remove(user);
            self.allocators.remove(user);
            self.signals.forget(user)
        } else {
            0
        };
        self.audit_at(
            if reason == "expired" {
                RoomAuditAction::SeatExpired
            } else {
                RoomAuditAction::MemberChanged
            },
            None,
            user,
            Some(user),
            Some(device),
            Some(at_ms),
            Some(reason),
        );
        if dropped > 0 {
            self.audit_at(
                RoomAuditAction::SignalDropped,
                None,
                user,
                Some(user),
                Some(device),
                Some(at_ms),
                Some("seat_closed"),
            );
        }
        dropped
    }

    /// 主持人席位没了要自动移交（与 [`Room::leave`] 同一套规则）。
    pub(super) fn takeover_if_host(&mut self, user: &str) -> Option<String> {
        if self.host != user || self.participants.is_empty() {
            return None;
        }
        let successor = self.elect_successor()?;
        self.host = successor.clone();
        if let Some(p) = self.participants.get_mut(&successor) {
            p.role = Role::Host;
        }
        self.audit(
            RoomAuditAction::HostTransferred,
            None,
            user,
            Some(&successor),
            Some("seat_reclaimed"),
        );
        Some(successor)
    }

    fn outcome(
        &self,
        user: &str,
        device: Option<&str>,
        needs_new_token: bool,
        new_host: Option<String>,
        dropped_signals: usize,
    ) -> MemberOutcome {
        let state = self
            .participants
            .get(user)
            .and_then(|p| match device {
                Some(d) => p.devices.get(d).map(|s| s.state),
                None => Some(p.state),
            })
            .unwrap_or(MemberState::Left);
        MemberOutcome {
            user: user.to_string(),
            device: device.map(str::to_string),
            state,
            revision: self.revision,
            generation: self.generation,
            room_ended: self.participants.is_empty(),
            new_host,
            dropped_signals,
            needs_new_token,
        }
    }
}
