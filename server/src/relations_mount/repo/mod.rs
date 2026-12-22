//! 关系域仓储适配层（#684 3B-2f）：从 `crates/platform/src/domain/repo/{friends,
//! groups,groups_admin,relations}` 迁入。
//!
//! 全部函数以 `&StorageConnection` 为入参，SQLite 与 PostgreSQL 走同一
//! `StorageSqlExec` / `StorageConnection` 双后端路径；规则与 SQL 语义不重写，
//! 仅做 `wxlike-relations` 域函数到具体连接的适配。

pub(crate) mod friends;
pub(crate) mod groups;
pub(crate) mod groups_admin;
pub(crate) mod relations;
