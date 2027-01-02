//! 推送 token 注册与设备注册行读取。

use crate::domain::identity::repo::devices as devices_repo;
use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;

use super::types::DeviceReg;

impl Platform {
    /// Upserts the token for `(user, platform)`; returns whether it replaced
    /// an existing row.
    pub(crate) async fn register_device(&self, user_id: &str, reg: &DeviceReg) -> Result<bool> {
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
            )
            .await?
        };
        Ok(replaced.is_some())
    }

    /// All registered devices of a user (push dispatch reads this).
    pub(crate) async fn devices_of(&self, user_id: &str) -> Result<Vec<super::types::DeviceRow>> {
        let c = self.db().acquire();
        devices_repo::list(&c, user_id).await
    }
}
