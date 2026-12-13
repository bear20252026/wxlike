//! 薄入口：`roles_permissions` 的实现已迁入 `roles_permissions/core.rs`；
//! 本文件只声明子模块并再导出，保持入口路径与公开导出面不变。
mod core;
pub use core::*;
