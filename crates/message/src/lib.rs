//! `wxlike-message` — the P3 read-diffusion mailbox (ADR-16/17, 总蓝图第四部分).
//!
//! 三支柱（direct / group / channel）共用**同一套信箱基础设施**：`owner_type`
//! 区分属主，序列号按属主独立、单点原子生成，只有 normal 通道占用序列号并进
//! 时间线（不变式 1–3）。存储今天是 SQLite（P6 迁 PG 分区），接口形状按
//! "按 seq 拉取 + 游标确认 + 变更事件流"设计，即 PG 分区版可直接平移。
//!
//! 数据模型（蓝图 4.1 的直接落法）：
//! * `mailbox` — 每属主有序信箱（normal 通道独占），`msg_id` UNIQUE 去重；
//! * `owner_seq` — 单点原子序列号（`UPDATE … RETURNING`，多写节点禁止各自生成）；
//! * `read_cursor` — 公共信箱不记个人进度，未读 = 最新 seq − 游标（ZSET 差值
//!   的 SQLite 过渡等价，接口签名不变）；
//! * `msg_user_state` — 删除/置顶/标记只对自己生效，不动物理信箱；
//! * `mailbox_change` — 信箱变更事件（撤回/批量撤回/编辑态），离线端重连按
//!   version 补同步（第六轮补充 17：读扩散下撤回 = 逻辑删除 + 变更广播）；
//! * `ephemeral` — ephemeral 通道：落库、不进时间线、不占序列号，只更新既有
//!   卡片（红包领取状态、广告回执）。
//!
//! 消息类型注册表（ADR-17）在编译期定死：每个 type_id 固定通道类别，append
//! 时校验，绕过注册表的帧直接拒绝。

mod conversations;
mod delivery;
mod local_history;
mod push;
mod secret_chat;
mod session_manage;
mod submit;
mod sync;

pub use conversations::{
    ConvPrefs, ConversationCursor, ConversationEvent, ConversationFilter, ConversationPage,
    ConversationRow, ConversationScope, PrefField, MAX_SCOPE_CONVERSATIONS,
};
pub use delivery::{
    DeliveryTask, ResumePlan, ResumePolicy, DEFAULT_LEASE_MS, MAX_CLAIM_BATCH, TASK_RETENTION_MS,
};
pub use local_history::{
    HistorySearchHit, HistorySearchPage, JumpWindow, LocalHistoryPage, LocalHistoryRow,
    MergeReport, PurgeReport, RetentionPolicy,
};
pub use push::{
    DispatchReport, NoopPort, Platform, PushDevice, PushError, PushPort, PushTarget, RecordingPort,
    SyncHint, DEFAULT_AGGREGATION_WINDOW_MS, TOKEN_RETENTION_MS,
};
pub use secret_chat::{
    AgreementProposal, BurnEntry, BurnState, EphemeralSecretMessage, EphemeralSecretStore,
    NotImplementedAgreement, SecretChatService, SecretError, SecretKeyAgreementPort, SecretPolicy,
    SecretResult, SecretSessionStatus, SessionKeyHandle,
};
pub use session_manage::{BatchOpResult, BatchReport, LocalDeleteState, DELETE_RECOVER_WINDOW_MS};
pub use submit::{
    ForwardMessageInput, SubmitOutcome, SubmitRecipient, SubmitRequest, RECALL_WINDOW_MS,
};
pub use sync::{NoteOutcome, SyncSchedule, SyncScheduler, SyncStep, SyncTrigger};

// ---- 以下为从原 lib.rs 内联实现拆出的模块（规格 target/refactor-split-spec.md）----
mod model;
mod pg_history_archive;
mod pg_store;
mod port;
mod store;

pub use model::{
    channel_class_of, mirror_of, read_receipt_allowed, BodyKind, CardUpdate, ChannelClass,
    MailChange, MailError, MailMessage, MemberChange, OwnerType, Result, SyncDirective, DELTA_MAX,
    READ_RECEIPT_MAX_MEMBERS,
};
pub use pg_history_archive::{
    PgHistoryArchive, PgHistoryArchiveError, PgHistoryArchiveResult, PgMessageSearchHit,
};
pub use pg_store::{PgMessageError, PgMessageStore, PgResult};
pub use port::{MessageStorePort, MessageStorePortError, MessageStorePortFuture};
pub(crate) use store::tx::{
    apply_projection_row_tx, bump_change, insert_mailbox_tx, next_seq_tx,
    refresh_projection_after_recall_tx, row_to_mail, touch_projection_tx, MailInsert,
    ProjectionRowInput,
};
pub use store::{AppendWithMetaInput, MessageStore};
