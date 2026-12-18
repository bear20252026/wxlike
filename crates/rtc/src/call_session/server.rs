//! 呼叫服务端：多呼叫编排、忙线索引、邀请 / 接听 / 挂断与媒体令牌校验。
//!
//! [`CallServer`] 持有全部进行中的 [`CallSession`] 与忙线索引；单次呼叫的
//! 状态迁移委托给 [`CallSession`]，本模块只做鉴权、查忙、令牌签发与记录落库。

use super::*;
use crate::call_store::CallRecordSink;
use crate::token::{MediaClaims, MediaScope, MediaTokenInput, TokenSigner};

/// 服务端需要的成员资格来源（G02 的会话/成员表）。测试与并行开发可以用
/// 真实集合实现；最终集成必须接平台成员表。
pub trait Membership {
    fn member_allowed(&self, conv_id: &str, user: &str) -> bool;
}

/// 一次邀请的输出：调用方据此把 ring 推给被叫的全部设备。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteOutcome {
    pub call_id: String,
    pub generation: u64,
    pub devices: Vec<String>,
    pub expires_at_ms: u64,
}

/// 已结束通话在内存中的有界归档上限：结束后从活动 `calls` 移除（防止
/// 长生命周期服务里 calls 只增不减的内存泄漏，issue #638 P1-8），但保留
/// 最近若干条以满足重复挂断幂等、`session()` 终态查询与旧令牌 AlreadyEnded。
const MAX_ENDED_ARCHIVE: usize = 64;

/// 服务端呼叫做者。所有命令都先鉴权/查忙，再改状态。
pub struct CallServer<M: Membership, R: CallRecordSink> {
    signer: TokenSigner,
    membership: M,
    records: R,
    /// 进行中的通话（`len()` 只计这里）。
    calls: std::collections::HashMap<String, CallSession>,
    /// 最近结束的通话归档（有界，FIFO 淘汰），用于终态幂等与查询。
    ended: std::collections::VecDeque<(String, CallSession)>,
    /// user -> call_id（忙线索引；结束即移除）。
    busy: std::collections::HashMap<String, String>,
    seq: u64,
}

impl<M: Membership, R: CallRecordSink> CallServer<M, R> {
    pub fn new(signer: TokenSigner, membership: M, records: R) -> Self {
        Self {
            signer,
            membership,
            records,
            calls: std::collections::HashMap::new(),
            ended: std::collections::VecDeque::new(),
            busy: std::collections::HashMap::new(),
            seq: 0,
        }
    }

    pub fn signer(&self) -> &TokenSigner {
        &self.signer
    }

    pub fn membership(&self) -> &M {
        &self.membership
    }

    /// 成员表变更（退群/封禁）后，服务端把新状态交回状态机。
    pub fn membership_mut(&mut self) -> &mut M {
        &mut self.membership
    }

    pub fn records(&self) -> &R {
        &self.records
    }

    /// 查询通话：先查活动表，再查有界归档（结束后仍可读到 Ended 状态）。
    pub fn session(&self, call_id: &str) -> Option<&CallSession> {
        if let Some(session) = self.calls.get(call_id) {
            return Some(session);
        }
        self.ended
            .iter()
            .find(|(id, _)| id == call_id)
            .map(|(_, session)| session)
    }

    /// 活动通话数（不含已结束归档）。
    pub fn len(&self) -> usize {
        self.calls.len()
    }

    pub fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    /// 取活动通话的可变引用；已归档终态返回 [`CallError::AlreadyEnded`]，
    /// 完全不存在返回 [`CallError::NotFound`]。
    fn active_session_mut(&mut self, call_id: &str) -> Result<&mut CallSession, CallError> {
        // 无 panic 写法：Some 直接返回可变引用；None 时再区分“已归档终态”与
        // “完全不存在”，保持 AlreadyEnded / NotFound 语义（issue #638 返工）。
        match self.calls.get_mut(call_id) {
            Some(session) => Ok(session),
            None => {
                if self.ended.iter().any(|(id, _)| id == call_id) {
                    Err(CallError::AlreadyEnded)
                } else {
                    Err(CallError::NotFound)
                }
            }
        }
    }

    /// 通话是否已结束并归档（用于 rejoin 等只读前置判定）。
    fn is_archived_ended(&self, call_id: &str) -> bool {
        self.ended
            .iter()
            .any(|(id, session)| id == call_id && session.is_ended())
    }

    pub fn invite(
        &mut self,
        caller: DeviceRef,
        conv_id: &str,
        callee: &str,
        devices: Vec<String>,
        video: bool,
        now_ms: u64,
    ) -> Result<InviteOutcome, CallError> {
        if conv_id.is_empty() || callee.is_empty() {
            return Err(CallError::BadInput("conv and callee are required"));
        }
        if caller.user == callee {
            return Err(CallError::BadInput("cannot call yourself"));
        }
        if !self.membership.member_allowed(conv_id, &caller.user)
            || !self.membership.member_allowed(conv_id, callee)
        {
            return Err(CallError::MembershipRevoked);
        }
        if let Some(busy) = self.busy_call(&caller.user, callee) {
            return Err(CallError::Busy(busy));
        }
        let call_id = self.next_call_id(now_ms);
        let devices: Vec<String> = devices.into_iter().filter(|d| !d.is_empty()).collect();
        let session = CallSession::new(
            &call_id,
            conv_id,
            caller.clone(),
            callee,
            devices,
            video,
            now_ms,
        )?;
        let outcome = InviteOutcome {
            call_id: call_id.clone(),
            generation: session.generation(),
            devices: session.invited_devices.iter().cloned().collect(),
            expires_at_ms: session.ring_deadline_ms(),
        };
        self.busy.insert(caller.user.clone(), call_id.clone());
        self.busy.insert(callee.to_string(), call_id.clone());
        self.calls.insert(call_id, session);
        Ok(outcome)
    }

    /// 被叫设备接听；只有赢家拿到媒体令牌。
    pub fn accept(
        &mut self,
        call_id: &str,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<AcceptOutcome, CallError> {
        // 先取 conv_id 并释放可变借用，再做成员复核：active_session_mut 返回的
        // 引用绑定整个 &mut self，不能在其存活时再访问 self.membership。
        let conv_id = {
            let session = self.active_session_mut(call_id)?;
            session.conv_id().to_string()
        };
        // 接听前复核成员资格：邀请发出后被叫可能已退群/被封禁，不能只靠
        // 邀请时的快照（issue #638 P1-8）。失败则撤销并结束通话。
        if !self.membership.member_allowed(&conv_id, user) {
            {
                let session = self.active_session_mut(call_id)?;
                session.revoke_membership(user, now_ms);
            }
            self.finish(call_id);
            return Err(CallError::MembershipRevoked);
        }
        let (event, generation) = {
            let session = self.active_session_mut(call_id)?;
            let event = session.accept(user, device, now_ms)?;
            (event, session.generation())
        };
        let token = self.issue_token(call_id, user, device, generation, now_ms)?;
        Ok(AcceptOutcome { event, token })
    }

    pub fn begin_connecting(&mut self, call_id: &str, user: &str) -> Result<CallEvent, CallError> {
        let session = self.active_session_mut(call_id)?;
        session.begin_connecting(user)
    }

    pub fn media_connected(&mut self, call_id: &str, user: &str) -> Result<CallEvent, CallError> {
        let session = self.active_session_mut(call_id)?;
        session.media_connected(user)
    }

    pub fn reject(
        &mut self,
        call_id: &str,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<EndOutcome, CallError> {
        let session = self.active_session_mut(call_id)?;
        let outcome = session.reject(user, device, now_ms)?;
        self.finish(call_id);
        Ok(outcome)
    }

    pub fn cancel(
        &mut self,
        call_id: &str,
        user: &str,
        now_ms: u64,
    ) -> Result<EndOutcome, CallError> {
        let session = self.active_session_mut(call_id)?;
        let outcome = session.cancel(user, now_ms)?;
        self.finish(call_id);
        Ok(outcome)
    }

    pub fn hangup(
        &mut self,
        call_id: &str,
        user: &str,
        now_ms: u64,
    ) -> Result<EndOutcome, CallError> {
        // 活动通话走状态机；已归档终态的重复挂断幂等返回 already_ended
        // （测试约束：second/third hangup 均为 Ok 且 already_ended=true）。
        if let Some(session) = self.calls.get_mut(call_id) {
            let outcome = session.hangup(user, now_ms)?;
            self.finish(call_id);
            return Ok(outcome);
        }
        if self.is_archived_ended(call_id) {
            return Ok(EndOutcome {
                ended: true,
                already_ended: true,
            });
        }
        Err(CallError::NotFound)
    }

    /// 重新入房 / ICE 重启：再次校验成员资格并签发新令牌。
    pub fn rejoin(
        &mut self,
        call_id: &str,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<String, CallError> {
        if self.is_archived_ended(call_id) {
            return Err(CallError::AlreadyEnded);
        }
        // 先在短作用域内完成状态/参与者校验并取出 conv_id，释放可变借用后
        // 再访问 self.membership（active_session_mut 的引用绑定整个 &mut self）。
        let conv_id = {
            let session = self.active_session_mut(call_id)?;
            if session.is_ended() {
                return Err(CallError::AlreadyEnded);
            }
            if !session.is_participant(user) || !session.active_device_ok(user, device) {
                return Err(CallError::NotInvited);
            }
            session.conv_id().to_string()
        };
        if !self.membership.member_allowed(&conv_id, user) {
            {
                let session = self.active_session_mut(call_id)?;
                session.revoke_membership(user, now_ms);
            }
            self.finish(call_id);
            return Err(CallError::MembershipRevoked);
        }
        let generation = {
            let session = self.active_session_mut(call_id)?;
            session.generation()
        };
        self.issue_token(call_id, user, device, generation, now_ms)
    }

    /// 校验媒体令牌：签名、时效、call、scope、代次，以及通话仍在进行。
    pub fn verify_media_token(&self, token: &str, now_ms: u64) -> Result<MediaClaims, CallError> {
        let claims = self.signer.verify(token, now_ms)?;
        // 归档通话仍可查到，但其终态必须拒绝令牌（AlreadyEnded）。
        let session = self.session(&claims.call).ok_or(CallError::NotFound)?;
        if session.is_ended() {
            return Err(CallError::AlreadyEnded);
        }
        if claims.scope != MediaScope::Call {
            return Err(CallError::Token(TokenError::WrongScope));
        }
        if claims.generation != session.generation() {
            return Err(CallError::Token(TokenError::StaleGeneration));
        }
        if !session.active_device_ok(&claims.user, &claims.device) {
            return Err(CallError::Token(TokenError::WrongCall));
        }
        Ok(claims)
    }

    /// 退群/封禁：结束该用户在当前会话里的通话，并推进代次让旧令牌作废。
    pub fn revoke_member(&mut self, conv_id: &str, user: &str, now_ms: u64) -> Vec<CallEvent> {
        let affected: Vec<String> = self
            .calls
            .values()
            .filter(|s| s.conv_id() == conv_id && s.is_participant(user) && !s.is_ended())
            .map(|s| s.call_id().to_string())
            .collect();
        let mut events = Vec::new();
        for call_id in affected {
            if let Some(session) = self.calls.get_mut(&call_id) {
                if let Some(ev) = session.revoke_membership(user, now_ms) {
                    events.push(ev);
                }
            }
            self.finish(&call_id);
        }
        events
    }

    /// 成员变化（非移除）触发媒体密钥轮换。
    pub fn rotate_generation(&mut self, call_id: &str) -> Result<u64, CallError> {
        self.calls
            .get_mut(call_id)
            .ok_or(CallError::NotFound)
            .map(CallSession::rotate_generation)
    }

    /// 定时器：返回所有因超时结束的事件。
    pub fn tick(&mut self, now_ms: u64) -> Vec<CallEvent> {
        let ids: Vec<String> = self.calls.keys().cloned().collect();
        let mut events = Vec::new();
        for id in ids {
            let ended = self.calls.get_mut(&id).and_then(|s| s.tick(now_ms));
            if let Some(ev) = ended {
                events.push(ev);
                self.finish(&id);
            }
        }
        events
    }

    fn busy_call(&self, caller: &str, callee: &str) -> Option<String> {
        [caller, callee]
            .into_iter()
            .find_map(|u| self.busy.get(u).cloned())
    }

    fn next_call_id(&mut self, now_ms: u64) -> String {
        self.seq += 1;
        format!("c{now_ms:x}-{:x}", self.seq)
    }

    fn issue_token(
        &self,
        call_id: &str,
        user: &str,
        device: &str,
        generation: u64,
        now_ms: u64,
    ) -> Result<String, CallError> {
        Ok(self.signer.issue_for(&MediaTokenInput {
            call: call_id,
            user,
            device,
            scope: MediaScope::Call,
            generation,
            now_ms,
            ttl_ms: MEDIA_TOKEN_TTL_MS,
        })?)
    }

    /// 通话若已结束：落一条记录、清忙线索引，并从活动表移入有界归档。幂等。
    fn finish(&mut self, call_id: &str) {
        // 先在活动表内完成收尾（忙线/记录），再移出到归档，避免长生命周期
        // 服务里已结束通话在 calls 中无限累积（issue #638 P1-8）。
        let should_archive = {
            let Some(session) = self.calls.get_mut(call_id) else {
                return;
            };
            if !session.is_ended() {
                return;
            }
            self.busy.remove(&session.caller().user.clone());
            self.busy.remove(session.callee());
            if let Some(record) = session.take_record() {
                let _ = self.records.save(&record);
            }
            true
        };
        if !should_archive {
            return;
        }
        if let Some(session) = self.calls.remove(call_id) {
            self.ended.push_back((call_id.to_string(), session));
            while self.ended.len() > MAX_ENDED_ARCHIVE {
                self.ended.pop_front();
            }
        }
    }
}
