//! 关系域原生 PostgreSQL 仓储（#684 3B-5）。
//!
//! 本模块是关系域面向 PG 的原生异步数据访问层：共享 server 主 tokio runtime，
//! 在 [`PgPool`] 上执行 `$1/$2` 原生异步查询；不 `block_on`、不持独立 runtime、
//! 不 `spawn_blocking`。SQL 谓词、方向、排序与 0 行语义与既有 SQLite 直连 /
//! 平台双后端路径逐字对齐。
//!
//! 端口抽象见 [`port`]（[`RelationsPgRepo`]），具体实现见 [`store`]
//! （[`PgRelationsRepo`]）。跨域编排（鉴权、风险闸门、资料富化、邮箱投影、
//! 审计事件、群缓存失效）由 server 关系挂载层经既有跨域端口完成，本模块不持有。

pub mod error;
pub mod port;
pub mod store;

pub use error::{PgRelError, PgRelResult};
pub use port::RelationsPgRepo;
pub use store::PgRelationsRepo;
