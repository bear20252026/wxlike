//! 薄入口：`users` 的实现已迁入 `users/core.rs`；
//! 本文件只声明子模块并再导出，保持入口路径与公开导出面不变。
mod core;

// #684 3B-2f：关系域迁入 server 后，好友目标解析需经 `BackendUsersRepo` 与
// `user_exists` 访问用户仓储，这两项提升为 crate 外可见（server 挂载复用）。
pub use core::{user_exists, BackendUsersRepo};

// 显式再导出 repo 层 domain 可见项（裸 glob 在 `-D warnings` 下会被判 unused）。
pub use core::find_id_by_phone;
pub(in crate::domain) use core::{
    confirm_totp_step, consume_totp_step, disable_totp_step, load_profile_ext,
    update_profile_ext, ProfileExtRow,
};
