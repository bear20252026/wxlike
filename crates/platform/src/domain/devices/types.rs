//! 设备注册行与对外安全视图（视图不含推送 token 明文）。

use serde::Serialize;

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

#[derive(serde::Deserialize)]
pub struct DeviceReg {
    /// e.g. "android" | "ios" | "desktop"
    pub platform: String,
    pub device_token: String,
}
