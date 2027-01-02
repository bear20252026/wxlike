//! `Platform` 门面试点：先从 Account 的会话能力切出一个窄 trait。
//!
//! 这里不是“把 101 个 pub 方法一次搬进 8 个 trait”，那会把一个可评审的
//! 接口隔离动作变成大规模改签名。试点只做一条真实调用链：
//! `lookup_token` 是 HTTP/WS/媒体面共用的身份入口，`revoke_session` 是退出登录；
//! 两者都归 Account，但不需要调用方认识 `Platform` 的其余 100 多个方法。
//!
//! 约定：
//! - trait 方法必须对应一个真实跨 crate 调用点；没有调用点的“门面”不建。
//! - 实现只转调 `Platform` 的 `pub(crate)` 方法，不复制业务逻辑。
//! - 新方法先加到这里，再把 `Platform` 的同名方法收成 `pub(crate)`；调用方
//!   通过 `use wxlike_platform::AccountSessions` 拿到接口。
//!
//! 拆分说明：门面 trait 按业务域分在 `identity`、`security`、
//! `governance`、`commerce`、`social`、`messaging`、`realtime`、
//! `status` 等兄弟模块；每个 trait 与其 `impl Trait for Platform`
//! 同文件，方法签名、返回类型与错误类型逐字不变。`pub use` 保持
//! `crate::facade::<Trait>` 路径，`lib.rs` 的再导出清单无需改动。
//!
//! #683：原 `media` 门面模块（仅含视频转码引用 `MediaOps`）已内联到本文件；
//! 旧 platform 媒体上传/下载 REST 链（`/api/media`）整体删除，媒体能力收口到
//! `wxlike-media` feature crate。

use crate::error::Result;
use crate::Platform;

mod admin_ops;
mod admin_read;
mod governance;
mod identity;
mod messaging;
mod realtime;
mod security;
mod social;
mod status;

pub use admin_ops::AdminOpsDesk;
pub use admin_read::{
    AdminRead, AdminReadError, AuditFilter, AuditQuery, AuditRow, GroupRow, HeldRow, ListFilter,
    ListQuery, Paged, ReportFilter, ReportQuery, Stats, TicketRow, UserRow, AUDIT_SAMPLE_ROWS,
    COMMAND_ACTION_PREFIX, DEFAULT_PAGE, FILTER_MAX_CHARS, MAX_PAGE, REQUIRED_TABLES,
    TICKET_STATES,
};
pub use governance::{AdminAccess, AuditTrail, ModerationDesk, ReportDesk};
pub use identity::{
    AccountDevices, AccountRecovery, AccountSessions, AccountSessionsAsync, SessionDevice,
    SessionPair,
};
pub use messaging::{MailboxRead, MessagingPrefs};
pub use realtime::{CallInspector, LiveOps, RealtimeCalls};
pub use security::{AccountSecurity, ConversationAccess, GovernanceGate};
// #684 3B-2f：FriendRequests/GroupMembership/GroupModeration/SocialGraph/
// SocialRelations 已迁至 server `relations_mount::facade`；此处仅保留社区/频道门面。
pub use social::CommunityOps;
pub use status::StatusOps;

/// 媒体转码引用查询（MediaOps）。
///
/// #683：原 `facade/media.rs` 随旧 platform 媒体四文件一并删除；该 trait 是
/// 视频转码引用查询（与旧 `/api/media` 上传/下载链无关），内联保留在门面模块。
#[async_trait::async_trait]
pub trait MediaOps {
    async fn video_ref(&self, video_id: &str) -> Result<Option<crate::VideoRefView>>;
}

#[async_trait::async_trait]
impl MediaOps for Platform {
    async fn video_ref(&self, video_id: &str) -> Result<Option<crate::VideoRefView>> {
        Platform::video_ref(self, video_id).await
    }
}
