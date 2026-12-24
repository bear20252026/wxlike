//! identity 仓储层（#684 3B-2 收口）。
//!
//! 从 `domain/repo/{devices,keys,recovery}.rs` 迁入；函数可见性保持
//! `pub(in crate::domain)`，仅 `identity` 域内可访问。旧 `repo/qr_login.rs`
//! 随 `/api/qr/tickets` secret 流一并删除；新 PKCE 扫码登录由
//! `wxlike_identity::qr_login` 与 server `identity_mount/qr.rs` 承载。

pub(super) mod devices;
pub(super) mod keys;
pub(super) mod recovery;
