//! 群通话房间制（ADR-7 / 合同 §3.7）：通话房间**独立于群消息管道**，
//! 不占用群信箱、不写序列号。房间是有状态的：谁在房里、谁能静音谁、
//! 锁门后谁能进——这些都不属于消息层。
//!
//! 与 1:1 通话（[`crate::call`]）的关系：房间复用同一套信令与媒体栈，
//! 只是把"两方状态机"换成"多方名册 + 管控动作"。所以本模块是纯状态机，
//! 不碰 str0m，也不碰网络——房间状态可以脱离媒体栈单独验收。
//!
//! ADR-25 之后本模块多了三件事，都是**服务端事实**，不外包给 sidecar：
//!
//! 1. [`EngineGate`] 与 [`MediaEngine`]：媒体引擎归属。线上只允许一个引擎在线，
//!    str0m 是冷备，冷备不得拥有正在服务的房间（否则就是两套房间事实）。
//! 2. [`Room::member_command`]：成员状态机的**唯一**变更入口，带 CAS
//!    （`expected_revision`）与设备席位，用来裁决同时加入、离席后的迟到信令、
//!    以及被重放的旧状态快照。
//! 3. [`Room::take_audit`]：房间审计。每个允许与每个拒绝都留痕，只存 id 与
//!    结论码，不存 SDP/IP/密钥。
//!
//! 权限模型（合同 §3.7「静音/踢人/锁定/录制」）：
//!
//! | 动作 | 主持人 | 管理员 | 成员 | 本人 |
//! |---|---|---|---|---|
//! | 静音自己 | ✅ | ✅ | ✅ | — |
//! | 静音他人 | ✅ | ✅ | ❌ | — |
//! | 踢人 | ✅ | ✅（不能踢主持人/管理员） | ❌ | — |
//! | 锁定房间 | ✅ | ❌ | ❌ | — |
//! | 客户端录制旗标 | ✅ | ❌ | ❌ | — |
//! | 服务端 Egress 录制 | ❌ | ❌ | ❌ | ❌（ADR-25 关闭） |
//! | 转让主持 | ✅ | ❌ | ❌ | — |
//!
//! 三条安全默认值：**锁门后成员进不来**（显式的管理员入房动作仍可进，便于
//! 处置）、**被踢者不可再进**（ban 名单随房间生命周期）、**主持人离开自动移交**
//! （移交给最早加入的管理员，没有则最早加入的成员；空房即结束）。

mod audit;
mod commands;
mod engine;
mod lifecycle;
mod member;
mod model;
mod service;
mod state;

pub use audit::{RoomAuditAction, RoomAuditEntry};
pub use engine::{
    CreateError, EgressError, EgressPlan, EngineError, EngineGate, MediaEngine, RecordingMode,
};
pub use member::{MemberAction, MemberCommand, MemberError, MemberErrorCode, MemberOutcome};
pub use model::{
    DeviceSeat, LeaveOutcome, MemberState, Participant, Result, Role, Room, RoomError, Track,
    ACCESS_TTL_MS, AUDIT_QUEUE_CAP, DEFAULT_DEPARTURE_TIMEOUT_SECS, DEFAULT_EMPTY_TIMEOUT_SECS,
    RECONNECT_GRACE_MS, SIGNAL_QUEUE_CAP,
};
pub use state::{
    plan_participant_events, ConnectionStateTracker, DisconnectReason, RoomCloseReason,
    SidecarConnectionState, SidecarParticipantState, SidecarRoomEvent, SidecarStateEffect,
    SidecarStateReport,
};
