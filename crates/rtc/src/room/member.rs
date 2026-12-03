//! 成员状态机的类型面：结论码、错误、动作、命令与结果；以及命令入口
//! [`Room::member_command`]、CAS / 关闭前置裁决与动作分发。

use super::*;

/// 成员状态机的结论码。审计与错误信息共用同一套稳定字符串，
/// 前端与运维不必再猜"为什么被拒"。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberErrorCode {
    StaleRevision,
    NotMember,
    NoSuchDevice,
    Full,
    Locked,
    Banned,
    Forbidden,
    IllegalState,
    WrongEngine,
    BadInput,
    NotFound,
    /// 策略关闭（ADR-25 的服务端 Egress 录制）。
    Disabled,
    /// 房间已经关闭（上游 `Room.IsClosed()`）。关闭是终态，不再接受任何命令。
    RoomClosed,
    /// sidecar 报告乱序：`state <= current`，上游是**忽略**而不是回滚。
    OutOfOrderSidecarState,
}

impl MemberErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StaleRevision => "stale_revision",
            Self::NotMember => "not_member",
            Self::NoSuchDevice => "no_such_device",
            Self::Full => "room_full",
            Self::Locked => "room_locked",
            Self::Banned => "banned",
            Self::Forbidden => "forbidden",
            Self::IllegalState => "illegal_member_state",
            Self::WrongEngine => "engine_mismatch",
            Self::BadInput => "bad_input",
            Self::NotFound => "room_not_found",
            Self::Disabled => "policy_disabled",
            Self::RoomClosed => "room_closed",
            Self::OutOfOrderSidecarState => "out_of_order_sidecar_state",
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MemberError {
    #[error("room revision moved on: command saw {seen}, current is {current}")]
    StaleRevision { seen: u64, current: u64 },
    #[error("not a participant of this room")]
    NotMember,
    #[error("no such device seat: {0}")]
    NoSuchDevice(String),
    #[error("room is full ({0} seats)")]
    Full(usize),
    #[error("room is locked")]
    Locked,
    #[error("removed from this room earlier")]
    Banned,
    #[error("insufficient role")]
    Forbidden,
    #[error("cannot {action} while device seat is {state:?}")]
    IllegalState {
        action: &'static str,
        state: MemberState,
    },
    #[error("room engine is `{0}`, command needs `{1}`")]
    WrongEngine(&'static str, &'static str),
    #[error("invalid member command: {0}")]
    BadInput(&'static str),
    #[error("room is closed ({0:?})")]
    RoomClosed(RoomCloseReason),
    #[error("out-of-order sidecar state report: `{current:?}` already seen, ignoring `{next:?}`")]
    OutOfOrderSidecarState {
        current: SidecarParticipantState,
        next: SidecarParticipantState,
    },
}

impl MemberError {
    /// 稳定的结论码（进审计、给客户端；不要把内部错误文案当契约）。
    pub fn code(&self) -> MemberErrorCode {
        match self {
            Self::StaleRevision { .. } => MemberErrorCode::StaleRevision,
            Self::NotMember => MemberErrorCode::NotMember,
            Self::NoSuchDevice(_) => MemberErrorCode::NoSuchDevice,
            Self::Full(_) => MemberErrorCode::Full,
            Self::Locked => MemberErrorCode::Locked,
            Self::Banned => MemberErrorCode::Banned,
            Self::Forbidden => MemberErrorCode::Forbidden,
            Self::IllegalState { .. } => MemberErrorCode::IllegalState,
            Self::WrongEngine(..) => MemberErrorCode::WrongEngine,
            Self::BadInput(_) => MemberErrorCode::BadInput,
            Self::RoomClosed(_) => MemberErrorCode::RoomClosed,
            Self::OutOfOrderSidecarState { .. } => MemberErrorCode::OutOfOrderSidecarState,
        }
    }
}

/// 成员状态机的动作。全部由服务端裁决；客户端只上报"我想做"。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberAction {
    /// 占一个设备席位（成员角色）。锁门时拒绝。
    Join { device: String },
    /// 以管理员/主持人身份入房（锁门仍可进，便于处置）。
    JoinAsModerator { device: String, role: Role },
    /// sidecar 回报该设备已连上：`Joining`/`Reconnecting` ⇒ `Active`。
    MarkActive { device: String },
    /// 连接掉了：`Active` ⇒ `Reconnecting`（席位保留到宽限期结束）。
    Disconnect { device: String },
    /// 重连回来了：重新签发凭证前的状态检查。
    Reconnect { device: String },
    /// 主动离席：席位清空即 `Left`，可以再加入。
    Leave { device: String },
    /// 静音/解除自己的一条轨。
    MuteSelf { track: Track, muted: bool },
    /// 主持人/管理员静音他人（服务端静音：下一次凭证签发即失去上行）。
    MuteOther {
        target: String,
        track: Track,
        muted: bool,
    },
    /// 举手/放下。
    Hand { raised: bool },
}

impl MemberAction {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Join { .. } => "join",
            Self::JoinAsModerator { .. } => "join_moderator",
            Self::MarkActive { .. } => "mark_active",
            Self::Disconnect { .. } => "disconnect",
            Self::Reconnect { .. } => "reconnect",
            Self::Leave { .. } => "leave",
            Self::MuteSelf { .. } => "mute_self",
            Self::MuteOther { .. } => "mute_other",
            Self::Hand { .. } => "hand",
        }
    }

    /// 命令涉及的远端用户（只用于审计字段）。
    pub(super) fn target_user(&self) -> Option<&str> {
        match self {
            Self::MuteOther { target, .. } => Some(target),
            _ => None,
        }
    }

    /// 命令涉及的设备席位（只用于审计字段）。
    pub(super) fn device(&self) -> Option<&str> {
        match self {
            Self::Join { device }
            | Self::JoinAsModerator { device, .. }
            | Self::MarkActive { device }
            | Self::Disconnect { device }
            | Self::Reconnect { device }
            | Self::Leave { device } => Some(device),
            Self::MuteSelf { .. } | Self::MuteOther { .. } | Self::Hand { .. } => None,
        }
    }

    /// 是否会改变名册（改变即推进 `generation`，旧凭证整代失效）。
    ///
    /// 裁决点分散在各动作分支里（`cmd_join` / `Leave` / `Reconnect` 各自
    /// `generation += 1`），这里只把"哪些动作算改名册"这条规则留在原地，
    /// 供审计与切路由时对照——真正的判据是代次有没有前滚。
    #[allow(dead_code)]
    fn changes_membership(&self) -> bool {
        matches!(
            self,
            Self::Join { .. }
                | Self::JoinAsModerator { .. }
                | Self::Leave { .. }
                | Self::Reconnect { .. }
        )
    }
}

/// 一条成员命令。`expected_revision` 是 CAS 水印：客户端把自己看到的
/// 房间快照版本带上来，服务端只接受"没有落后"的命令。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberCommand {
    pub actor: String,
    pub action: MemberAction,
    /// 客户端看到的房间水印；`None` 表示不做 CAS（服务端内部动作）。
    pub expected_revision: Option<u64>,
    pub at_ms: u64,
}

/// 命令被接受后的结论。客户端据此更新本地快照，服务端据此广播。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberOutcome {
    pub user: String,
    pub device: Option<String>,
    pub state: MemberState,
    /// 命令生效后的房间水印。
    pub revision: u64,
    /// 命令生效后的成员代次（凭证与 E2EE epoch 绑定它）。
    pub generation: u64,
    pub room_ended: bool,
    pub new_host: Option<String>,
    /// 因为对象离席而被丢弃的积压信令条数。
    pub dropped_signals: usize,
    /// 是否需要重新签发入房凭证（席位变化/静音变化都为真）。
    pub needs_new_token: bool,
}
/// `RoomError` 到 `MemberError` 的收敛映射：成员状态机复用既有的管控原语
/// （[`Room::set_mute`] 等），但对外只暴露自己的错误类型。
pub(super) fn room_to_member(err: RoomError) -> MemberError {
    match err {
        RoomError::Full(n) => MemberError::Full(n),
        RoomError::Locked => MemberError::Locked,
        RoomError::NotMember => MemberError::NotMember,
        RoomError::AlreadyJoined => MemberError::NotMember,
        RoomError::Banned => MemberError::Banned,
        RoomError::Forbidden => MemberError::Forbidden,
        RoomError::NoSuchParticipant => MemberError::NotMember,
        RoomError::CannotKickHost => MemberError::Forbidden,
        RoomError::BadCapacity => MemberError::BadInput("capacity out of range"),
    }
}

/// 入房命令期望落到的角色。`JoinAsModerator` 之外的入房永远是普通成员。
fn role_of_action(action: &MemberAction) -> Role {
    match action {
        MemberAction::JoinAsModerator { role, .. } => *role,
        _ => Role::Member,
    }
}
impl Room {
    /// 成员状态机的**唯一**变更入口：先过 CAS 水印，再按角色/席位裁决，
    /// 允许与拒绝都留审计。
    ///
    /// 三类竞态都在这里裁决：
    ///
    /// * **同时加入**：席位与座位数在同一个 `&mut self` 下串行分配，容量不会
    ///   被超卖；同一设备的重复 `Join` 幂等。
    /// * **离席后的迟到信令**：离席即清空该用户的积压，再给它发信令得到
    ///   `NoSuchParticipant`，而不是"入队后永远没人取"。
    /// * **重放旧状态**：带着旧 `expected_revision` 的命令一律
    ///   [`MemberError::StaleRevision`]，且完全不改动状态。
    pub fn member_command(
        &mut self,
        cmd: &MemberCommand,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        if let Some(err) = self.reject_member_command(cmd) {
            return Err(err);
        }
        let applied = self.apply_member_command(cmd);
        self.audit_member_result(cmd, &applied);
        applied
    }

    /// 三道前置裁决，命中即留拒绝审计并返回错误；全部通过返回 `None`。
    /// 这里刻意**不**改动任何状态：被拒的命令不能让 `revision` 前滚。
    fn reject_member_command(&mut self, cmd: &MemberCommand) -> Option<MemberError> {
        // 上游 `Room.IsClosed()`：关闭后的房间不接受任何命令，连 CAS 都不必再看。
        if let Some(reason) = self.closed {
            self.audit_at(
                RoomAuditAction::MemberChanged,
                Some(MemberErrorCode::RoomClosed),
                if cmd.actor.is_empty() {
                    "<anonymous>"
                } else {
                    &cmd.actor
                },
                None,
                cmd.action.device(),
                Some(cmd.at_ms),
                Some(reason.as_str_name()),
            );
            return Some(MemberError::RoomClosed(reason));
        }
        if cmd.actor.is_empty() {
            self.audit_at(
                RoomAuditAction::MemberChanged,
                Some(MemberErrorCode::BadInput),
                "<anonymous>",
                None,
                None,
                Some(cmd.at_ms),
                Some("empty_actor"),
            );
            return Some(MemberError::BadInput("actor is required"));
        }
        if let Some(seen) = cmd.expected_revision {
            if seen != self.revision {
                self.audit_at(
                    RoomAuditAction::MemberChanged,
                    Some(MemberErrorCode::StaleRevision),
                    &cmd.actor,
                    None,
                    cmd.action.device(),
                    Some(cmd.at_ms),
                    Some("cas"),
                );
                return Some(MemberError::StaleRevision {
                    seen,
                    current: self.revision,
                });
            }
        }
        None
    }
    /// 按动作分发。每个 `cmd_*` 只负责自己那一条状态迁移，公共的水印/代次
    /// 前滚都写在各自里面——审计由 [`Self::member_command`] 统一补。
    fn apply_member_command(
        &mut self,
        cmd: &MemberCommand,
    ) -> std::result::Result<MemberOutcome, MemberError> {
        let actor = cmd.actor.as_str();
        match &cmd.action {
            MemberAction::Join { device } | MemberAction::JoinAsModerator { device, .. } => {
                self.cmd_join(cmd, device, role_of_action(&cmd.action))
            }
            MemberAction::MarkActive { device } => self.cmd_mark_active(actor, device),
            MemberAction::Disconnect { device } => self.cmd_disconnect(actor, device, cmd.at_ms),
            MemberAction::Reconnect { device } => self.cmd_reconnect(actor, device),
            MemberAction::Leave { device } => self.cmd_leave(actor, device, cmd.at_ms),
            MemberAction::MuteSelf { track, muted } => self.cmd_mute_self(actor, *track, *muted),
            MemberAction::MuteOther {
                target,
                track,
                muted,
            } => self.cmd_mute_other(actor, target, *track, *muted),
            MemberAction::Hand { raised } => self.cmd_hand(actor, *raised),
        }
    }
    pub(super) fn role_of(&self, user: &str) -> Result<Role> {
        self.participants
            .get(user)
            .map(|p| p.role)
            .ok_or(RoomError::NotMember)
    }

    pub(super) fn require_host(&self, actor: &str) -> Result<()> {
        match self.role_of(actor)? {
            Role::Host => Ok(()),
            _ => Err(RoomError::Forbidden),
        }
    }
}
