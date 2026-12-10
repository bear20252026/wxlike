//! G03 桌面聊天三块的 action id 与参数/返回形状（冻结契约）。
//!
//! 这些 id 与桥碎片 `ui/src-tauri/src/core_bridge/domains/chat.inc`、新 UI
//! `apps/desktop-web/src/win/service/` 保持一致（旧 Web 壳参考实现见 `legacy-ui-final` tag，
//! 退役台账见 docs/old-ui-retirement.md）。R1 注册时：
//! * `messaging.history.*` / `messaging.session.*` 加入 `messaging_router` 匹配臂；
//! * `secret.*` 加入 `route_for` 新路由臂（`("secret", _) => chat_router`）；
//! * 全部 id 加入 `support_state.inc` 的 `IMPLEMENTED_ACTIONS`（或先 STUBBED）。
//!
//! 安全口径：`user_id`/`device_id` 由桥从认证会话注入，**绝不取自前端 params**；
//! 前端 params 只携带 `conv_id`/`seq`/`limit` 等业务字段。

/// 本地历史（离线可读、在线增量合并去重）。
pub mod history {
    pub const PAGE: &str = "messaging.history.page";
    pub const SEARCH: &str = "messaging.history.search";
    pub const JUMP: &str = "messaging.history.jump";
    pub const RETENTION_GET: &str = "messaging.history.retention.get";
    pub const RETENTION_SET: &str = "messaging.history.retention.set";
    pub const PURGE: &str = "messaging.history.purge";
    pub const CLEAR: &str = "messaging.history.clear";
    pub const STATS: &str = "messaging.history.stats";
}

/// 会话管理（本地与服务端语义分开；批量、幂等、可恢复窗口）。
pub mod session {
    pub const LIST: &str = "messaging.session.list";
    pub const PIN: &str = "messaging.session.pin";
    pub const MUTE: &str = "messaging.session.mute";
    pub const ARCHIVE: &str = "messaging.session.archive";
    pub const MARK_UNREAD: &str = "messaging.session.mark_unread";
    pub const MARK_READ: &str = "messaging.session.mark_read";
    pub const DELETE_LOCAL: &str = "messaging.session.delete_local";
    pub const RESTORE: &str = "messaging.session.restore";
    /// 全端删除（服务端语义）；服务端路由未挂载前显式 NOT_IMPLEMENTED。
    pub const DELETE_EVERYWHERE: &str = "messaging.session.delete_everywhere";
    pub const BATCH: &str = "messaging.session.batch";
    pub const RECOVER_WINDOW: &str = "messaging.session.recover_window";
}

/// 秘密聊天（协商 adapter + NOT_IMPLEMENTED；阅后即焚/策略/退出即清）。
pub mod secret {
    /// 会话密钥协商：无真实 E2EE 通道 → NOT_IMPLEMENTED，不伪造加密。
    pub const AGREE: &str = "secret.session.agree";
    pub const ENABLE: &str = "secret.session.enable";
    pub const STATUS: &str = "secret.session.status";
    pub const DISABLE: &str = "secret.session.disable";
    pub const EXIT_CLEAR: &str = "secret.session.exit_clear";
    pub const MESSAGE_BURN: &str = "secret.message.burn";
    pub const MESSAGE_TICK: &str = "secret.message.tick";
    pub const POLICY_GET: &str = "secret.policy.get";
}

/// 批量操作单条命令。`action` 取值：pin/mute/archive/mark_read/delete_local/restore。
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct BatchOp {
    pub action: String,
    pub conv_id: String,
    #[serde(default)]
    pub value: Option<bool>,
}

/// 批量请求。
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct BatchRequest {
    pub ops: Vec<BatchOp>,
}

/// 统一的"本地删除可恢复窗口"返回。
#[derive(Clone, Debug, serde::Serialize, PartialEq, Eq)]
pub struct RecoverWindow {
    pub window_ms: u64,
    pub policy: String,
}
