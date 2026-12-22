//! 关系域 HTTP 路由（#684 3B-2f）：friends / groups / groups_admin / relations。
//!
//! 路由路径、请求/响应字段、鉴权与错误码语义与旧 `Platform::router` 中的
//! 对应 merge 保持一致；状态类型统一为 [`crate::relations_mount::RelationsState`]。

pub(crate) mod friends;
pub(crate) mod groups;
pub(crate) mod groups_admin;
pub(crate) mod relations;
