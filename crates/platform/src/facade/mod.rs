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
//! 拆分说明：25 个门面 trait 按业务域分在 `identity`、`security`、
//! `governance`、`commerce`、`social`、`messaging`、`realtime`、
//! `media`、`status` 九个兄弟模块；每个 trait 与其 `impl Trait for Platform`
//! 同文件，方法签名、返回类型与错误类型逐字不变。`pub use` 保持
//! `crate::facade::<Trait>` 路径，`lib.rs` 的再导出清单无需改动。

mod commerce;
mod governance;
mod identity;
mod media;
mod messaging;
mod realtime;
mod security;
mod social;
mod status;

pub use commerce::WalletLedger;
pub use governance::{AdminAccess, AuditTrail, ModerationDesk, ReportDesk};
pub use identity::{AccountDevices, AccountRecovery, AccountSessions, SessionDevice, SessionPair};
pub use media::MediaOps;
pub use messaging::{MailboxRead, MessagingPrefs};
pub use realtime::{CallInspector, LiveOps, RealtimeCalls};
pub use security::{AccountSecurity, ConversationAccess, GovernanceGate};
pub use social::{
    CommunityOps, Favorites, FriendRequests, GroupMembership, GroupModeration, SocialGraph,
    SocialRelations,
};
pub use status::StatusOps;
