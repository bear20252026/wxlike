//! 薄入口：群管理集成测试主体按职责放在 `groups_admin/suite.rs`
//! （历史上单文件 740 行，拆出后本入口只负责把测试模块挂到 cargo target）。
#[path = "groups_admin/suite.rs"]
mod suite;

// #652 子域 E：群管理并发/顺序负向测试（SQLite）。
#[path = "groups_admin/concurrency.rs"]
mod concurrency;
