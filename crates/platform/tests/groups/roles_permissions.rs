//! 测试子模块薄入口：`roles_permissions` 的用例在 `roles_permissions/core.rs`；
//! 本文件只声明子模块，由 `tests/groups/main.rs` 以 `mod roles_permissions;` 挂载，
//! 无需再导出（main.rs 不通过本路径引用其中的项）。
mod core;
