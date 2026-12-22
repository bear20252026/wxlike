//! 关系域服务层（#684 3B-2f）：从 `crates/platform/src/domain/{friends,groups,
//! groups_admin,groups_create,relations}` 整体迁入 server 挂载。
//!
//! 这些模块承载好友 / 群 / 群管理 / 陌生人与可见性的同步编排（事务、幂等、
//! 进程内群成员缓存、审计与系统事件），SQL 适配在 [`super::repo`]，规则一份
//! 来自 `wxlike-relations`。HTTP 处理器在 [`super::http`]，经
//! [`super::RelationsService`] 阻塞池调用本层。

pub(crate) mod friends;
pub(crate) mod groups;
pub(crate) mod groups_admin;
pub(crate) mod groups_create;
pub(crate) mod relations;
