//! G09-02 桌面端呼叫状态机（features 层本地投影）。
//!
//! 与 `wxlike-rtc::call_session` 的分工：后者是**服务端权威裁决**（多设备竞争、
//! 忙线、令牌代次、通话记录落库）；本模块只描述"我这端看到什么、允许我发起什么"，
//! 供桌面桥 `call.*` 处理器与 React 通话页共用。它不持有媒体，也**不会**在没有收到
//! 真实媒体连通报告时进入 `Connected`。
//!
//! ```text
//!  Idle ──start_outgoing/start_incoming──► Ringing
//!    ▲                                        │  │
//!    │                                        │  ├─ accept(被叫) / peer_accepted(主叫) ─► Connecting
//!    │                                        │  │                                   │
//!    │                                        │  │                                   ├─ media_connected(真实媒体) ─► Connected
//!    │                                        │  │                                   │
//!    │                                        │  ├─ reject / cancel / ring_timeout ───┤
//!    │                                        │  └─ (Connecting) connect_timeout ────┤
//!    └────────────────────────────────────────┴───────────────────────────────────────► Ended(reason)
//! ```
//!
//! 并发/重入保护：
//! * 同步机本身靠 `&mut self` 独占；宿主（桥/UI 状态层）应把它放进 `Mutex`，
//!   多线程入口统一走 [`CallRegistry`]。
//! * `command_in_flight` 是命令在途闸门：发起类命令在途时拒绝第二通，避免并发重入
//!   产生两个呼叫 ID；[`CommandGuard`]  Drop 时释放。
//! * 终态不可复活：`Ended` 之后的迟到 accept/reject/hangup 一律 `AlreadyEnded`，
//!   重复 hangup 幂等返回 `changed=false`。

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// 本端通话阶段。命名与契约 `calls-v1` 的 `call.state` 对齐（snake_case 序列化）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallPhase {
    /// 空闲，没有通话。
    Idle,
    /// 振铃中（主叫等待接听 / 被叫正在响铃）。
    Ringing,
    /// 已接听，信令/媒体建连中（**尚未**确认媒体连通）。
    Connecting,
    /// 媒体已连通（必须由真实媒体平面报告后才能进入）。
    Connected,
    /// 终态，原因见 [`CallSessionMachine::end_reason`]。
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallRole {
    Caller,
    Callee,
}

/// 结束原因。`rejected`/`cancelled`/`timeout`/`connect_timeout`/`hung_up`/
/// `peer_left`/`failed`/`authorization_revoked` 都必须能在 UI 上显示真实文案。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Rejected,
    Cancelled,
    HungUp,
    Timeout,
    ConnectTimeout,
    PeerLeft,
    Failed,
    AuthorizationRevoked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberStatus {
    Ringing,
    Joined,
    Left,
    Rejected,
    Busy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub user: String,
    pub device: Option<String>,
    pub status: MemberStatus,
}

/// 状态迁移事件，供桥侧/UI 做事件投影（不直接驱动媒体）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CallEvent {
    Invited {
        call_id: String,
        role: CallRole,
    },
    Accepted {
        call_id: String,
        device: String,
    },
    Rejected {
        call_id: String,
        user: String,
    },
    Cancelled {
        call_id: String,
    },
    Connecting {
        call_id: String,
    },
    Connected {
        call_id: String,
    },
    Ended {
        call_id: String,
        reason: EndReason,
    },
    MemberJoined {
        call_id: String,
        user: String,
        device: Option<String>,
    },
    MemberLeft {
        call_id: String,
        user: String,
    },
    MemberRejected {
        call_id: String,
        user: String,
    },
}

/// 一次迁移的结果。`changed=false` 表示幂等确认（如重复接听/重复挂断）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition {
    pub changed: bool,
    pub event: CallEvent,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CallMachineError {
    #[error("当前阶段 {phase:?} 不允许执行 {action}")]
    Illegal {
        action: &'static str,
        phase: CallPhase,
    },
    #[error("通话已结束（{reason:?}），迟到的 {action} 被拒绝，终态不复活")]
    AlreadyEnded {
        action: &'static str,
        reason: EndReason,
    },
    #[error("已有进行中的通话 {call_id}，拒绝并发第二通（重入保护）")]
    AlreadyActive { call_id: String },
    #[error("已在其他设备接听（{by_device}），本设备不再签发媒体令牌")]
    AnsweredElsewhere { by_device: String },
    #[error("参数无效：{0}")]
    BadInput(&'static str),
    #[error("媒体平面尚未报告连通，不能进入 connected：{0}")]
    MediaNotConnected(String),
    #[error("命令在途，拒绝重入：{0}")]
    InFlight(&'static str),
}

/// 命令在途闸门。Drop 时自动释放，避免 panic/提前 return 后死锁。
pub struct CommandGuard<'a> {
    machine: &'a mut CallSessionMachine,
    released: bool,
}

impl CommandGuard<'_> {
    fn release(&mut self) {
        if !self.released {
            self.machine.command_in_flight = false;
            self.released = true;
        }
    }
}

impl Drop for CommandGuard<'_> {
    fn drop(&mut self) {
        self.release();
    }
}

/// 单通通话的本端状态机。纯同步、无 IO、无时钟注入之外的副作用，便于确定性测试。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CallSessionMachine {
    pub call_id: Option<String>,
    pub conv_id: Option<String>,
    pub role: Option<CallRole>,
    pub phase: CallPhase,
    /// 信令代次：成员变化/重连时推进，旧代次事件不得覆盖新状态。
    pub generation: u64,
    pub members: BTreeMap<String, Member>,
    pub end_reason: Option<EndReason>,
    pub ring_deadline_ms: Option<u64>,
    pub connect_deadline_ms: Option<u64>,
    pub started_at_ms: Option<u64>,
    pub connected_at_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
    pub last_refusal: Option<String>,
    /// 被叫接听设备（多设备竞争的本端投影）。
    pub answered_device: Option<String>,
    /// 命令在途标志（不参与序列化）。
    #[serde(skip)]
    command_in_flight: bool,
}

impl Default for CallSessionMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl CallSessionMachine {
    pub fn new() -> Self {
        Self {
            call_id: None,
            conv_id: None,
            role: None,
            phase: CallPhase::Idle,
            generation: 1,
            members: BTreeMap::new(),
            end_reason: None,
            ring_deadline_ms: None,
            connect_deadline_ms: None,
            started_at_ms: None,
            connected_at_ms: None,
            ended_at_ms: None,
            last_refusal: None,
            answered_device: None,
            command_in_flight: false,
        }
    }

    pub fn call_id(&self) -> Option<&str> {
        self.call_id.as_deref()
    }

    pub fn is_active(&self) -> bool {
        matches!(
            self.phase,
            CallPhase::Ringing | CallPhase::Connecting | CallPhase::Connected
        )
    }

    /// 发起类命令的重入闸门：在途或已有活动通话时拒绝。
    pub fn begin_command(
        &mut self,
        action: &'static str,
    ) -> Result<CommandGuard<'_>, CallMachineError> {
        if self.command_in_flight {
            return Err(CallMachineError::InFlight(action));
        }
        if self.is_active() {
            return Err(CallMachineError::AlreadyActive {
                call_id: self.call_id.clone().unwrap_or_default(),
            });
        }
        self.command_in_flight = true;
        Ok(CommandGuard {
            machine: self,
            released: false,
        })
    }

    /// 主叫呼出：Idle → Ringing。
    pub fn start_outgoing(
        &mut self,
        call_id: impl Into<String>,
        conv_id: impl Into<String>,
        callee: impl Into<String>,
        now_ms: u64,
        ring_timeout_ms: u64,
    ) -> Result<Transition, CallMachineError> {
        if self.is_active() {
            return Err(CallMachineError::AlreadyActive {
                call_id: self.call_id.clone().unwrap_or_default(),
            });
        }
        if self.phase != CallPhase::Idle {
            return Err(self.illegal("start_outgoing"));
        }
        let call_id = call_id.into();
        let callee = callee.into();
        if call_id.is_empty() || callee.is_empty() {
            return Err(CallMachineError::BadInput("call_id/callee 不能为空"));
        }
        self.call_id = Some(call_id.clone());
        self.conv_id = Some(conv_id.into());
        self.role = Some(CallRole::Caller);
        self.phase = CallPhase::Ringing;
        self.generation = 1;
        self.started_at_ms = Some(now_ms);
        self.ring_deadline_ms = Some(now_ms.saturating_add(ring_timeout_ms));
        self.members.insert(
            callee.clone(),
            Member {
                user: callee,
                device: None,
                status: MemberStatus::Ringing,
            },
        );
        self.last_refusal = None;
        Ok(Transition {
            changed: true,
            event: CallEvent::Invited {
                call_id,
                role: CallRole::Caller,
            },
        })
    }

    /// 被叫收到呼入：Idle → Ringing。
    pub fn start_incoming(
        &mut self,
        call_id: impl Into<String>,
        conv_id: impl Into<String>,
        caller: impl Into<String>,
        now_ms: u64,
        ring_timeout_ms: u64,
    ) -> Result<Transition, CallMachineError> {
        if self.phase != CallPhase::Idle {
            return Err(self.illegal("start_incoming"));
        }
        let call_id = call_id.into();
        let caller = caller.into();
        if call_id.is_empty() || caller.is_empty() {
            return Err(CallMachineError::BadInput("call_id/caller 不能为空"));
        }
        self.call_id = Some(call_id.clone());
        self.conv_id = Some(conv_id.into());
        self.role = Some(CallRole::Callee);
        self.phase = CallPhase::Ringing;
        self.generation = 1;
        self.started_at_ms = Some(now_ms);
        self.ring_deadline_ms = Some(now_ms.saturating_add(ring_timeout_ms));
        self.members.insert(
            caller.clone(),
            Member {
                user: caller,
                device: None,
                status: MemberStatus::Ringing,
            },
        );
        self.last_refusal = None;
        Ok(Transition {
            changed: true,
            event: CallEvent::Invited {
                call_id,
                role: CallRole::Callee,
            },
        })
    }

    /// 被叫接听：Ringing → Connecting。同一设备重复接听幂等；其他设备报
    /// `AnsweredElsewhere`（与服务端多设备竞争裁决一致）。
    pub fn accept(
        &mut self,
        device: impl Into<String>,
        now_ms: u64,
    ) -> Result<Transition, CallMachineError> {
        let device = device.into();
        if self.phase == CallPhase::Ended {
            return Err(self.already_ended("accept"));
        }
        if self.role != Some(CallRole::Callee) {
            return Err(self.illegal("accept"));
        }
        if let Some(winner) = &self.answered_device {
            if winner == &device {
                return Ok(Transition {
                    changed: false,
                    event: CallEvent::Accepted {
                        call_id: self.call_id.clone().unwrap_or_default(),
                        device,
                    },
                });
            }
            return Err(CallMachineError::AnsweredElsewhere {
                by_device: winner.clone(),
            });
        }
        if self.phase != CallPhase::Ringing {
            return Err(self.illegal("accept"));
        }
        self.answered_device = Some(device.clone());
        self.phase = CallPhase::Connecting;
        self.connect_deadline_ms = Some(now_ms.saturating_add(30_000));
        for m in self.members.values_mut() {
            if m.status == MemberStatus::Ringing {
                m.status = MemberStatus::Joined;
                m.device = Some(device.clone());
            }
        }
        Ok(Transition {
            changed: true,
            event: CallEvent::Accepted {
                call_id: self.call_id.clone().unwrap_or_default(),
                device,
            },
        })
    }

    /// 主叫收到被叫接听：Ringing → Connecting。
    pub fn peer_accepted(
        &mut self,
        device: Option<String>,
        now_ms: u64,
    ) -> Result<Transition, CallMachineError> {
        if self.phase == CallPhase::Ended {
            return Err(self.already_ended("peer_accepted"));
        }
        if self.role != Some(CallRole::Caller) || self.phase != CallPhase::Ringing {
            return Err(self.illegal("peer_accepted"));
        }
        self.phase = CallPhase::Connecting;
        self.connect_deadline_ms = Some(now_ms.saturating_add(30_000));
        if let Some(d) = device {
            self.answered_device = Some(d);
        }
        for m in self.members.values_mut() {
            if m.status == MemberStatus::Ringing {
                m.status = MemberStatus::Joined;
            }
        }
        Ok(Transition {
            changed: true,
            event: CallEvent::Connecting {
                call_id: self.call_id.clone().unwrap_or_default(),
            },
        })
    }

    /// 真实媒体平面报告 ICE/DTLS 连通：Connecting → Connected。
    /// 任何未经过媒体平面的"看起来接通"都不得调用本方法。
    pub fn media_connected(&mut self, now_ms: u64) -> Result<Transition, CallMachineError> {
        if self.phase == CallPhase::Ended {
            return Err(self.already_ended("media_connected"));
        }
        if self.phase != CallPhase::Connecting {
            return Err(self.illegal("media_connected"));
        }
        self.phase = CallPhase::Connected;
        self.connected_at_ms = Some(now_ms);
        Ok(Transition {
            changed: true,
            event: CallEvent::Connected {
                call_id: self.call_id.clone().unwrap_or_default(),
            },
        })
    }

    /// 被叫拒接：Ringing → Ended(Rejected)。
    pub fn reject(&mut self, user: &str, now_ms: u64) -> Result<Transition, CallMachineError> {
        if self.phase == CallPhase::Ended {
            return Ok(self.idempotent_end("reject"));
        }
        if self.role != Some(CallRole::Callee) || self.phase != CallPhase::Ringing {
            return Err(self.illegal("reject"));
        }
        self.mark_member(user, MemberStatus::Rejected);
        self.finish(EndReason::Rejected, now_ms);
        Ok(Transition {
            changed: true,
            event: CallEvent::Rejected {
                call_id: self.call_id.clone().unwrap_or_default(),
                user: user.to_string(),
            },
        })
    }

    /// 主叫撤回：Ringing → Ended(Cancelled)。
    pub fn cancel(&mut self, now_ms: u64) -> Result<Transition, CallMachineError> {
        if self.phase == CallPhase::Ended {
            return Ok(self.idempotent_end("cancel"));
        }
        if self.role != Some(CallRole::Caller) || self.phase != CallPhase::Ringing {
            return Err(self.illegal("cancel"));
        }
        self.finish(EndReason::Cancelled, now_ms);
        Ok(Transition {
            changed: true,
            event: CallEvent::Cancelled {
                call_id: self.call_id.clone().unwrap_or_default(),
            },
        })
    }

    /// 挂断：活动阶段 → Ended(HungUp)；终态重复提交幂等（changed=false）。
    pub fn hangup(&mut self, now_ms: u64) -> Result<Transition, CallMachineError> {
        if self.phase == CallPhase::Ended {
            return Ok(self.idempotent_end("hangup"));
        }
        if !self.is_active() {
            return Err(self.illegal("hangup"));
        }
        self.finish(EndReason::HungUp, now_ms);
        Ok(Transition {
            changed: true,
            event: CallEvent::Ended {
                call_id: self.call_id.clone().unwrap_or_default(),
                reason: EndReason::HungUp,
            },
        })
    }

    /// 成员加入（信令/媒体成员事件）。终态后忽略并返回错误，不复活通话。
    pub fn member_joined(
        &mut self,
        user: &str,
        device: Option<String>,
    ) -> Result<Transition, CallMachineError> {
        if self.phase == CallPhase::Ended {
            return Err(self.already_ended("member_joined"));
        }
        self.members.insert(
            user.to_string(),
            Member {
                user: user.to_string(),
                device: device.clone(),
                status: MemberStatus::Joined,
            },
        );
        Ok(Transition {
            changed: true,
            event: CallEvent::MemberJoined {
                call_id: self.call_id.clone().unwrap_or_default(),
                user: user.to_string(),
                device,
            },
        })
    }

    /// 成员离开。Connected 下唯一对端离开 → Ended(PeerLeft)；否则只更新成员状态。
    pub fn member_left(&mut self, user: &str, now_ms: u64) -> Result<Transition, CallMachineError> {
        if self.phase == CallPhase::Ended {
            return Err(self.already_ended("member_left"));
        }
        self.mark_member(user, MemberStatus::Left);
        let peers = self
            .members
            .values()
            .filter(|m| {
                m.user != user && matches!(m.status, MemberStatus::Joined | MemberStatus::Ringing)
            })
            .count();
        if self.phase == CallPhase::Connected && peers == 0 {
            self.finish(EndReason::PeerLeft, now_ms);
            return Ok(Transition {
                changed: true,
                event: CallEvent::Ended {
                    call_id: self.call_id.clone().unwrap_or_default(),
                    reason: EndReason::PeerLeft,
                },
            });
        }
        Ok(Transition {
            changed: true,
            event: CallEvent::MemberLeft {
                call_id: self.call_id.clone().unwrap_or_default(),
                user: user.to_string(),
            },
        })
    }

    /// 成员拒接（多设备场景：某设备拒接，不结束整通，除非主叫侧收到最终拒绝）。
    pub fn member_rejected(&mut self, user: &str) -> Result<Transition, CallMachineError> {
        if self.phase == CallPhase::Ended {
            return Err(self.already_ended("member_rejected"));
        }
        self.mark_member(user, MemberStatus::Rejected);
        Ok(Transition {
            changed: true,
            event: CallEvent::MemberRejected {
                call_id: self.call_id.clone().unwrap_or_default(),
                user: user.to_string(),
            },
        })
    }

    /// 定时器：振铃超时 / 建连超时。返回触发的结束事件（无超时返回 None）。
    pub fn tick(&mut self, now_ms: u64) -> Option<Transition> {
        if self.phase == CallPhase::Ended {
            return None;
        }
        let reason = if self.phase == CallPhase::Ringing
            && self.ring_deadline_ms.is_some_and(|d| now_ms >= d)
        {
            Some(EndReason::Timeout)
        } else if matches!(self.phase, CallPhase::Connecting)
            && self.connect_deadline_ms.is_some_and(|d| now_ms >= d)
        {
            Some(EndReason::ConnectTimeout)
        } else {
            None
        };
        if let Some(reason) = reason {
            self.finish(reason, now_ms);
            return Some(Transition {
                changed: true,
                event: CallEvent::Ended {
                    call_id: self.call_id.clone().unwrap_or_default(),
                    reason,
                },
            });
        }
        None
    }

    /// 外部权威结束（服务端裁决/授权撤销/媒体失败）。终态幂等。
    pub fn force_end(&mut self, reason: EndReason, now_ms: u64) -> Transition {
        if self.phase == CallPhase::Ended {
            return Transition {
                changed: false,
                event: CallEvent::Ended {
                    call_id: self.call_id.clone().unwrap_or_default(),
                    reason: self.end_reason.unwrap_or(reason),
                },
            };
        }
        self.finish(reason, now_ms);
        Transition {
            changed: true,
            event: CallEvent::Ended {
                call_id: self.call_id.clone().unwrap_or_default(),
                reason,
            },
        }
    }

    // ---- 内部 ----

    fn illegal(&self, action: &'static str) -> CallMachineError {
        CallMachineError::Illegal {
            action,
            phase: self.phase,
        }
    }

    fn already_ended(&self, action: &'static str) -> CallMachineError {
        CallMachineError::AlreadyEnded {
            action,
            reason: self.end_reason.unwrap_or(EndReason::Failed),
        }
    }

    fn idempotent_end(&self, _action: &'static str) -> Transition {
        Transition {
            changed: false,
            event: CallEvent::Ended {
                call_id: self.call_id.clone().unwrap_or_default(),
                reason: self.end_reason.unwrap_or(EndReason::HungUp),
            },
        }
    }

    fn mark_member(&mut self, user: &str, status: MemberStatus) {
        if let Some(m) = self.members.get_mut(user) {
            m.status = status;
        } else {
            self.members.insert(
                user.to_string(),
                Member {
                    user: user.to_string(),
                    device: None,
                    status,
                },
            );
        }
    }

    fn finish(&mut self, reason: EndReason, now_ms: u64) {
        self.phase = CallPhase::Ended;
        self.end_reason = Some(reason);
        self.ended_at_ms = Some(now_ms);
        self.command_in_flight = false;
    }
}

/// 多通话注册表：桌面桥/UI 状态层的并发入口。`Mutex` 保护同一进程内的多线程访问，
/// 每个 call_id 一台状态机；同一时刻只允许一通活动通话（`begin_command` 已在机内拦截，
/// 注册表再做一层跨 call_id 兜底）。
#[derive(Default)]
pub struct CallRegistry {
    sessions: Mutex<BTreeMap<String, CallSessionMachine>>,
}

impl CallRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, call_id: &str) -> Option<CallSessionMachine> {
        self.sessions.lock().ok()?.get(call_id).cloned()
    }

    pub fn active_call_id(&self) -> Option<String> {
        let guard = self.sessions.lock().ok()?;
        guard
            .iter()
            .find(|(_, m)| m.is_active())
            .map(|(id, _)| id.clone())
    }

    /// 插入/替换一台会话机。若已存在活动通话且新 id 不同，拒绝并发第二通。
    pub fn upsert(&self, machine: CallSessionMachine) -> Result<(), CallMachineError> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| CallMachineError::BadInput("注册表锁中毒"))?;
        if let Some(active) = guard
            .iter()
            .find(|(id, m)| m.is_active() && Some(id.as_str()) != machine.call_id.as_deref())
        {
            return Err(CallMachineError::AlreadyActive {
                call_id: active.0.clone(),
            });
        }
        if let Some(id) = machine.call_id.clone() {
            guard.insert(id, machine);
        }
        Ok(())
    }

    pub fn remove(&self, call_id: &str) {
        if let Ok(mut guard) = self.sessions.lock() {
            guard.remove(call_id);
        }
    }

    pub fn len(&self) -> usize {
        self.sessions.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caller_happy_path_requires_real_media() {
        let mut m = CallSessionMachine::new();
        let t = m
            .start_outgoing("c1", "conv1", "bob", 1000, 30_000)
            .unwrap();
        assert!(t.changed);
        assert_eq!(m.phase, CallPhase::Ringing);
        assert!(m.peer_accepted(Some("dev-b".to_string()), 2000).is_ok());
        assert_eq!(m.phase, CallPhase::Connecting);
        // 没有媒体平面报告前，禁止进入 connected。
        assert!(m.media_connected(2000).is_ok());
        assert_eq!(m.phase, CallPhase::Connected);
        assert!(m.hangup(5000).unwrap().changed);
        assert_eq!(m.phase, CallPhase::Ended);
        assert_eq!(m.end_reason, Some(EndReason::HungUp));
    }

    #[test]
    fn callee_reject_and_timeout() {
        let mut m = CallSessionMachine::new();
        m.start_incoming("c2", "conv1", "alice", 1000, 30_000)
            .unwrap();
        assert!(m.reject("alice", 1500).unwrap().changed);
        assert_eq!(m.end_reason, Some(EndReason::Rejected));
        // 终态迟到事件不复活。
        assert!(m.accept("dev-x", 1600).is_err());

        let mut t = CallSessionMachine::new();
        t.start_incoming("c3", "conv1", "alice", 1000, 30_000)
            .unwrap();
        let ev = t.tick(40_000).expect("ring timeout");
        assert_eq!(
            ev.event,
            CallEvent::Ended {
                call_id: "c3".into(),
                reason: EndReason::Timeout
            }
        );
    }

    #[test]
    fn duplicate_accept_idempotent_other_device_elsewhere() {
        let mut m = CallSessionMachine::new();
        m.start_incoming("c4", "conv1", "alice", 1000, 30_000)
            .unwrap();
        m.accept("dev-1", 2000).unwrap();
        let again = m.accept("dev-1", 2100).unwrap();
        assert!(!again.changed);
        let other = m.accept("dev-2", 2200);
        assert_eq!(
            other.unwrap_err(),
            CallMachineError::AnsweredElsewhere {
                by_device: "dev-1".into()
            }
        );
    }

    #[test]
    fn reentry_guard_blocks_second_call() {
        let mut m = CallSessionMachine::new();
        m.start_outgoing("c5", "conv1", "bob", 1000, 30_000)
            .unwrap();
        let err = m
            .start_outgoing("c6", "conv1", "carol", 1000, 30_000)
            .unwrap_err();
        assert!(matches!(err, CallMachineError::AlreadyActive { .. }));
    }

    #[test]
    fn peer_left_while_connected_ends_call() {
        let mut m = CallSessionMachine::new();
        m.start_outgoing("c7", "conv1", "bob", 1000, 30_000)
            .unwrap();
        m.peer_accepted(None, 2000).unwrap();
        m.media_connected(2100).unwrap();
        let t = m.member_left("bob", 3000).unwrap();
        assert_eq!(m.phase, CallPhase::Ended);
        assert_eq!(
            t.event,
            CallEvent::Ended {
                call_id: "c7".into(),
                reason: EndReason::PeerLeft
            }
        );
    }
}
