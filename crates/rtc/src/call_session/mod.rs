//! G09-02 服务端裁决的 1:1 呼叫状态机。
//!
//! 客户端状态机（[`crate::state`]）只描述"我这端看到什么"；真正决定
//! "谁接听、谁忙线、哪个设备的令牌有效"的必须是服务端。本模块是那层
//! 权威：
//!
//! ```text
//! Ringing ──accept(第一个设备)──► Accepted ──SDP 开始──► Connecting ──媒体连通──► Active
//!    │                                │                       │
//!    ├──reject────────────────────────┴───────────────────────┴──► Ended(Rejected/HungUp/...)
//!    ├──cancel / 30s 未接 ──────────────────────────────────────► Ended(Cancelled/Timeout)
//!    └──退群 / 封禁 ────────────────────────────────────────────► Ended(AuthorizationRevoked)
//! ```
//!
//! 四条硬规则：
//!
//! 1. **多设备竞争由服务端 CAS**：邀请同时发到被叫的全部设备，第一个
//!    `accept` 赢；其余设备得到 `AnsweredElsewhere`，不再签发令牌。
//! 2. **忙线先于信令**：任一参与方已在未结束的通话里，邀请直接 `Busy`，
//!    不产生第二个呼叫 ID。
//! 3. **令牌绑定 user/device/call/代次**（[`crate::token`]）；退群/封禁让
//!    代次失效，旧令牌连重新入房都做不到。
//! 4. **结束是终态**：乱序到达的 accept/reject 不会复活通话；重复挂断幂等，
//!    通话记录只落一条。
//!
//! 通话记录经 [`crate::call_store::CallRecordSink`] 落库；本模块自带 SQLite 实现
//! （[`crate::call_store::SqliteCallRecords`]），真实服务接线由 G00 按
//! `integration-requests/G09/G09-02.yaml` 执行。
//!
//! 拆分说明：单次呼叫的状态迁移（`session`）与服务端编排（`server`）
//! 分在子模块里，共用 [`CallSession`] 的字段与 [`CallServer`] 的内部原语。
//! 公开面仍由 `crate::call_session` 暴露——`lib.rs` 的 `pub mod call_session`
//! 不变，外部调用点不需要改。

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::token::TokenError;

mod server;
mod session;

pub use server::{CallServer, InviteOutcome, Membership};

/// 振铃超时：30 秒无人接听即结束（与客户端状态机一致）。
pub const RING_TIMEOUT_MS: u64 = 30_000;
/// 接听后媒体建连超时：30 秒还没 Connected 视为失败。
pub const CONNECT_TIMEOUT_MS: u64 = 30_000;
/// 媒体令牌寿命：足够完成 ICE/DTLS，过期后必须重新入房。
pub const MEDIA_TOKEN_TTL_MS: u64 = 120_000;

/// 一次呼叫里的设备身份。`user` 来自认证会话，`device` 来自设备注册表。
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DeviceRef {
    pub user: String,
    pub device: String,
}

impl DeviceRef {
    pub fn new(user: impl Into<String>, device: impl Into<String>) -> Self {
        Self {
            user: user.into(),
            device: device.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallState {
    Ringing,
    Accepted,
    Connecting,
    Active,
    Ended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Rejected,
    Cancelled,
    HungUp,
    Busy,
    Timeout,
    Failed,
    AuthorizationRevoked,
}

/// 通话记录。落库后是审计与"最近通话"列表的唯一来源。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRecord {
    pub call_id: String,
    pub conv_id: String,
    pub caller: String,
    pub callee: String,
    pub caller_device: String,
    pub answer_device: Option<String>,
    pub video: bool,
    pub generation: u64,
    pub started_at_ms: u64,
    pub answered_at_ms: Option<u64>,
    pub ended_at_ms: u64,
    pub reason: EndReason,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CallEvent {
    Invited {
        call_id: String,
        generation: u64,
        devices: Vec<String>,
        expires_at_ms: u64,
    },
    Accepted {
        call_id: String,
        generation: u64,
        user: String,
        device: String,
    },
    AnsweredElsewhere {
        call_id: String,
        device: String,
        by_device: String,
    },
    Connecting {
        call_id: String,
    },
    Active {
        call_id: String,
    },
    Ended {
        call_id: String,
        reason: EndReason,
        ended_at_ms: u64,
    },
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CallError {
    #[error("call not found")]
    NotFound,
    #[error("user is not a participant of this call")]
    NotInvited,
    #[error("device was not invited")]
    DeviceNotInvited,
    #[error("participant is busy in call {0}")]
    Busy(String),
    #[error("call already ended")]
    AlreadyEnded,
    #[error("call was already answered on device {0}")]
    AnsweredElsewhere(String),
    #[error("cannot {action} while call is {state:?}")]
    Illegal {
        action: &'static str,
        state: CallState,
    },
    #[error("membership was revoked")]
    MembershipRevoked,
    #[error("media token rejected: {0}")]
    Token(#[from] TokenError),
    #[error("invalid call request: {0}")]
    BadInput(&'static str),
}

/// 结束类命令的结果。`already_ended` 为真表示这是重复提交（幂等成功）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndOutcome {
    pub ended: bool,
    pub already_ended: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcceptOutcome {
    pub event: CallEvent,
    pub token: String,
}

/// 一次呼叫的服务端事实。所有时间都由调用方传入，便于确定性测试。
#[derive(Clone, Debug)]
pub struct CallSession {
    pub(super) call_id: String,
    pub(super) conv_id: String,
    pub(super) caller: DeviceRef,
    pub(super) callee: String,
    pub(super) invited_devices: BTreeSet<String>,
    pub(super) video: bool,
    pub(super) generation: u64,
    pub(super) state: CallState,
    pub(super) answered_by: Option<DeviceRef>,
    pub(super) started_at_ms: u64,
    pub(super) ring_deadline_ms: u64,
    pub(super) answered_at_ms: Option<u64>,
    pub(super) connect_deadline_ms: Option<u64>,
    pub(super) ended_at_ms: Option<u64>,
    pub(super) end_reason: Option<EndReason>,
    pub(super) record_taken: bool,
}

impl CallSession {
    pub fn new(
        call_id: impl Into<String>,
        conv_id: impl Into<String>,
        caller: DeviceRef,
        callee: impl Into<String>,
        devices: Vec<String>,
        video: bool,
        now_ms: u64,
    ) -> Result<Self, CallError> {
        let callee = callee.into();
        let devices: BTreeSet<String> = devices.into_iter().filter(|d| !d.is_empty()).collect();
        if caller.user == callee {
            return Err(CallError::BadInput("cannot call yourself"));
        }
        if devices.is_empty() {
            return Err(CallError::BadInput("callee has no registered device"));
        }
        Ok(Self {
            call_id: call_id.into(),
            conv_id: conv_id.into(),
            caller,
            callee,
            invited_devices: devices,
            video,
            generation: 1,
            state: CallState::Ringing,
            answered_by: None,
            started_at_ms: now_ms,
            ring_deadline_ms: now_ms.saturating_add(RING_TIMEOUT_MS),
            answered_at_ms: None,
            connect_deadline_ms: None,
            ended_at_ms: None,
            end_reason: None,
            record_taken: false,
        })
    }

    pub fn call_id(&self) -> &str {
        &self.call_id
    }

    pub fn conv_id(&self) -> &str {
        &self.conv_id
    }

    pub fn caller(&self) -> &DeviceRef {
        &self.caller
    }

    pub fn callee(&self) -> &str {
        &self.callee
    }

    pub fn state(&self) -> CallState {
        self.state
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn answered_by(&self) -> Option<&DeviceRef> {
        self.answered_by.as_ref()
    }

    pub fn video(&self) -> bool {
        self.video
    }

    pub fn ring_deadline_ms(&self) -> u64 {
        self.ring_deadline_ms
    }

    pub fn end_reason(&self) -> Option<EndReason> {
        self.end_reason
    }

    pub fn is_ended(&self) -> bool {
        self.state == CallState::Ended
    }

    pub fn is_participant(&self, user: &str) -> bool {
        self.caller.user == user || self.callee == user
    }

    /// 入房/换令牌阶段的设备校验：只认赢下接听竞争的那个设备。
    pub(super) fn active_device_ok(&self, user: &str, device: &str) -> bool {
        if user == self.callee {
            self.answered_by
                .as_ref()
                .is_some_and(|d| d.user == user && d.device == device)
        } else {
            user == self.caller.user && device == self.caller.device
        }
    }
}
