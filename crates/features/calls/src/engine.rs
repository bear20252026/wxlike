//! G09-01 唯一 RTC 引擎可行性门禁的**桌面编排侧 adapter**。
//!
//! 服务端门禁在 `wxlike-rtc::compat`（`EngineGate`/`EngineDecision`）与
//! `wxlike-rtc::room::engine`（`MediaEngine`）；本模块面向桌面通话编排，定义
//! [`RtcEnginePort`] 与两个**诚实**的适配器：
//!
//! * [`LiveKitSidecarAdapter`]：唯一候选生产引擎（LiveKit sidecar）。sidecar 未部署/
//!   未配置/探测失败时，[`RtcEnginePort::status`] 如实返回 `available=false` 与原因，
//!   所有通话方法返回 [`EngineError::Unavailable`]/[`EngineError::NotImplemented`]，
//!   **绝不返回伪造的通话句柄或已接通状态**。
//! * [`ColdStandbyStr0mAdapter`]：ADR-25 下 str0m 仅为冷备，`online_rooms_supported=false`，
//!   任何在线通话方法都返回 [`EngineError::ColdStandby`]。
//!
//! 真正的 sidecar 进程拉起/HTTP 探活/SDK 媒体接线由 R1/G10 在桥侧与 `wxlike-rtc`
//! 完成；本 crate 不依赖具体 SDK，只定义端口与缺省实现，便于在引擎落地后替换。

use serde::{Deserialize, Serialize};

/// 引擎标识。与 `wxlike-rtc::compat::EngineKind` 的字符串口径保持一致。
pub const ENGINE_LIVEKIT: &str = "livekit";
pub const ENGINE_STROWM_COLD: &str = "str0m-cold-standby";

/// 引擎能力状态。UI 必须只依据 `available` 与 `reason` 渲染，不得自行假设可用。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatus {
    pub engine: String,
    pub available: bool,
    /// 不可用/未实现的真实原因（面向用户可展示，例如"LiveKit sidecar 未配置"）。
    pub reason: Option<String>,
    /// sidecar 端点（若已配置但不可达，也如实带回，便于排障）。
    pub sidecar_endpoint: Option<String>,
    /// 是否支持在线房间/通话媒体。冷备引擎恒为 false。
    pub online_rooms_supported: bool,
}

impl EngineStatus {
    pub fn unavailable(
        engine: impl Into<String>,
        reason: impl Into<String>,
        endpoint: Option<String>,
    ) -> Self {
        Self {
            engine: engine.into(),
            available: false,
            reason: Some(reason.into()),
            sidecar_endpoint: endpoint,
            online_rooms_supported: false,
        }
    }

    pub fn available(engine: impl Into<String>, endpoint: Option<String>) -> Self {
        Self {
            engine: engine.into(),
            available: true,
            reason: None,
            sidecar_endpoint: endpoint,
            online_rooms_supported: true,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EngineError {
    /// 引擎能力尚未实现（例如 sidecar 媒体面未接）。
    #[error("RTC 引擎能力未实现：{reason}")]
    NotImplemented { reason: String },
    /// 引擎当前不可用（sidecar 缺失/探活失败/凭据缺失）。
    #[error("RTC 引擎不可用：{reason}")]
    Unavailable { reason: String },
    /// 冷备引擎被要求承载在线通话（ADR-25 禁止）。
    #[error("ADR-25 冷备引擎不得承载在线通话：{0}")]
    ColdStandby(String),
    /// 引擎状态与请求不匹配（例如未开始就 accept）。
    #[error("RTC 引擎状态非法：{0}")]
    BadState(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Audio,
    Video,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub track_id: String,
    pub kind: MediaKind,
    pub enabled: bool,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartCallRequest {
    pub call_id: String,
    pub conv_id: String,
    pub callee: String,
    pub caller_device: String,
    pub video: bool,
}

/// 通话引擎句柄。`media_connected` 只有在真实媒体平面报告后才允许为 true；
/// 不可用适配器不会产生本结构（方法直接报错），从类型层面杜绝伪造接通。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineCallHandle {
    pub call_id: String,
    pub engine: String,
    pub media_connected: bool,
}

/// sidecar 探活端口。宿主可注入真实 HTTP/进程探活；缺省实现恒为"未部署"。
pub trait SidecarProbe: Send + Sync {
    fn probe(&self) -> SidecarProbeResult;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidecarProbeResult {
    pub reachable: bool,
    pub endpoint: Option<String>,
    pub detail: Option<String>,
}

/// 缺省探活：没有 sidecar 配置/进程，如实报告不可用（G09-01 evidence：LiveKit sidecar 未接）。
#[derive(Debug, Default)]
pub struct UnavailableSidecarProbe;

impl SidecarProbe for UnavailableSidecarProbe {
    fn probe(&self) -> SidecarProbeResult {
        SidecarProbeResult {
            reachable: false,
            endpoint: None,
            detail: Some(
                "LiveKit sidecar 未部署或未配置（G09-01 唯一 RTC 引擎可行性门禁未通过；\
                 桌面端未接入真实媒体引擎，不能发起/接通通话）"
                    .to_string(),
            ),
        }
    }
}

/// 桌面通话编排使用的 RTC 引擎端口。所有方法都是显式结果，不 panic、不伪造成功。
pub trait RtcEnginePort: Send + Sync {
    fn engine_name(&self) -> &'static str;
    fn status(&self) -> EngineStatus;
    fn start_call(&self, req: &StartCallRequest) -> Result<EngineCallHandle, EngineError>;
    fn accept(&self, call_id: &str, device: &str) -> Result<(), EngineError>;
    fn reject(&self, call_id: &str) -> Result<(), EngineError>;
    fn end(&self, call_id: &str) -> Result<(), EngineError>;
    fn set_muted(&self, call_id: &str, kind: MediaKind, muted: bool) -> Result<(), EngineError>;
    fn list_tracks(&self, call_id: &str) -> Result<Vec<TrackInfo>, EngineError>;
}

/// LiveKit sidecar 适配器。探活通过才允许后续方法；当前缺省探活恒不可用，
/// 因此所有通话方法都返回明确错误，等待 R1/G10 接入真实 sidecar 与媒体 SDK。
pub struct LiveKitSidecarAdapter {
    probe: Box<dyn SidecarProbe>,
}

impl LiveKitSidecarAdapter {
    pub fn new(probe: Box<dyn SidecarProbe>) -> Self {
        Self { probe }
    }

    fn unavailable(&self) -> EngineError {
        let p = self.probe.probe();
        EngineError::Unavailable {
            reason: p
                .detail
                .unwrap_or_else(|| "LiveKit sidecar 不可达".to_string()),
        }
    }
}

impl Default for LiveKitSidecarAdapter {
    fn default() -> Self {
        Self::new(Box::new(UnavailableSidecarProbe))
    }
}

impl RtcEnginePort for LiveKitSidecarAdapter {
    fn engine_name(&self) -> &'static str {
        ENGINE_LIVEKIT
    }

    fn status(&self) -> EngineStatus {
        let p = self.probe.probe();
        if p.reachable {
            EngineStatus::available(ENGINE_LIVEKIT, p.endpoint)
        } else {
            EngineStatus::unavailable(
                ENGINE_LIVEKIT,
                p.detail
                    .unwrap_or_else(|| "LiveKit sidecar 不可达".to_string()),
                p.endpoint,
            )
        }
    }

    fn start_call(&self, req: &StartCallRequest) -> Result<EngineCallHandle, EngineError> {
        if !self.probe.probe().reachable {
            return Err(self.unavailable());
        }
        // 探活通过但媒体/信令接线尚未在本 crate 实现：明确 NOT_IMPLEMENTED，
        // 不返回 media_connected=true 的假句柄。
        let _ = req;
        Err(EngineError::NotImplemented {
            reason:
                "LiveKit sidecar 已探活，但桌面端通话媒体/信令接线尚未实现（G09-01 待 R1/G10 接入）"
                    .into(),
        })
    }

    fn accept(&self, _call_id: &str, _device: &str) -> Result<(), EngineError> {
        if !self.probe.probe().reachable {
            return Err(self.unavailable());
        }
        Err(EngineError::NotImplemented {
            reason: "LiveKit accept 媒体接线尚未实现".into(),
        })
    }

    fn reject(&self, _call_id: &str) -> Result<(), EngineError> {
        if !self.probe.probe().reachable {
            return Err(self.unavailable());
        }
        Err(EngineError::NotImplemented {
            reason: "LiveKit reject 媒体接线尚未实现".into(),
        })
    }

    fn end(&self, _call_id: &str) -> Result<(), EngineError> {
        if !self.probe.probe().reachable {
            return Err(self.unavailable());
        }
        Err(EngineError::NotImplemented {
            reason: "LiveKit end 媒体接线尚未实现".into(),
        })
    }

    fn set_muted(&self, _call_id: &str, _kind: MediaKind, _muted: bool) -> Result<(), EngineError> {
        if !self.probe.probe().reachable {
            return Err(self.unavailable());
        }
        Err(EngineError::NotImplemented {
            reason: "LiveKit 静音/摄像头控制尚未接入本地媒体轨".into(),
        })
    }

    fn list_tracks(&self, _call_id: &str) -> Result<Vec<TrackInfo>, EngineError> {
        if !self.probe.probe().reachable {
            return Err(self.unavailable());
        }
        Err(EngineError::NotImplemented {
            reason: "LiveKit 本地轨道枚举尚未实现（G09-03 原生采集桥未挂载）".into(),
        })
    }
}

/// str0m 冷备适配器：ADR-25 明确 str0m 不得拥有在线房间，仅作冷备/离线演练。
/// 状态恒为不可用于在线通话，方法恒返回 [`EngineError::ColdStandby`]。
#[derive(Debug, Default)]
pub struct ColdStandbyStr0mAdapter;

impl RtcEnginePort for ColdStandbyStr0mAdapter {
    fn engine_name(&self) -> &'static str {
        ENGINE_STROWM_COLD
    }

    fn status(&self) -> EngineStatus {
        EngineStatus::unavailable(
            ENGINE_STROWM_COLD,
            "ADR-25：str0m 为冷备引擎，不得承载在线通话；在线通话唯一候选为 LiveKit sidecar（尚未接入）",
            None,
        )
    }

    fn start_call(&self, _req: &StartCallRequest) -> Result<EngineCallHandle, EngineError> {
        Err(EngineError::ColdStandby(
            "str0m 冷备引擎禁止发起在线通话（ADR-25）".into(),
        ))
    }

    fn accept(&self, _call_id: &str, _device: &str) -> Result<(), EngineError> {
        Err(EngineError::ColdStandby(
            "str0m 冷备引擎禁止接听在线通话".into(),
        ))
    }

    fn reject(&self, _call_id: &str) -> Result<(), EngineError> {
        Err(EngineError::ColdStandby(
            "str0m 冷备引擎不参与在线通话".into(),
        ))
    }

    fn end(&self, _call_id: &str) -> Result<(), EngineError> {
        Err(EngineError::ColdStandby(
            "str0m 冷备引擎不参与在线通话".into(),
        ))
    }

    fn set_muted(&self, _call_id: &str, _kind: MediaKind, _muted: bool) -> Result<(), EngineError> {
        Err(EngineError::ColdStandby(
            "str0m 冷备引擎不参与在线通话".into(),
        ))
    }

    fn list_tracks(&self, _call_id: &str) -> Result<Vec<TrackInfo>, EngineError> {
        Err(EngineError::ColdStandby(
            "str0m 冷备引擎不提供在线轨道".into(),
        ))
    }
}

/// 引擎选择结果：只在探活通过时给出可用引擎；否则返回不可用状态与原因，
/// 由 UI 如实展示，而不是静默回退到冷备引擎伪造通话。
pub fn select_engine(probe: &dyn SidecarProbe) -> EngineStatus {
    let p = probe.probe();
    if p.reachable {
        EngineStatus::available(ENGINE_LIVEKIT, p.endpoint)
    } else {
        EngineStatus::unavailable(
            ENGINE_LIVEKIT,
            p.detail
                .unwrap_or_else(|| "LiveKit sidecar 不可达".to_string()),
            p.endpoint,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_sidecar_never_returns_handle() {
        let engine = LiveKitSidecarAdapter::default();
        let status = engine.status();
        assert!(!status.available);
        assert!(status.reason.is_some());
        let req = StartCallRequest {
            call_id: "c1".into(),
            conv_id: "conv".into(),
            callee: "bob".into(),
            caller_device: "dev".into(),
            video: false,
        };
        assert!(matches!(
            engine.start_call(&req),
            Err(EngineError::Unavailable { .. })
        ));
        assert!(engine.list_tracks("c1").is_err());
    }

    #[test]
    fn cold_standby_refuses_online_calls() {
        let engine = ColdStandbyStr0mAdapter;
        assert!(!engine.status().online_rooms_supported);
        let req = StartCallRequest {
            call_id: "c1".into(),
            conv_id: "conv".into(),
            callee: "bob".into(),
            caller_device: "dev".into(),
            video: false,
        };
        assert!(matches!(
            engine.start_call(&req),
            Err(EngineError::ColdStandby(_))
        ));
    }
}
