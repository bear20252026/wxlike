//! G09-03 设备枚举/选择的**真实抽象端口**。
//!
//! [`crate::device::DeviceRegistry`] 管的是选择/权限/拔出回退的状态机，但设备
//! 清单从哪来（系统麦克风/扬声器/摄像头/屏幕枚举）由 G10/G12 原生采集桥提供。
//! 本模块补上这层端口与缺省适配器：
//!
//! * [`DeviceEnumerator`]：枚举、选择、权限状态三个动作；
//! * [`NativeDeviceBridge`]：原生桥未挂载时**明确报错** [`DevicePortError::BridgeUnavailable`]，
//!   绝不返回空 `Vec` 把"桥没接"伪装成"系统没有设备"；
//! * [`require_devices`]：把"枚举成功但为空"翻译成 [`DevicePortError::NoDevices`]，
//!   让 UI 能显示"无可用麦克风：<原因>"而不是静默失败。
//!
//! 真实实现（cpal / 系统媒体 API / Tauri 插件）由 G10/G12 在桥侧注入，本 crate
//! 不绑定具体原生库。

use crate::device::{DeviceKind, MediaDevice};

/// 设备端口错误。`BridgeUnavailable` 与 `NoDevices` 必须区分：前者是"能力缺失"，
/// 后者是"能力在但当前没有该类设备"，UI 文案与处置不同。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DevicePortError {
    #[error("原生设备桥未挂载（G10/G12 采集桥未接入）：{0}")]
    BridgeUnavailable(String),
    #[error("没有可用的{kind}设备：{reason}")]
    NoDevices { kind: &'static str, reason: String },
    #[error("{kind}权限被拒绝：{reason}")]
    PermissionDenied { kind: &'static str, reason: String },
    #[error("设备 {0} 不可用或已拔出")]
    DeviceUnavailable(String),
    #[error("设备选择参数无效：{0}")]
    BadSelection(String),
}

/// 权限状态。`Unknown` 用于原生桥尚未上报时，不假装 Granted/Denied。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionState {
    Prompt,
    Granted,
    Denied,
    Unknown,
}

/// 设备枚举/选择端口。宿主（桌面桥/原生层）实现并注入。
pub trait DeviceEnumerator: Send + Sync {
    /// 枚举某类设备。桥未挂载时返回 `BridgeUnavailable`；桥在但无设备时返回 `Ok(vec![])`。
    fn enumerate(&self, kind: DeviceKind) -> Result<Vec<MediaDevice>, DevicePortError>;

    /// 选择指定设备；不存在/不可用/权限不足都必须明确报错，不静默切默认设备。
    fn select(&self, kind: DeviceKind, device_id: &str) -> Result<MediaDevice, DevicePortError>;

    /// 查询某类设备的采集权限状态。
    fn permission_state(&self, kind: DeviceKind) -> Result<PermissionState, DevicePortError>;
}

/// 缺省原生桥：G10/G12 未接入前，所有动作都返回 `BridgeUnavailable`。
#[derive(Debug, Default)]
pub struct NativeDeviceBridge;

impl DeviceEnumerator for NativeDeviceBridge {
    fn enumerate(&self, kind: DeviceKind) -> Result<Vec<MediaDevice>, DevicePortError> {
        Err(DevicePortError::BridgeUnavailable(format!(
            "{}枚举依赖 G10/G12 原生采集桥（cpal/系统媒体 API），当前桌面桥未挂载；\
             不能把空列表当作“无设备”上报",
            kind.label()
        )))
    }

    fn select(&self, kind: DeviceKind, device_id: &str) -> Result<MediaDevice, DevicePortError> {
        Err(DevicePortError::BridgeUnavailable(format!(
            "选择{}设备 {device_id} 依赖 G10/G12 原生采集桥，当前桌面桥未挂载",
            kind.label()
        )))
    }

    fn permission_state(&self, kind: DeviceKind) -> Result<PermissionState, DevicePortError> {
        Err(DevicePortError::BridgeUnavailable(format!(
            "{}权限状态依赖 G10/G12 原生采集桥，当前桌面桥未挂载",
            kind.label()
        )))
    }
}

/// 枚举并要求至少一台可用设备：`Ok(vec![])` 翻译成 `NoDevices`，
/// 桥错误原样透传。UI/桥侧用它把两种"拿不到设备"区分开。
pub fn require_devices(
    enumerator: &dyn DeviceEnumerator,
    kind: DeviceKind,
) -> Result<Vec<MediaDevice>, DevicePortError> {
    let devices = enumerator.enumerate(kind)?;
    if devices.is_empty() {
        return Err(DevicePortError::NoDevices {
            kind: kind.label(),
            reason: format!("系统未枚举到可用的{}（或全部不可用）", kind.label()),
        });
    }
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_bridge_is_honest_not_empty() {
        let bridge = NativeDeviceBridge;
        let err = bridge.enumerate(DeviceKind::Microphone).unwrap_err();
        assert!(matches!(err, DevicePortError::BridgeUnavailable(_)));
        assert!(bridge.select(DeviceKind::Camera, "x").is_err());
        assert!(bridge.permission_state(DeviceKind::Speaker).is_err());
    }

    #[test]
    fn empty_enumeration_becomes_no_devices() {
        struct EmptyBridge;
        impl DeviceEnumerator for EmptyBridge {
            fn enumerate(&self, _kind: DeviceKind) -> Result<Vec<MediaDevice>, DevicePortError> {
                Ok(Vec::new())
            }
            fn select(&self, _kind: DeviceKind, _id: &str) -> Result<MediaDevice, DevicePortError> {
                Err(DevicePortError::DeviceUnavailable("x".into()))
            }
            fn permission_state(
                &self,
                _kind: DeviceKind,
            ) -> Result<PermissionState, DevicePortError> {
                Ok(PermissionState::Granted)
            }
        }
        let err = require_devices(&EmptyBridge, DeviceKind::Microphone).unwrap_err();
        assert!(matches!(err, DevicePortError::NoDevices { .. }));
    }
}
