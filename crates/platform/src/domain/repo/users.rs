//! 薄入口：`users` 的实现已迁入 `users/core.rs`；
//! 本文件只声明子模块并再导出，保持入口路径与公开导出面不变。
mod core;

// 显式再导出 repo 层 domain 可见项（裸 glob 在 `-D warnings` 下会被判 unused）。
pub(in crate::domain) use core::{
    BackendUsersRepo, ProfileExtRow, confirm_totp_step, consume_totp_step, disable_totp_step,
    find_id_by_phone, load_profile_ext, update_profile_ext, user_exists,
};
