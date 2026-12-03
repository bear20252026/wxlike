//! 房间运行期编排：信令队列、成员撤销与席位回收、空房 / 超时关闭、依附参与者，
//! 以及入房凭证的六道裁决与请求组装。

use crate::token::MediaScope;

use super::*;

impl Room {
    /// 投递一条通话信令：只有房间成员能发，收件人也必须在房里。
    /// `from` 一律被改写成 `actor`——客户端自报的 from 不可信。
    ///
    /// ADR-25 的引擎一致性检查：LiveKit 房间的 ICE/DTLS 由 sidecar 与客户端
    /// 自己协商，str0m 那套 trickle candidate 进来意味着**两个引擎在同一个
    /// 房间里各写各的房间事实**，直接拒绝并留审计。
    pub fn post_signal(&mut self, actor: &str, mut signal: crate::signal::Signal) -> Result<usize> {
        if self.participant(actor).is_none() {
            self.audit(
                RoomAuditAction::SignalDropped,
                Some(MemberErrorCode::NotMember),
                actor,
                Some(&signal.to),
                Some("sender_not_member"),
            );
            return Err(RoomError::NotMember);
        }
        if self.participant(&signal.to).is_none() {
            self.audit(
                RoomAuditAction::SignalDropped,
                Some(MemberErrorCode::NoSuchDevice),
                actor,
                Some(&signal.to),
                Some("recipient_left"),
            );
            return Err(RoomError::NoSuchParticipant);
        }
        if self.engine == MediaEngine::LiveKit && signal.content.is_trickle_candidate() {
            self.audit(
                RoomAuditAction::EngineSignalMismatch,
                Some(MemberErrorCode::WrongEngine),
                actor,
                Some(&signal.to),
                Some("ice_candidate_in_livekit_room"),
            );
            return Err(RoomError::Forbidden);
        }
        signal.from = actor.to_string();
        let dropped = self.signals.push(signal);
        if dropped > 0 {
            self.audit(
                RoomAuditAction::SignalDropped,
                None,
                actor,
                None,
                Some("queue_overflow"),
            );
        }
        Ok(dropped)
    }

    /// 取走发给我的信令（读即清）。非成员拿不到任何东西。
    pub fn take_signals(&mut self, user: &str) -> Result<Vec<crate::signal::Signal>> {
        if self.participant(user).is_none() {
            return Err(RoomError::NotMember);
        }
        Ok(self.signals.drain(user))
    }

    /// 当前积压条数（诊断/测试用）。
    pub fn pending_signals(&self, user: &str) -> usize {
        self.signals.pending(user)
    }
    /// 这个席位现在能不能发媒体。`Left`/`Removed` 不行；服务端静音不体现在
    /// 这里，而是体现在下一次凭证的 `canPublish`（[`Room::prepare_access`]）。
    pub fn may_publish(&self, user: &str, device: &str) -> std::result::Result<bool, MemberError> {
        let p = self.participants.get(user).ok_or(MemberError::NotMember)?;
        let seat = p
            .devices
            .get(device)
            .ok_or_else(|| MemberError::NoSuchDevice(device.to_string()))?;
        if !seat.state.may_receive_token() {
            return Ok(false);
        }
        Ok(!p.audio_muted)
    }
    /// 组装一枚入房凭证请求（真正签名的是 [`crate::token::LiveKitIssuer`]；
    /// 房间只决定"给不给、给什么能力、哪一代"）。
    ///
    /// 绑定关系：sidecar 房间名 + identity(=user) + device + call + 成员代次
    /// 与引擎。服务端静音在这里落地为 `canPublish=false`——这正是 ADR-25 下
    /// "服务端静音"唯一诚实的实现：我们不再自己转发媒体，只能通过凭证让
    /// sidecar 停止转发。
    pub fn prepare_access(
        &mut self,
        user: &str,
        device: &str,
        call: &str,
        at_ms: u64,
    ) -> std::result::Result<crate::token::AccessRequest, MemberError> {
        self.check_access(user, device, at_ms)?;
        let muted = self
            .participants
            .get(user)
            .ok_or(MemberError::NotMember)?
            .audio_muted;
        // 允许的那条也要留痕：静音降权签发与正常签发在审计上必须可分辨。
        self.audit_at(
            RoomAuditAction::TokenIssued,
            None,
            user,
            Some(user),
            Some(device),
            Some(at_ms),
            Some(if muted { "publish_revoked" } else { "allowed" }),
        );
        Ok(self.access_request_for(user, device, call, muted))
    }

    /// 签发前的六道裁决，顺序即优先级；每条拒绝都进审计且都不改动状态。
    fn check_access(
        &mut self,
        user: &str,
        device: &str,
        at_ms: u64,
    ) -> std::result::Result<(), MemberError> {
        self.check_access_room(user, device, at_ms)?;
        self.check_access_seat(user, device, at_ms)
    }

    /// 房间层面的四道裁决：关闭 / 引擎 / 黑名单 / 不在名册。
    fn check_access_room(
        &mut self,
        user: &str,
        device: &str,
        at_ms: u64,
    ) -> std::result::Result<(), MemberError> {
        if let Some(reason) = self.closed {
            self.deny_access(
                user,
                device,
                at_ms,
                MemberErrorCode::RoomClosed,
                reason.as_str_name(),
            );
            return Err(MemberError::RoomClosed(reason));
        }
        if self.engine != MediaEngine::LiveKit {
            self.deny_access(
                user,
                device,
                at_ms,
                MemberErrorCode::WrongEngine,
                "not_a_livekit_room",
            );
            return Err(MemberError::WrongEngine(
                self.engine.name(),
                MediaEngine::LiveKit.name(),
            ));
        }
        if self.banned.contains(user) {
            self.deny_access(user, device, at_ms, MemberErrorCode::Banned, "banned");
            return Err(MemberError::Banned);
        }
        if !self.participants.contains_key(user) {
            // 未邀请者想进房：留痕，但不改任何状态。
            self.deny_access(
                user,
                device,
                at_ms,
                MemberErrorCode::NotMember,
                "not_invited",
            );
            return Err(MemberError::NotMember);
        }
        Ok(())
    }

    /// 席位层面的两道裁决：有没有这个席位、这个状态还发不发得了凭证。
    fn check_access_seat(
        &mut self,
        user: &str,
        device: &str,
        at_ms: u64,
    ) -> std::result::Result<(), MemberError> {
        let state = match self.seat_state(user, device) {
            Some(state) => state,
            None => {
                self.deny_access(
                    user,
                    device,
                    at_ms,
                    MemberErrorCode::NoSuchDevice,
                    "no_seat",
                );
                return Err(MemberError::NoSuchDevice(device.to_string()));
            }
        };
        if !state.may_receive_token() {
            // 这一条的 detail 用状态名，排障要能看出席位卡在哪个状态。
            self.deny_access(
                user,
                device,
                at_ms,
                MemberErrorCode::IllegalState,
                state.as_str(),
            );
            return Err(MemberError::IllegalState {
                action: "prepare_access",
                state,
            });
        }
        Ok(())
    }

    /// 被拒的签发也要留痕：`code` 列回答"为什么没给凭证"，`detail` 给排障
    /// 留一个稳定的可查字符串。
    fn deny_access(
        &mut self,
        user: &str,
        device: &str,
        at_ms: u64,
        code: MemberErrorCode,
        detail: &str,
    ) {
        self.audit_at(
            RoomAuditAction::TokenIssued,
            Some(code),
            user,
            Some(user),
            Some(device),
            Some(at_ms),
            Some(detail),
        );
    }

    /// 把房间事实组装成一张待签的入房请求（签名在
    /// [`crate::token::LiveKitIssuer`]，房间只决定给什么能力）。
    fn access_request_for(
        &self,
        user: &str,
        device: &str,
        call: &str,
        muted: bool,
    ) -> crate::token::AccessRequest {
        crate::token::AccessRequest {
            room: self.sidecar_room.clone(),
            identity: user.to_string(),
            device: device.to_string(),
            call: call.to_string(),
            scope: MediaScope::Call,
            generation: self.generation,
            engine: self.engine.name().to_string(),
            // sidecar 名册上的显示名由会话层给；房间只知道自己存了哪些 id，
            // 没有昵称事实，所以这里留空（空即不写进 claim，与上游同法）。
            name: String::new(),
            // ADR-25：我们只签普通客户端。`kind` 留空即 STANDARD；
            // egress/ingress/agent 会在 `LiveKitIssuer::issue` 里被拒签。
            kind: String::new(),
            metadata: String::new(),
            attributes: Default::default(),
            key_fingerprint: None,
            ttl_ms: Some(ACCESS_TTL_MS),
            muted,
        }
    }

    /// 用一枚**已验签**的令牌结论标记该参与者的依附性（上游是
    /// `Grants.IsDependent()` 现算，见 `pkg/rtc/participant.go:615-622`；
    /// 我们的 grants 只在签发/校验那一刻过手，所以在那里落一次）。
    ///
    /// 目的是让 [`Room::close_if_empty`] 不被录制器/agent 连接"撑活"——
    /// 否则一个自动录制的会话会让房间永远关不掉。
    pub fn mark_dependent_from_claims(
        &mut self,
        user: &str,
        claims: &crate::token::AccessClaims,
    ) -> bool {
        let dependent = claims.is_dependent();
        self.mark_dependent(user, dependent)
    }
    /// 退群/封禁：撤销该用户在本房间的全部席位与加入权限。比 [`Room::kick`]
    /// 更明确——由成员表触发，但同样进 ban 名单、同样前滚代次。
    pub fn revoke_membership(
        &mut self,
        user: &str,
        at_ms: u64,
    ) -> std::result::Result<(), MemberError> {
        if !self.participants.contains_key(user) {
            self.audit_at(
                RoomAuditAction::MembershipRevoked,
                Some(MemberErrorCode::NotMember),
                user,
                Some(user),
                None,
                Some(at_ms),
                None,
            );
            return Err(MemberError::NotMember);
        }
        let devices: Vec<String> = self
            .participants
            .get(user)
            .map(|p| p.devices.keys().cloned().collect())
            .unwrap_or_default();
        if devices.is_empty() {
            // 冷备路径（没有设备席位）也要能撤销：直接摘名册。
            self.drop_roster_entry(user, at_ms);
        } else {
            self.drop_seats(user, &devices, at_ms);
        }
        self.banned.insert(user.to_string());
        self.audit_at(
            RoomAuditAction::MembershipRevoked,
            None,
            user,
            Some(user),
            None,
            Some(at_ms),
            None,
        );
        let _ = self.takeover_if_host(user);
        if self.participants.is_empty() {
            self.audit_at(
                RoomAuditAction::RoomEnded,
                None,
                user,
                None,
                None,
                Some(at_ms),
                Some("revoked_last"),
            );
        }
        Ok(())
    }

    /// 无席位成员的撤销：整个名册条目直接摘掉，积压信令随之丢弃。
    fn drop_roster_entry(&mut self, user: &str, at_ms: u64) {
        self.participants.remove(user);
        self.allocators.remove(user);
        let dropped = self.signals.forget(user);
        self.generation = self.generation.saturating_add(1);
        self.bump();
        if dropped > 0 {
            self.audit_at(
                RoomAuditAction::SignalDropped,
                None,
                user,
                Some(user),
                None,
                Some(at_ms),
                Some("revoked"),
            );
        }
    }

    /// 有席位成员的撤销：先逐席回收，再把残余席位标成 `Removed`，最后摘名册。
    fn drop_seats(&mut self, user: &str, devices: &[String], at_ms: u64) {
        for device in devices {
            self.remove_seat(user, device, "revoke", at_ms);
        }
        if let Some(p) = self.participants.get_mut(user) {
            for seat in p.devices.values_mut() {
                seat.state = MemberState::Removed;
            }
            p.state = MemberState::Removed;
            self.bump();
        }
        self.participants.remove(user);
        self.allocators.remove(user);
        let _ = self.signals.forget(user);
    }

    /// 定时器：回收超过宽限期的 `Reconnecting` 席位。返回被回收的用户。
    pub fn tick(&mut self, now_ms: u64) -> Vec<String> {
        let expired: Vec<(String, String)> = self
            .participants
            .iter()
            .flat_map(|(user, p)| {
                p.devices.iter().filter_map(move |(device, seat)| {
                    if seat.state == MemberState::Reconnecting
                        && seat.grace_until_ms != 0
                        && now_ms >= seat.grace_until_ms
                    {
                        Some((user.clone(), device.clone()))
                    } else {
                        None
                    }
                })
            })
            .collect();
        let mut removed: Vec<String> = Vec::new();
        let had_expiring = !expired.is_empty();
        for (user, device) in expired {
            self.remove_seat(&user, &device, "expired", now_ms);
            let gone = !self
                .participants
                .get(&user)
                .is_some_and(|p| p.devices.contains_key(&device));
            if gone && !removed.contains(&user) {
                removed.push(user.clone());
            }
            let _ = self.takeover_if_host(&user);
        }
        if self.participants.is_empty() && had_expiring {
            self.audit_at(
                RoomAuditAction::RoomEnded,
                None,
                "system",
                None,
                None,
                Some(now_ms),
                Some("last_seat_expired"),
            );
        }
        removed
    }
    // ---------------- 移植自 LiveKit 的房间关闭与状态上报 ----------------

    /// 房间是否已关闭（上游 `Room.IsClosed()`，`pkg/rtc/room.go:754-761`）。
    pub fn is_closed(&self) -> bool {
        self.closed.is_some()
    }

    /// 关闭原因；未关闭即 `None`。
    pub fn close_reason(&self) -> Option<RoomCloseReason> {
        self.closed
    }

    /// 关闭房间（上游 `Room.Close(reason)`，`pkg/rtc/room.go:800-822`）。
    ///
    /// 三条照抄的行为：
    ///
    /// * **幂等**：已经关了直接返回 `false`，不重复通知、不重复审计
    ///   （上游先 `select { case <-r.closed: return }`）；
    /// * 关闭时把每个在场参与者一起关掉，原因走
    ///   [`RoomCloseReason::to_disconnect_reason`] 那张表 —— 房间侧与参与者侧
    ///   的原因从此是**同一次决定的两个投影**；
    /// * 关闭即终态：之后再有任何命令都撞 [`MemberError::RoomClosed`]。
    ///
    /// 返回 `true` 表示这次调用真正完成了关闭。
    pub fn close(&mut self, reason: RoomCloseReason, at_ms: u64) -> bool {
        if self.is_closed() {
            return false;
        }
        self.closed = Some(reason);
        // 上游关闭房间时逐个 `p.Close(...)`；我们这里等价地清空所有设备席位，
        // 并把名册留在原地（房间对象还要出审计与最终快照）。
        let participant_reason = reason.to_disconnect_reason();
        let mut closed_users: Vec<String> = Vec::with_capacity(self.participants.len());
        for (user, p) in self.participants.iter_mut() {
            for seat in p.devices.values_mut() {
                if seat.state.holds_media() {
                    seat.state = MemberState::Left;
                    seat.sidecar = SidecarParticipantState::Disconnected;
                    seat.grace_until_ms = 0;
                }
            }
            p.refresh();
            closed_users.push(user.clone());
        }
        // 上游是先逐个 `p.Close(...)` 再打日志；这里同样把"每个参与者被一起
        // 关掉"留成独立审计行，原因用的是那张一致性表的**参与侧**投影。
        for user in closed_users {
            self.audit_at(
                RoomAuditAction::MemberChanged,
                None,
                "system",
                Some(&user),
                None,
                Some(at_ms),
                Some(participant_reason.as_str_name()),
            );
        }
        self.generation = self.generation.saturating_add(1);
        self.bump();
        self.audit_at(
            RoomAuditAction::RoomEnded,
            None,
            "system",
            None,
            None,
            Some(at_ms),
            Some(reason.as_str_name()),
        );
        true
    }

    /// 空房关闭（上游 `Room.CloseIfEmpty()`，`pkg/rtc/room.go:764-798`）。
    ///
    /// 判定顺序也照抄：
    ///
    /// 1. 已关闭 → 什么都不做；
    /// 2. **还有一个独立成员在场**（非依附参与者）→ 直接返回。依附参与者
    ///    （agent / egress 录制会话）不算数，见 [`Room::mark_dependent`]；
    /// 3. 计时起点二选一：有人来过且有人走过 → 从 `last_left_at` 起算、
    ///    用 `departure_timeout`；否则从建房时刻起算、用 `empty_timeout`；
    /// 4. `elapsed >= timeout` 才真的关，原因是 `IDLE_TIMEOUT`。
    ///
    /// 与上游一致，超时判定用**秒**（proto 里这两个字段就是秒）。
    pub fn close_if_empty(&mut self, now_ms: u64) -> Option<RoomCloseReason> {
        if self.is_closed() {
            return None;
        }
        for user in self.participants.keys() {
            if !self.is_dependent(user) {
                return None;
            }
        }
        let (elapsed_secs, timeout_secs, _reason_name) =
            if self.first_joined_at_ms != 0 && self.last_left_at_ms != 0 {
                (
                    (now_ms.saturating_sub(self.last_left_at_ms)) / 1_000,
                    self.departure_timeout_secs,
                    "departure timeout",
                )
            } else {
                (
                    (now_ms.saturating_sub(self.created_at)) / 1_000,
                    self.empty_timeout_secs,
                    "empty timeout",
                )
            };
        if elapsed_secs >= timeout_secs {
            let reason = RoomCloseReason::IdleTimeout;
            self.close(reason, now_ms);
            // 上游还会打一条 "closing idle room" 的 info 日志，把用的是哪个
            // 超时留在审计里，运维才分得清"没人来过"和"来过的都走了"。
            self.audit_at(
                RoomAuditAction::RoomEnded,
                None,
                "system",
                None,
                None,
                Some(now_ms),
                Some(if timeout_secs == self.departure_timeout_secs {
                    "departure_timeout"
                } else {
                    "empty_timeout"
                }),
            );
            return Some(reason);
        }
        None
    }

    /// 计时参数（部署可调，与上游 proto 字段同名同单位）。
    pub fn room_timeouts(&self) -> (u64, u64) {
        (self.empty_timeout_secs, self.departure_timeout_secs)
    }

    /// 测试/部署用：覆盖两个超时（秒）。`0` 表示"到点即关"。
    pub fn with_room_timeouts(mut self, empty_secs: u64, departure_secs: u64) -> Self {
        self.empty_timeout_secs = empty_secs;
        self.departure_timeout_secs = departure_secs;
        self
    }

    /// 标记一个参与者是"依附"的（agent / egress 那类）。
    ///
    /// 结论必须由调用方从令牌算出来 —— 上游是 `Grants.IsDependent()`
    /// （`pkg/rtc/participant.go:615-622`），我们这边对应
    /// [`crate::token::AccessClaims::is_dependent`]。ADR-25 下我们**不会**签出
    /// 这类令牌（见 `assert_participant_kind_allowed`），所以线上这里恒为空；
    /// 保留它是为了让回滚/演练路径也能表达"这一路不决定房间生死"。
    pub fn mark_dependent(&mut self, user: &str, dependent: bool) -> bool {
        if !self.participants.contains_key(user) {
            return false;
        }
        if dependent {
            self.dependent.insert(user.to_string());
        } else {
            self.dependent.remove(user);
        }
        true
    }

    /// 该参与者是否依附于房间（不存在的人按"独立"处理，宁可让房间活着）。
    pub fn is_dependent(&self, user: &str) -> bool {
        self.dependent.contains(user)
    }
}
