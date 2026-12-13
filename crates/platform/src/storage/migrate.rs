//! 薄入口：`migrate` 的实现已迁入 `migrate/core.rs`。
//! 本文件只声明子模块；`run_all` 是 `SqliteStorage` 的方法，由 `storage.rs`
//! 以 `storage.run_all()` 直接调用，因此这里不再做 glob 再导出。
mod core;
