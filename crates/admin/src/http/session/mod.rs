//! 会话面：登录、登出、当前会话与 TOTP 绑定/确认/停用，以及平台 admin 会话 refresh / revoke。
//!
//! 由原 `http/session.rs` 按功能拆为目录模块；对外 handler 名称、路由与行为保持不变。

pub(super) mod login;
pub(super) mod profile;
pub(super) mod refresh;
pub(super) mod revoke;

pub(super) use login::login;
pub(super) use profile::{me, totp_confirm, totp_disable, totp_enroll};
pub(super) use refresh::refresh;
pub(super) use revoke::{logout, revoke};
