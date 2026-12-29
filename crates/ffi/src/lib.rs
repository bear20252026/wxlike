//! `wxlike-ffi`：把客户端协议层通过 UniFFI 暴露给原生移动端壳（Android Kotlin / iOS Swift）。
//!
//! 分工只有一条：**业务逻辑在 Rust，原生壳只画界面并接入平台能力**。
//! 这个 crate 导出的每个方法都在 Rust 侧做完该做的判断（权限、重试、
//! 离线兜底、消息怎么变成可渲染的行），再把结果交给绑定；壳侧拿到的是
//! “可以直接渲染的东西”，不是“需要再算一遍的原始数据”。
//!
//! 三条边界：
//!
//! 1. **不碰服务端栈**。实时长连接只依赖纯客户端传输层
//!    `wxlike-transport-client`（WS/QUIC 客户端、心跳、断线重连、帧编解码），
//!    不依赖 `wxlike-net`/axum/tower：链接它不会把 web server 塞进手机的 .so。
//!    实时入站消息与连接态事件经既有 [`EventSink`] 回调推给原生壳
//!    （`subscribe_events` + `start_realtime`），离线/退避仍由 outbox 与
//!    `history/unread` 兜底。
//! 2. **catalog 命令一律走 `wxlike_client::execute::Executor`**。权限判定
//!    （`crates/cmd` 的 Policy）必须在发请求之前发生，移动端不能绕过它
//!    自己拼 URL——绕过就是第四套实现。少数**设备侧专用动作**（登录/扫码/
//!    媒体分片/推送 token/头像，以及移动端专用的 `recall_message`、
//!    `favorite_message`）在 FFI 层用带显式入参校验的 `Http` 直发：它们要么
//!    不在 cmd catalog，要么被移动端保守的 destructive 策略挡住（撤回），
//!    且都有对应的 UI 确认与服务端鉴权，不构成对通用命令策略的绕过。
//! 3. **本地库只做渲染缓存**。未读、排序、序列号的真相在服务端信箱
//!    （`crates/message`）；这里的 SQLite 只存“断网时还能显示什么”。
//!
//! 凭据存储（issue #514）：access / refresh token 由原生壳经 Android Keystore /
//! iOS Keychain 加密持久化，冷启动解密后注入 `WxlikeClient` 的进程内内存槽；
//! Rust 侧 SQLite（`wxlike.db`）只缓存消息 / 会话 / outbox，**绝不写明文 token**。
//! 消息正文缓存仍位于应用私有目录 SQLite，本地不做静态加密（已知待加固项，
//! 见 `docs/mobile-acceptance.md`）。

// MSVC 的 link.exe 在给 cdylib 生成导入库时会往 stdout 打一行
// "正在创建库 … 和对象 …"。那是正常提示，但 rustc 1.9x 起把它算作
// `linker_messages` 警告，而六关里的 `clippy --all-targets -- -D warnings`
// 会因为链接器的一句客套话红掉。带上 `unknown_lints` 是为了在还没有这个
// lint 的旧 rustc 上不反过来产生"未知 lint"警告。
#![allow(unknown_lints, linker_messages)]

mod cache_adapter;
mod client;
mod error;
mod events;
// 进程级唯一共享 Tokio runtime（issue #685）：私有模块，不进入 UniFFI 导出面。
mod runtime;
mod secrets;
mod types;

pub use cache_adapter::Cache;
pub use client::translation::{
    translation_default_mode, FfiConsentStatus, FfiTranslationClient, FfiTranslationError,
    FfiTranslationResult,
};
pub use client::{direct_conv_id, new_wxlike_client_with_secrets, WxlikeClient};
pub use error::{classify, WxlikeError};
pub use events::EventSink;
pub use secrets::SecretStore;
pub use types::{
    ChatMessage, ConversationList, ConversationRow, FfiCallIceInfo, FfiCallSession,
    FfiFavoriteRecord, FfiFavoriteResult, FfiForwardResult, FfiFriend, FfiFriendRequest,
    FfiFriendTarget, FfiGroupCreated, FfiGroupInfo, FfiLiveKitToken, FfiMediaBlob,
    FfiMediaUploadResult, FfiMediaUploadSession, FfiMediaUploadStatus, FfiProfile, FfiQrDecision,
    FfiQrExchangeResult, FfiQrPoll, FfiQrScanResult, FfiQrTicket, FfiRecallResult, FfiRedPacket,
    FfiRedPacketClaim, FfiRedPacketClaimView, FfiRedPacketDetail, FfiSmsChallenge,
    FfiStatementEntry, FfiStatementPage, FfiTransfer, FfiTransferDraft, FfiUploadPartAck,
    FfiUploadProgress, FfiWalletBalance, FlushReport, LiveInfo, LiveState, MessagePage,
    OutboxEntry, OutboxState, OutboxSummary, RealtimeInfo, SendOutcome, SessionInfo,
    SessionRefreshResult, UnreadState,
};

uniffi::setup_scaffolding!();
