//! 呼叫会话状态机：单次呼叫的振铃 / 接听 / 建连 / 挂断 / 超时状态迁移。
//!
//! 这些方法都是 [`CallSession`] 的固有方法，按"呼叫信令生命周期"从原
//! `call_session.rs` 原样搬来；公开 API、状态迁移与错误文案均不变。

use super::*;

impl CallSession {
    /// 被叫接听。第一个合法设备获胜，其余设备收到 `AnsweredElsewhere`。
    pub fn accept(
        &mut self,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<CallEvent, CallError> {
        self.expire_if_needed(now_ms)?;
        if user != self.callee {
            return Err(CallError::NotInvited);
        }
        if !matches!(self.state, CallState::Ringing) {
            return self.repeat_accept(device);
        }
        if !self.invited_devices.contains(device) {
            return Err(CallError::DeviceNotInvited);
        }
        self.state = CallState::Accepted;
        self.answered_by = Some(DeviceRef::new(user, device));
        self.answered_at_ms = Some(now_ms);
        self.connect_deadline_ms = Some(now_ms.saturating_add(CONNECT_TIMEOUT_MS));
        Ok(self.accepted_event(user, device))
    }

    /// 已被接听后的重入：同一设备幂等成功，其他设备得到 AnsweredElsewhere。
    fn repeat_accept(&self, device: &str) -> Result<CallEvent, CallError> {
        let winner = self.answered_by.as_ref().ok_or(CallError::AlreadyEnded)?;
        if winner.device == device {
            return Ok(self.accepted_event(&winner.user, device));
        }
        Err(CallError::AnsweredElsewhere(winner.device.clone()))
    }

    fn accepted_event(&self, user: &str, device: &str) -> CallEvent {
        CallEvent::Accepted {
            call_id: self.call_id.clone(),
            generation: self.generation,
            user: user.to_string(),
            device: device.to_string(),
        }
    }

    /// SDP 开始交换。幂等：重复调用不改变状态。
    pub fn begin_connecting(&mut self, user: &str) -> Result<CallEvent, CallError> {
        self.require_participant(user)?;
        match self.state {
            CallState::Accepted => self.state = CallState::Connecting,
            CallState::Connecting | CallState::Active => {}
            _ => return Err(self.illegal("begin connecting")),
        }
        Ok(CallEvent::Connecting {
            call_id: self.call_id.clone(),
        })
    }

    /// 媒体层报告 ICE/DTLS Connected。
    pub fn media_connected(&mut self, user: &str) -> Result<CallEvent, CallError> {
        self.require_participant(user)?;
        match self.state {
            CallState::Accepted | CallState::Connecting => self.state = CallState::Active,
            CallState::Active => {}
            _ => return Err(self.illegal("mark media connected")),
        }
        Ok(CallEvent::Active {
            call_id: self.call_id.clone(),
        })
    }

    pub fn reject(
        &mut self,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<EndOutcome, CallError> {
        if self.is_ended() {
            return Ok(EndOutcome {
                ended: true,
                already_ended: true,
            });
        }
        if user != self.callee || !self.invited_devices.contains(device) {
            return Err(CallError::NotInvited);
        }
        if self.state != CallState::Ringing {
            return Err(self.illegal("reject"));
        }
        self.end(EndReason::Rejected, now_ms);
        Ok(EndOutcome {
            ended: true,
            already_ended: false,
        })
    }

    /// 主叫撤回振铃。已结束则幂等成功。
    pub fn cancel(&mut self, user: &str, now_ms: u64) -> Result<EndOutcome, CallError> {
        if self.is_ended() {
            return Ok(EndOutcome {
                ended: true,
                already_ended: true,
            });
        }
        if user != self.caller.user {
            return Err(CallError::NotInvited);
        }
        if self.state != CallState::Ringing {
            return Err(self.illegal("cancel"));
        }
        self.end(EndReason::Cancelled, now_ms);
        Ok(EndOutcome {
            ended: true,
            already_ended: false,
        })
    }

    /// 挂断。振铃阶段按角色映射为撤回/拒接；否则 HungUp。重复提交幂等。
    pub fn hangup(&mut self, user: &str, now_ms: u64) -> Result<EndOutcome, CallError> {
        if self.is_ended() {
            return Ok(EndOutcome {
                ended: true,
                already_ended: true,
            });
        }
        self.require_participant(user)?;
        let reason = match (self.state, user == self.caller.user) {
            (CallState::Ringing, true) => EndReason::Cancelled,
            (CallState::Ringing, false) => EndReason::Rejected,
            _ => EndReason::HungUp,
        };
        self.end(reason, now_ms);
        Ok(EndOutcome {
            ended: true,
            already_ended: false,
        })
    }

    /// 成员资格被撤销（退群/封禁）：结束通话并让所有旧令牌失效。
    pub fn revoke_membership(&mut self, user: &str, now_ms: u64) -> Option<CallEvent> {
        if self.is_ended() || !self.is_participant(user) {
            return None;
        }
        self.generation = self.generation.saturating_add(1);
        self.end(EndReason::AuthorizationRevoked, now_ms);
        self.end_reason.map(|reason| CallEvent::Ended {
            call_id: self.call_id.clone(),
            reason,
            ended_at_ms: now_ms,
        })
    }

    /// 成员变化触发密钥轮换：只推进代次，不结束通话。
    pub fn rotate_generation(&mut self) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.generation
    }

    /// 定时器：振铃/建连超时。
    pub fn tick(&mut self, now_ms: u64) -> Option<CallEvent> {
        if self.is_ended() {
            return None;
        }
        if self.state == CallState::Ringing && now_ms >= self.ring_deadline_ms {
            self.end(EndReason::Timeout, now_ms);
        } else if matches!(self.state, CallState::Accepted | CallState::Connecting)
            && self.connect_deadline_ms.is_some_and(|d| now_ms >= d)
        {
            self.end(EndReason::Failed, now_ms);
        } else {
            return None;
        }
        Some(CallEvent::Ended {
            call_id: self.call_id.clone(),
            reason: self.end_reason.unwrap_or(EndReason::Failed),
            ended_at_ms: now_ms,
        })
    }

    /// 取走待落库的记录（只返回一次，防止重复挂断写两条）。
    pub fn take_record(&mut self) -> Option<CallRecord> {
        if !self.is_ended() || self.record_taken {
            return None;
        }
        self.record_taken = true;
        Some(CallRecord {
            call_id: self.call_id.clone(),
            conv_id: self.conv_id.clone(),
            caller: self.caller.user.clone(),
            callee: self.callee.clone(),
            caller_device: self.caller.device.clone(),
            answer_device: self.answered_by.as_ref().map(|d| d.device.clone()),
            video: self.video,
            generation: self.generation,
            started_at_ms: self.started_at_ms,
            answered_at_ms: self.answered_at_ms,
            ended_at_ms: self.ended_at_ms.unwrap_or(self.started_at_ms),
            reason: self.end_reason.unwrap_or(EndReason::Failed),
        })
    }

    fn expire_if_needed(&mut self, now_ms: u64) -> Result<(), CallError> {
        if self.state == CallState::Ringing && now_ms >= self.ring_deadline_ms {
            self.end(EndReason::Timeout, now_ms);
            return Err(CallError::AlreadyEnded);
        }
        Ok(())
    }

    fn require_participant(&self, user: &str) -> Result<(), CallError> {
        if self.is_participant(user) {
            Ok(())
        } else {
            Err(CallError::NotInvited)
        }
    }

    fn illegal(&self, action: &'static str) -> CallError {
        CallError::Illegal {
            action,
            state: self.state,
        }
    }

    fn end(&mut self, reason: EndReason, now_ms: u64) {
        self.state = CallState::Ended;
        self.end_reason = Some(reason);
        self.ended_at_ms = Some(now_ms);
    }
}
