//! 房间审计：审计动作 / 条目模型、审计队列写入与溢出计数，以及命令结果留痕。

use super::*;

/// 房间审计记下的动作类别。允许与拒绝都走同一张表，运维才看得出
/// "谁在试着干什么但没成功"。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomAuditAction {
    RoomCreated,
    EnginePinned,
    MemberChanged,
    MembershipRevoked,
    SeatExpired,
    TokenIssued,
    SignalPosted,
    SignalDropped,
    Mute,
    MuteAll,
    Kicked,
    Lock,
    RecordingFlag,
    /// 服务端 Egress 录制请求（ADR-25 关闭，永远是一条拒绝记录）。
    ServerEgress,
    HostTransferred,
    RoleChanged,
    Hand,
    RoomEnded,
    /// 引擎与信令类型不符（LiveKit 房间收到 str0m 的 ICE trickle）。
    EngineSignalMismatch,
}

impl RoomAuditAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RoomCreated => "room_created",
            Self::EnginePinned => "engine_pinned",
            Self::MemberChanged => "member_changed",
            Self::MembershipRevoked => "membership_revoked",
            Self::SeatExpired => "seat_expired",
            Self::TokenIssued => "token_issued",
            Self::SignalPosted => "signal_posted",
            Self::SignalDropped => "signal_dropped",
            Self::Mute => "mute",
            Self::MuteAll => "mute_all",
            Self::Kicked => "kicked",
            Self::Lock => "lock",
            Self::RecordingFlag => "recording_flag",
            Self::ServerEgress => "server_egress",
            Self::HostTransferred => "host_transferred",
            Self::RoleChanged => "role_changed",
            Self::Hand => "hand",
            Self::RoomEnded => "room_ended",
            Self::EngineSignalMismatch => "engine_signal_mismatch",
        }
    }

    /// 审计行从库里读回来时的反解析。未知值一律 `None`——审计表只由本模块
    /// 写入，读到没见过的动作说明有人在库里动手脚，不能猜。
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "room_created" => Some(Self::RoomCreated),
            "engine_pinned" => Some(Self::EnginePinned),
            "member_changed" => Some(Self::MemberChanged),
            "membership_revoked" => Some(Self::MembershipRevoked),
            "seat_expired" => Some(Self::SeatExpired),
            "token_issued" => Some(Self::TokenIssued),
            "signal_posted" => Some(Self::SignalPosted),
            "signal_dropped" => Some(Self::SignalDropped),
            "mute" => Some(Self::Mute),
            "mute_all" => Some(Self::MuteAll),
            "kicked" => Some(Self::Kicked),
            "lock" => Some(Self::Lock),
            "recording_flag" => Some(Self::RecordingFlag),
            "server_egress" => Some(Self::ServerEgress),
            "host_transferred" => Some(Self::HostTransferred),
            "role_changed" => Some(Self::RoleChanged),
            "hand" => Some(Self::Hand),
            "room_ended" => Some(Self::RoomEnded),
            "engine_signal_mismatch" => Some(Self::EngineSignalMismatch),
            _ => None,
        }
    }
}

/// 一条房间审计。个人数据最小化：只有 id、时间、结论码与水印，
/// **不含** SDP、IP、设备指纹、密钥、媒体内容。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RoomAuditEntry {
    /// 房间内单调序号（与 `revision` 不同：审计包含被拒的命令）。
    pub seq: u64,
    pub at_ms: u64,
    pub room: String,
    /// sidecar 侧房间名（LiveKit 房间名）；冷备引擎下与 `room` 同值。
    pub sidecar_room: String,
    pub conv: String,
    pub actor: String,
    pub action: RoomAuditAction,
    pub target: Option<String>,
    pub device: Option<String>,
    pub revision: u64,
    pub generation: u64,
    /// `Some(..)` 表示这条动作被拒绝，值是稳定结论码。
    pub code: Option<String>,
    /// 上下文短码（`join` / `queue_overflow` / `adr25_disabled` …），
    /// 只有类别与 id，没有内容。
    pub detail: Option<String>,
    /// 引擎名（`livekit` / `str0m`）——"哪个引擎的房间事实"必须可查。
    pub engine: String,
}

impl RoomAuditEntry {
    pub fn denied(&self) -> bool {
        self.code.is_some()
    }
}
impl Room {
    // ---------------- ADR-25：成员状态机、凭证绑定与审计 ----------------

    /// 状态变更即水印前滚。被拒的命令不动它（见 [`MemberCommand::expected_revision`]）。
    pub(super) fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    pub(super) fn audit(
        &mut self,
        action: RoomAuditAction,
        code: Option<MemberErrorCode>,
        actor: &str,
        target: Option<&str>,
        detail: Option<&str>,
    ) {
        self.audit_at(action, code, actor, target, None, None, detail);
    }

    pub(super) fn audit_at(
        &mut self,
        action: RoomAuditAction,
        code: Option<MemberErrorCode>,
        actor: &str,
        target: Option<&str>,
        device: Option<&str>,
        at_ms: Option<u64>,
        detail: Option<&str>,
    ) {
        self.audit_seq = self.audit_seq.saturating_add(1);
        let entry = RoomAuditEntry {
            seq: self.audit_seq,
            at_ms: at_ms.unwrap_or_else(wxlike_core::types::now_ms),
            room: self.id.clone(),
            sidecar_room: self.sidecar_room.clone(),
            conv: self.owner_conv.clone(),
            actor: actor.to_string(),
            action,
            target: target.map(str::to_string),
            device: device.map(str::to_string),
            revision: self.revision,
            generation: self.generation,
            code: code.map(|c| c.as_str().to_string()),
            detail: detail.map(str::to_string),
            engine: self.engine.name().to_string(),
        };
        self.pending_audit.push_back(entry);
        while self.pending_audit.len() > AUDIT_QUEUE_CAP {
            // 房间是短生命周期对象；审计在落库前只排队。溢出说明有人在刷命令
            // ——丢最旧的一条并计数，绝不静默丢掉整个房间的记录。
            self.pending_audit.pop_front();
            self.audit_dropped = self.audit_dropped.saturating_add(1);
        }
    }

    /// 取走待落库的审计（交给 `crate::call_store::RoomAuditSink`）。
    /// 读即清；[`Room::audit_dropped`] 非零说明这段时间有记录被挤掉。
    pub fn take_audit(&mut self) -> Vec<RoomAuditEntry> {
        self.pending_audit.drain(..).collect()
    }

    /// 只看最近若干条（诊断用，不清空）。
    pub fn audit_tail(&self, n: usize) -> Vec<&RoomAuditEntry> {
        self.pending_audit.iter().rev().take(n).rev().collect()
    }

    /// 因队列上限被挤掉的条数（运维必须能看见丢失）。
    pub fn audit_dropped(&self) -> u64 {
        self.audit_dropped
    }

    /// 尚未落库的审计条数。
    pub fn pending_audit(&self) -> usize {
        self.pending_audit.len()
    }
    /// 允许与拒绝都要留痕，且拒绝那条必须带上错误码——审计表是唯一能回答
    /// "为什么这个人没能进房"的地方。
    pub(super) fn audit_member_result(
        &mut self,
        cmd: &MemberCommand,
        applied: &std::result::Result<MemberOutcome, MemberError>,
    ) {
        match applied {
            Ok(outcome) => self.audit_at(
                RoomAuditAction::MemberChanged,
                None,
                &cmd.actor,
                Some(outcome.user.as_str()),
                outcome.device.as_deref(),
                Some(cmd.at_ms),
                Some(cmd.action.name()),
            ),
            Err(err) => {
                let code = err.code();
                self.audit_at(
                    RoomAuditAction::MemberChanged,
                    Some(code),
                    &cmd.actor,
                    cmd.action.target_user().or(Some(cmd.actor.as_str())),
                    cmd.action.device(),
                    Some(cmd.at_ms),
                    Some(cmd.action.name()),
                );
            }
        }
    }
}
