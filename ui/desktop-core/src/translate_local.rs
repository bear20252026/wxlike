//! 桌面端本地直连翻译的托管状态与 DTO（客户端直连腾讯混元）。
//!
//! # 架构口径
//!
//! * JS/webview **不碰混元 token、不拼 HTTP**；所有翻译都在 Rust 侧经
//!   [`wxlike_translation::DirectTranslationClient`]（默认 `local_direct`，进程内直连混元）。
//! * 本模块只保留**组合根托管状态** [`TranslationState`]、跨桥 DTO 与纯错误映射；
//!   业务逻辑（consent、本地限流、错误映射、模式路由、取消）全部在 `wxlike-translation`
//!   crate，禁止在这里另写一套 HTTP/翻译实现。
//! * 7 个原 Tauri raw IPC command 已收进 `core_dispatch` 的 `translate.local.*` action
//!   （见 `core_bridge/translate_local.inc`），本模块不再暴露 `#[tauri::command]`。
//!
//! # 错误契约
//!
//! 桥 handler 把内核 [`DirectTranslationError`] 包成 `BridgeError::Domain`，
//! 线协议 `error.code` 原样透传 `TRANSLATION_*`，不退化成 `INTERNAL`；
//! [`TranslateLocalErrorDto`] 保留为纯映射类型（含单测），不再是 command 返回类型。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use wxlike_translation::{
    DirectClientConfig, DirectErrorCode, DirectTranslationClient, DirectTranslationError,
    TranslationMode, UreqTransport,
};

/// 托管的翻译客户端状态（在 `lib.rs::register_managed_states` 恰好 manage 一次）。
pub struct TranslationState {
    pub client: Arc<DirectTranslationClient<UreqTransport>>,
}

impl TranslationState {
    /// 生产构造：模式读 `WXLIKE_TRANSLATION_MODE`（缺省 local_direct），
    /// `server_proxy` 模式可选读 `WXLIKE_TRANSLATION_SERVER_URL`。
    pub fn new() -> Self {
        let mode = TranslationMode::from_env();
        let mut config = DirectClientConfig::default();
        if let Ok(url) = std::env::var("WXLIKE_TRANSLATION_SERVER_URL") {
            if !url.trim().is_empty() {
                config.server_url = Some(url);
            }
        }
        Self::new_with(mode, config)
    }

    /// 测试/显式装配构造（离线，不发网络）。
    pub fn new_with(mode: TranslationMode, config: DirectClientConfig) -> Self {
        Self {
            client: Arc::new(DirectTranslationClient::with_config(mode, config)),
        }
    }
}

impl Default for TranslationState {
    fn default() -> Self {
        Self::new()
    }
}

/// 当前 Unix 毫秒时间戳（consent 过期判定用）；桥 handler 与本模块共用同一时钟口径。
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 翻译结果 DTO（camelCase 给 JS）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslateLocalResultDto {
    pub text: String,
    pub source_language: String,
    pub target_language: String,
    pub confidence: f32,
    pub provider: String,
    pub mode: String,
}

/// 翻译错误 DTO：`code` 稳定机器码，`message` 为可直接展示的静态中文文案。
/// 桥路径实际经 `BridgeError::Domain` 出信封；此 DTO 保留纯映射与单测覆盖。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslateLocalErrorDto {
    pub code: String,
    pub message: String,
}

impl From<DirectTranslationError> for TranslateLocalErrorDto {
    fn from(error: DirectTranslationError) -> Self {
        Self {
            code: error.code().to_string(),
            message: error.user_message().to_string(),
        }
    }
}

/// consent 状态 DTO。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsentStatusDto {
    pub granted: bool,
    pub expires_at_ms: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_constructs_offline_with_default_local_direct() {
        let state =
            TranslationState::new_with(TranslationMode::LocalDirect, DirectClientConfig::default());
        assert_eq!(state.client.mode(), TranslationMode::LocalDirect);
    }

    #[test]
    fn off_mode_state_reports_disabled() {
        let state = TranslationState::new_with(TranslationMode::Off, DirectClientConfig::default());
        assert_eq!(state.client.mode(), TranslationMode::Off);
    }

    #[test]
    fn error_dto_carries_stable_code_and_chinese_message() {
        let error = DirectTranslationError::new(DirectErrorCode::NoNetwork, "connect failed");
        let dto: TranslateLocalErrorDto = error.into();
        assert_eq!(dto.code, "TRANSLATION_NO_NETWORK");
        assert!(dto.message.contains("网络"));
        assert!(
            !dto.message.contains("connect failed"),
            "用户文案不得回显内部细节"
        );
    }

    #[test]
    fn mode_parse_unknown_is_invalid() {
        assert!(TranslationMode::parse("nope").is_none());
        assert_eq!(
            TranslationMode::parse("server"),
            Some(TranslationMode::ServerProxy)
        );
    }
}
