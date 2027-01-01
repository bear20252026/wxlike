//! 信箱领域模型与纯函数：属主/通道分类、错误、消息/变更/卡片/成员类型、
//! 通道注册表、时间线镜像与已读回执门槛。

use thiserror::Error;
use wxlike_core::msgmeta::rich_kind;

/// Owner kinds (ADR-16). direct owners are normalized user pairs
/// (`d-{a}~{b}`), groups are group ids, channels are channel ids — the
/// string forms live with the social layer; this crate only needs the kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerType {
    Direct,
    Group,
    Channel,
}

impl OwnerType {
    pub fn as_str(&self) -> &'static str {
        match self {
            OwnerType::Direct => "direct",
            OwnerType::Group => "group",
            OwnerType::Channel => "channel",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "direct" => Some(OwnerType::Direct),
            "group" => Some(OwnerType::Group),
            "channel" => Some(OwnerType::Channel),
            _ => None,
        }
    }
}

/// Delivery channels (ADR-17). Only `Normal` occupies a seq and the timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelClass {
    /// 信箱 + 序列号 + 持久化。
    Normal,
    /// 不占序列号、只投在线 —— 本 crate **不存储**，投递是网关的事。
    HighPriority,
    /// 落库、不进时间线，只更新既有卡片。
    Ephemeral,
}

/// 消息类型注册表（ADR-17）：type_id → 通道类别。
///
/// 首批注册 P1/P2 已有的业务消息；新增类型必须在此登记，否则 `append`
/// 拒绝——注册表是通道语义的唯一裁决点，避免各调用点各自理解。
pub fn channel_class_of(type_id: &str) -> Option<ChannelClass> {
    match type_id {
        // normal: 进时间线的全部内容形态
        "text"
        | "system"
        | "image"
        | rich_kind::FILE
        | rich_kind::STICKER
        | rich_kind::VOICE
        | rich_kind::VIDEO
        | "msg.forward"
        | "msg.merge"
        | "e2ee.dm"
        | "miniapp.card"
        | "ad.card"
        | "wallet.redpacket" => Some(ChannelClass::Normal),
        // high_priority: 网关直投，不落库
        "typing" | "rtc-signal" | "call.signal" | "live.signal" | "live.danmaku" => {
            Some(ChannelClass::HighPriority)
        }
        // ephemeral: 卡片状态回写
        "wallet.redpacket.claim" | "ad.receipt" | "msg.edit.state" => Some(ChannelClass::Ephemeral),
        _ => None,
    }
}

/// Envelope → 时间线条目 `(type_id, payload)`。
///
/// `None` 表示**不进时间线**：回执、正在输入、撤回（撤回走 `withdraw`）、
/// 以及注册表里没有的类型。宁可漏镜像也不要塞错——信箱是未读与同步的唯一
/// 真相，脏数据会一直跟着用户。
pub fn mirror_of(env: &wxlike_core::Envelope) -> Option<(String, String)> {
    use wxlike_core::types::MsgBody;
    match &env.body {
        MsgBody::Text(text) => Some(("text".to_string(), text.clone())),
        // 系统提示（入群/改名/撤回占位）也在时间线上，要计入未读
        MsgBody::Notice(text) => Some(("system".to_string(), text.clone())),
        MsgBody::Custom { kind, payload } => match channel_class_of(kind) {
            Some(ChannelClass::Normal) => Some((kind.clone(), payload.to_string())),
            // high_priority / ephemeral / 未注册：不进时间线
            _ => None,
        },
        // 裸字节没有类型信息（历史遗留的 Blob 路径）：不猜，跳过
        MsgBody::Bytes(_) | MsgBody::Recall { .. } => None,
    }
}

#[derive(Debug, Error)]
pub enum MailError {
    #[error("unregistered message type {0:?} (add it to the registry first)")]
    UnregisteredType(String),
    #[error("type {0:?} is a {1:?} message and must not enter the normal timeline")]
    WrongChannel(String, &'static str),
    #[error("unknown owner kind {0:?}")]
    BadOwner(String),
    #[error("storage failure: {0}")]
    Storage(#[from] rusqlite::Error),
    #[error("withdraw refused: unknown message or not the author's own")]
    WithdrawRefused,
    #[error("invalid submit input: {0}")]
    InvalidInput(&'static str),
    #[error("idempotency key reuse with different content for device {0:?}")]
    IdempotencyConflict(String),
    #[error("edit refused: {0}")]
    EditRefused(&'static str),
    #[error("recall window elapsed ({0} ms)")]
    RecallWindowElapsed(u64),
    #[error("forward refused: {0}")]
    ForwardRefused(&'static str),
    #[error("no delivery recipients remain for this conversation")]
    NoRecipients,
}

pub type Result<T> = std::result::Result<T, MailError>;

/// One timeline row (normal channel). Recalled rows carry the placeholder —
/// the original body is overwritten, exactly like the transitional hub store.
#[derive(Clone, Debug, PartialEq)]
pub struct MailMessage {
    pub seq: u64,
    pub msg_id: String,
    pub sender: String,
    /// Device that submitted the message (`` for rows written before G03).
    pub sender_device: String,
    pub type_id: String,
    /// Opaque payload text. Plain messages carry JSON; ciphertext messages
    /// carry the sealed envelope and the server never derives a plaintext
    /// replacement from it.
    pub payload: String,
    /// `plain` or `ciphertext` — read paths must not treat sealed bytes as
    /// renderable content.
    pub body_kind: BodyKind,
    pub sent_at_ms: u64,
    /// Monotonic edit version (`0` = never edited).
    pub edit_version: u32,
    pub withdrawn: bool,
    pub recalled_at_ms: Option<u64>,
    /// Source message id for forwards; `None` for ordinary messages.
    pub forward_of: Option<String>,
}

/// Whether a message body is plain JSON or an opaque sealed envelope.
///
/// G03 never decrypts and never invents content: a `Ciphertext` row keeps the
/// bytes exactly as submitted, and projections expose an empty preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    Plain,
    Ciphertext,
}

impl BodyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BodyKind::Plain => "plain",
            BodyKind::Ciphertext => "ciphertext",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "plain" => Some(BodyKind::Plain),
            "ciphertext" => Some(BodyKind::Ciphertext),
            _ => None,
        }
    }
}

/// A mailbox change event (recall / batch recall / edit-state), versioned for
/// offline resync.
#[derive(Clone, Debug, PartialEq)]
pub struct MailChange {
    pub version: u64,
    pub msg_id: String,
    pub kind: String,
    pub actor: String,
    pub at_ms: u64,
}

/// An ephemeral-channel card update (latest state wins by msg_id of its own).
#[derive(Clone, Debug, PartialEq)]
pub struct CardUpdate {
    pub rowid: i64,
    pub owner: (OwnerType, String),
    pub type_id: String,
    pub payload: String,
    pub target_msg_id: String,
    pub sent_at_ms: u64,
}

impl ChannelClass {
    pub(crate) fn as_static(&self) -> &'static str {
        match self {
            ChannelClass::Normal => "normal",
            ChannelClass::HighPriority => "high_priority",
            ChannelClass::Ephemeral => "ephemeral",
        }
    }
}

// ---------------------------------------------------------------------------
// sync-service（OpenIM 五层差分契约的总蓝图落法）+ read-service 门槛
// ---------------------------------------------------------------------------

/// 成员变更日志行（蓝图 4.1 表 ③ 的 crate 内落法）。
#[derive(Clone, Debug, PartialEq)]
pub struct MemberChange {
    pub version: u64,
    pub kind: String,
    pub user_id: String,
    pub payload: String,
}

/// 五层同步决策：客户端报 `(自己持有的版本, 自己持有的成员数)`，服务端按
/// 契约给出下一动作。阈值：增量 > [`DELTA_MAX`] 时收口为全量（第 4 层）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncDirective {
    /// 第 1 层：版本一致，无事可做。
    UpToDate,
    /// 第 2 层：版本差在阈值内，按 `since_version` 拉增量。
    Delta { since_version: u64 },
    /// 第 3 层：版本链断裂（客户端版本超前/未知属主），全量快照兜底。
    FullResync,
    /// 第 4 层：版本差超过 [`DELTA_MAX`]，直接收口为全量（比逐段拉省往返）。
    BatchCollapse,
}

/// 增量拉取上限：超过它改走全量（第 4 层收口阈值）。
pub const DELTA_MAX: u64 = 200;

/// read-service 门槛（蓝图第六轮 18）：已读回执只保留在 1:1 与 ≤500 人群，
/// 万人群/频道默认只做未读。这是默认关闭的开关，不是禁令——属主可显式开。
pub const READ_RECEIPT_MAX_MEMBERS: u64 = 500;

pub fn read_receipt_allowed(owner: OwnerType, member_count: u64) -> bool {
    match owner {
        OwnerType::Direct => true,
        OwnerType::Group | OwnerType::Channel => member_count <= READ_RECEIPT_MAX_MEMBERS,
    }
}
