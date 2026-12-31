//! 远程下线一台设备（登录会话 / sid 兜底 / 推送占位 id 三条路径）。

use crate::domain::identity::repo::devices as devices_repo;
use crate::error::{PlatformError, Result};
use crate::Platform;

impl Platform {
    /// 远程下线一台设备。返回受影响行数（0 = 该用户名下无此设备，handler 回 404）。
    ///
    /// 顺序：
    /// 1. 按 `device_id` 撤销登录会话（删 sessions + 撤刷新令牌链）——这是让
    ///    后续请求 401/403 的关键；
    /// 2. 兼容按 `sid` 下线（与 `POST /api/sessions/{sid}/revoke` 同口径）；
    /// 3. `push:{platform}` 占位 id：清理该平台的推送注册行。
    ///
    /// 全程 `user_id` 作用域，**没有 admin bypass**；下线别人的设备命中 0 行。
    pub(crate) async fn revoke_device(&self, user_id: &str, device_id: &str) -> Result<usize> {
        let id = device_id.trim();
        if id.is_empty() || id.len() > 64 {
            return Err(PlatformError::BadInput("device_id malformed"));
        }

        // 1) 登录会话设备。
        let n = self.revoke_device_sessions(user_id, id).await?;
        if n > 0 {
            return Ok(n);
        }

        // 2) sid 兜底（sid 长度上限 32，超长不尝试，避免把畸形串当 sid）。
        if id.len() <= 32 && self.revoke_session_by_sid(user_id, id).await? {
            self.revoke_refresh_of_sid(id).await?;
            return Ok(1);
        }

        // 3) 推送注册占位 id。
        if let Some(platform) = id.strip_prefix("push:") {
            if !platform.is_empty() {
                let c = self.db().acquire();
                return devices_repo::delete(&c, user_id, platform).await;
            }
        }

        Ok(0)
    }
}
