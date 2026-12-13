//! Windows/桌面端翻译 Tauri command（第二轮：客户端直连腾讯混元）。
//!
//! # 架构口径
//!
//! * JS/webview **不碰混元 token、不拼 HTTP**；所有翻译都在 Rust 侧经
//!   [`wxlike_translation::DirectTranslationClient`]（默认 `local_direct`，进程内直连混元）。
//! * 本模块是**薄命令层**：业务逻辑（consent、本地限流、错误映射、模式路由、取消）全部在
//!   `wxlike-translation` crate，禁止在这里另写一套 HTTP/翻译实现。
//! * 异步边界：`translate_local` 是 `async fn`，内部用
//!   [`tauri::async_runtime::spawn_blocking`] 调同步内核 `translate_now`，阻塞 IO 跑在
//!   Tauri 线程池，不卡 webview 主线程；consent/模式/取消是纯内存操作，直接同步调用。
//!
//! # 错误契约
//!
//! 命令拒绝时返回 [`TranslateLocalErrorDto`]（序列化为 `{code,message}`），JS 侧
//! `invoke('translate_local', ...).catch(e => e.code)` 据此区分无网/超时/429/503/未授权等，
//! 不返回样例译文、不伪造成功。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::State;
use wxlike_translation::{
    DirectClientConfig, DirectTranslateRequest, DirectTranslationClient, DirectTranslationError,
    DirectErrorCode, TranslationMode, UreqTransport,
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

fn now_ms() -> i64 {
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

/// 翻译主命令（异步，阻塞内核跑 spawn_blocking）。
#[tauri::command]
pub async fn translate_local(
    state: State<'_, TranslationState>,
    text: String,
    source: Option<String>,
    target: String,
) -> Result<TranslateLocalResultDto, TranslateLocalErrorDto> {
    let client = state.client.clone();
    let request = DirectTranslateRequest { text, source, target };
    let joined = tauri::async_runtime::spawn_blocking(move || client.translate_now(request)).await;
    let outcome = joined.map_err(|_| TranslateLocalErrorDto {
        code: DirectErrorCode::Internal.code().to_string(),
        message: "翻译任务执行失败".to_string(),
    })?;
    match outcome {
        Ok(out) => Ok(TranslateLocalResultDto {
            text: out.text,
            source_language: out.source_language,
            target_language: out.target_language,
            confidence: out.confidence,
            provider: out.provider,
            mode: out.mode.as_str().to_string(),
        }),
        Err(error) => Err(error.into()),
    }
}

/// 查询 consent 状态（不联网）。
#[tauri::command]
pub fn translate_consent_status(state: State<'_, TranslationState>) -> ConsentStatusDto {
    let status = state.client.consent_status(now_ms());
    ConsentStatusDto {
        granted: status.granted,
        expires_at_ms: status.expires_at_ms,
    }
}

/// 授予 consent；返回到期时间戳（毫秒）。`ttl_ms=None` 用默认 10 分钟。
#[tauri::command]
pub fn translate_consent_grant(
    state: State<'_, TranslationState>,
    ttl_ms: Option<i64>,
) -> Result<i64, TranslateLocalErrorDto> {
    Ok(state.client.grant_consent(now_ms(), ttl_ms)?)
}

/// 撤回 consent。
#[tauri::command]
pub fn translate_consent_revoke(state: State<'_, TranslationState>) -> Result<(), TranslateLocalErrorDto> {
    Ok(state.client.revoke_consent()?)
}

/// 读取当前模式字符串。
#[tauri::command]
pub fn translate_get_mode(state: State<'_, TranslationState>) -> String {
    state.client.mode().as_str().to_string()
}

/// 切换模式（`local_direct` / `server_proxy` / `off`）；未知值返回 INVALID_ARGUMENT。
#[tauri::command]
pub fn translate_set_mode(
    state: State<'_, TranslationState>,
    mode: String,
) -> Result<(), TranslateLocalErrorDto> {
    let parsed = TranslationMode::parse(&mode).ok_or_else(|| TranslateLocalErrorDto {
        code: DirectErrorCode::InvalidArgument.code().to_string(),
        message: "未知翻译模式，仅支持 local_direct / server_proxy / off".to_string(),
    })?;
    state.client.set_mode(parsed);
    Ok(())
}

/// 协作式取消（阶段边界生效；进行中的阻塞 HTTP 由 60s 超时兜底）。
#[tauri::command]
pub fn translate_cancel(state: State<'_, TranslationState>) {
    state.client.cancel();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_constructs_offline_with_default_local_direct() {
        let state = TranslationState::new_with(
            TranslationMode::LocalDirect,
            DirectClientConfig::default(),
        );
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
        assert!(!dto.message.contains("connect failed"), "用户文案不得回显内部细节");
    }

    #[test]
    fn mode_parse_unknown_is_invalid() {
        assert!(TranslationMode::parse("nope").is_none());
        assert_eq!(TranslationMode::parse("server"), Some(TranslationMode::ServerProxy));
    }
}
