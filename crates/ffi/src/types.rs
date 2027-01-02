//! 薄入口：`types` 的实现已迁入 `types/core.rs`；
//! 本文件只声明子模块并再导出，保持入口路径与公开导出面不变。
mod core;
mod group;
pub use core::*;
pub use group::*;
