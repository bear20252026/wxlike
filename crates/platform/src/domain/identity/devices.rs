//! WP-06 device registry: which push token serves each platform a user runs.
//!
//! One row per `(user_id, platform)`: re-registering a platform replaces its
//! token (a fresh install must invalidate the old token — "多设备保留最新"),
//! while a phone and a tablet coexist and both get notified.
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 `crate::domain::identity::repo::devices`。
//!
//! P0 远程下线：`DELETE /api/devices/{device_id}` 走 `Platform::revoke_device`，
//! 复用登录会话域的 `revoke_device_sessions`（删 `sessions` 行 + 撤刷新令牌链），
//! 被下线设备的后续请求因查不到会话而 401/403。所有删除都带 `user_id` 作用域，
//! 下线别人的设备命中 0 行 → 404，不泄露设备是否存在。

mod register;
mod revoke;
mod types;
mod views;

pub use types::{DeviceReg, DeviceRow, DeviceView};
pub(crate) use views::device_views_from;
