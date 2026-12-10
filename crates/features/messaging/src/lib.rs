//! G03 桌面聊天编排 crate（features 层）。
//!
//! 定位（见 `docs/full-platform-delivery/teams/G03.md` 与 `docs/plan/chat.md`）：
//! * **本地历史**：`wxlike_message::local_history` 的桌面编排——按会话分页、
//!   跳转定位、本机搜索、保留期/容量清理、在线增量合并去重；离线可读。
//! * **会话管理**：置顶/免打扰/归档（跨端偏好）、标记未读（本机视图）、
//!   本地删除可恢复窗口与全端删除（服务端语义）分开、批量操作逐条结果、
//!   置顶→时间排序与未读一致性。
//! * **秘密聊天**：会话密钥协商端口 [`wxlike_message::SecretKeyAgreementPort`]
//!   的缺省实现是 `NotImplementedAgreement`（无真实 E2EE 通道，不伪造加密）；
//!   阅后即焚计时/内存明文销毁、截图/转发禁用策略标记、退出即清。
//!
//! 注册协议（desktop-bridge-contract.md 第七节）：本 crate 是 G03 独占写权限内的
//! 新 crate，尚未加入根 `Cargo.toml` workspace members；由 R1 在波次结束时登记。
//! 桥侧碎片见 `ui/src-tauri/src/core_bridge/domains/chat.inc`；新 UI 前端在
//! `apps/desktop-web/src/win/`（旧 Web 壳已随 `legacy-ui-final` tag 退役，见 docs/old-ui-retirement.md）。

pub mod actions;
pub mod service;

pub use actions::{history, secret, session, BatchOp, BatchRequest, RecoverWindow};
pub use service::{ChatService, FeatureError, FeatureResult};

// 重新导出领域类型，桥/前端适配层只需依赖本 crate。
pub use wxlike_message::{
    BatchReport, BurnEntry, BurnState, EphemeralSecretStore, LocalDeleteState, LocalHistoryPage,
    LocalHistoryRow, MergeReport, PurgeReport, RetentionPolicy, SecretChatService, SecretError,
    SecretKeyAgreementPort, SecretPolicy, SecretResult, SecretSessionStatus, SessionKeyHandle,
};
