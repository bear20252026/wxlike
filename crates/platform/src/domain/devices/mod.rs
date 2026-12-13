//! WP-06 device registry: which push token serves each platform a user runs.
//!
//! One row per `(user_id, platform)`: re-registering a platform replaces its
//! token (a fresh install must invalidate the old token — "多设备保留最新"),
//! while a phone and a tablet coexist and both get notified.
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::devices`]。
//!
//! P0 远程下线：`DELETE /api/devices/{device_id}` 走 [`Platform::revoke_device`]，
//! 复用登录会话域的 `revoke_device_sessions`（删 `sessions` 行 + 撤刷新令牌链），
//! 被下线设备的后续请求因查不到会话而 401/403。所有删除都带 `user_id` 作用域，
//! 下线别人的设备命中 0 行 → 404，不泄露设备是否存在。

use serde::Serialize;

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;

use super::repo::devices as devices_repo;

/// 推送注册行（内部/推送投递用，**含明文 token**，不得直接进 HTTP 响应）。
#[derive(serde::Serialize, PartialEq, Debug)]
pub struct DeviceRow {
    pub platform: String,
    pub device_token: String,
    pub last_seen: i64,
}

/// 对外的安全设备视图：不含推送 token 明文。
#[derive(Debug, Clone, Serialize)]
pub struct DeviceView {
    /// 设备稳定标识：登录会话用客户端生成的 `device_id`；仅有推送注册、
    /// 无存活会话时用 `push:{platform}` 占位，DELETE 可据此清理推送行。
    pub device_id: String,
    /// 平台/设备名（如 `android` / `Android 14`）。
    pub platform: String,
    pub last_seen: i64,
    /// 是否登记了推送 token（best-effort：推送表按 `(user,platform)` 存，
    /// 与登录会话的关联靠设备名包含平台名匹配）。
    pub push_enabled: bool,
    /// 是否为当前请求所用会话。
    pub current: bool,
}

impl Platform {
    /// Upserts the token for `(user, platform)`; returns whether it replaced
    /// an existing row.
    pub(crate) fn register_device(&self, user_id: &str, reg: &DeviceReg) -> Result<bool> {
        let platform = validate::device_platform(&reg.platform)?;
        if reg.device_token.is_empty() || reg.device_token.len() > 512 {
            return Err(PlatformError::BadInput("device token malformed"));
        }
        let replaced = {
            let c = self.db().acquire();
            devices_repo::register(
                &c,
                user_id,
                platform,
                &reg.device_token,
                wxlike_core::types::now_ms() as i64,
            )?
        };
        Ok(replaced.is_some())
    }

    /// All registered devices of a user (push dispatch reads this).
    pub(crate) fn devices_of(&self, user_id: &str) -> Result<Vec<DeviceRow>> {
        let c = self.db().acquire();
        devices_repo::list(&c, user_id)
    }

    /// 对外设备列表：聚合存活登录会话与推送注册，**脱敏**（不含 token）。
    pub(crate) fn device_views(
        &self,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<DeviceView>> {
        let sessions = self.sessions_of(user_id, current_token)?;
        let push = self.devices_of(user_id)?;

        let mut views = Vec::new();
        let mut matched_push = std::collections::HashSet::new();

        // 1) 存活登录会话（真正能发起请求的设备）。
        for s in &sessions {
            if s.device_id.trim().is_empty() {
                // 老会话（注册时未带 device_id）没有稳定设备标识，仍可通过
                // /api/sessions/{sid}/revoke 按 sid 下线，这里不混入设备列表。
                continue;
            }
            let name = s.device_name.to_lowercase();
            let mut push_enabled = false;
            for d in &push {
                let p = d.platform.to_lowercase();
                if !p.is_empty() && !name.is_empty() && name.contains(&p) {
                    push_enabled = true;
                    matched_push.insert(d.platform.clone());
                    break;
                }
            }
            views.push(DeviceView {
                device_id: s.device_id.clone(),
                platform: if s.device_name.trim().is_empty() {
                    "unknown".to_string()
                } else {
                    s.device_name.clone()
                },
                last_seen: s.last_seen,
                push_enabled,
                current: s.current,
            });
        }

        // 2) 仅有推送注册、没有存活会话的设备（如 token 先于登录注册）。
        for d in &push {
            if matched_push.contains(&d.platform) {
                continue;
            }
            views.push(DeviceView {
                device_id: format!("push:{}", d.platform),
                platform: d.platform.clone(),
                last_seen: d.last_seen,
                push_enabled: true,
                current: false,
            });
        }

        views.sort_by_key(|a| std::cmp::Reverse(a.last_seen));
        Ok(views)
    }

    /// 远程下线一台设备。返回受影响行数（0 = 该用户名下无此设备，handler 回 404）。
    ///
    /// 顺序：
    /// 1. 按 `device_id` 撤销登录会话（删 sessions + 撤刷新令牌链）——这是让
    ///    后续请求 401/403 的关键；
    /// 2. 兼容按 `sid` 下线（与 `POST /api/sessions/{sid}/revoke` 同口径）；
    /// 3. `push:{platform}` 占位 id：清理该平台的推送注册行。
    ///
    /// 全程 `user_id` 作用域，**没有 admin bypass**；下线别人的设备命中 0 行。
    pub(crate) fn revoke_device(&self, user_id: &str, device_id: &str) -> Result<usize> {
        let id = device_id.trim();
        if id.is_empty() || id.len() > 64 {
            return Err(PlatformError::BadInput("device_id malformed"));
        }

        // 1) 登录会话设备。
        let n = self.revoke_device_sessions(user_id, id)?;
        if n > 0 {
            return Ok(n);
        }

        // 2) sid 兜底（sid 长度上限 32，超长不尝试，避免把畸形串当 sid）。
        if id.len() <= 32 && self.revoke_session_by_sid(user_id, id)? {
            self.revoke_refresh_of_sid(id)?;
            return Ok(1);
        }

        // 3) 推送注册占位 id。
        if let Some(platform) = id.strip_prefix("push:") {
            if !platform.is_empty() {
                let c = self.db().acquire();
                return devices_repo::delete(&c, user_id, platform);
            }
        }

        Ok(0)
    }
}

#[derive(serde::Deserialize)]
pub struct DeviceReg {
    /// e.g. "android" | "ios" | "desktop"
    pub platform: String,
    pub device_token: String,
}
