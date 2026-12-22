//! 移动端翻译 FFI 薄封装（Android UniFFI）。
//!
//! # 架构口径（第二轮：客户端直连混元）
//!
//! 本文件**不新写翻译逻辑**：所有请求都走 `wxlike_translation::DirectTranslationClient`
//! （默认 `local_direct`，进程内经 `HunyuanProvider` 直连腾讯混元 HTTPS）。
//! Kotlin 侧只拿到这个对象的同步方法与结果 DTO，**不接触匿名 token、不拼 HTTP**；
//! token 只存在于 Rust 内存，不落盘、不打日志。
//!
//! # 异步边界（重要）
//!
//! UniFFI 导出的是**同步阻塞**方法（与本 crate 既有 `WxlikeClient` 一致；翻译路径本身
//! 不经过 tokio runtime，crate 内的进程级共享 runtime 只服务 CoreHandle/outbox 与实时连接）。
//! 底层 `HunyuanProvider::translate_blocking` 是阻塞 IO，因此
//! **Kotlin 必须在 `Dispatchers.IO`（或后台线程）调用**，禁止在 Android 主线程调用，
//! 否则会阻塞 UI。Kotlin 薄封装见
//! `apps/mobile-android/app/src/main/java/com/wxlike/mobile/data/TranslationDirectClient.kt`。
//!
//! Windows 不走本文件：Tauri command 在 `ui/src-tauri/src/translate_local.rs` 用
//! `tauri::async_runtime::spawn_blocking` 调同一个 `DirectTranslationClient`。
//!
//! # 错误
//!
//! 统一返回 [`FfiTranslationError::Translation`]，带稳定 `code`（如
//! `TRANSLATION_NO_NETWORK` / `TRANSLATION_UPSTREAM_RATE_LIMITED`）与静态中文 `detail`，
//! Kotlin 据此区分加载/超时/取消/无网/429/503；不返回样例译文、不伪造成功。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_translation::{
    DirectClientConfig, DirectTranslateRequest, DirectTranslationClient, DirectTranslationError,
    TranslationMode, UreqTransport,
};

use super::panic_guard::{catch_or, catch_unwind_result};

/// FFI 翻译错误。`code` 为稳定机器码，`detail` 为可直接展示的静态中文文案。
/// 字段名不能用 `message`：uniffi 生成的 Kotlin 异常类会与 `Throwable.message` 冲突。
#[derive(Debug, Clone, thiserror::Error, uniffi::Error)]
pub enum FfiTranslationError {
    #[error("{code}: {detail}")]
    Translation { code: String, detail: String },
}

impl FfiTranslationError {
    pub fn code(&self) -> String {
        match self {
            Self::Translation { code, .. } => code.clone(),
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Translation { detail, .. } => detail.clone(),
        }
    }
}

impl From<DirectTranslationError> for FfiTranslationError {
    fn from(error: DirectTranslationError) -> Self {
        Self::Translation {
            code: error.code().to_string(),
            detail: error.user_message().to_string(),
        }
    }
}

/// 翻译结果 DTO（Kotlin 生成 data class）。
#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiTranslationResult {
    pub text: String,
    pub source_language: String,
    pub target_language: String,
    pub confidence: f32,
    pub provider: String,
    /// 实际链路：`local_direct` / `server_proxy`。
    pub mode: String,
}

/// consent 状态 DTO。
#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiConsentStatus {
    pub granted: bool,
    pub expires_at_ms: i64,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 移动端翻译客户端（UniFFI Object）。
///
/// 构造参数：
/// * `mode`：`local_direct`（默认）/ `server_proxy` / `off`；无法识别时回退默认。
/// * `server_url`：仅 `server_proxy` 模式需要，我方服务端基址（如 `https://api.example.com`）；
///   `local_direct` 传 `None`。
#[derive(uniffi::Object)]
pub struct FfiTranslationClient {
    inner: DirectTranslationClient<UreqTransport>,
}

#[uniffi::export]
impl FfiTranslationClient {
    #[uniffi::constructor]
    pub fn new(mode: String, server_url: Option<String>) -> Result<Arc<Self>, FfiTranslationError> {
        catch_unwind_result(
            || {
                let parsed = TranslationMode::parse(&mode).unwrap_or(TranslationMode::DEFAULT);
                let mut config = DirectClientConfig::default();
                if let Some(url) = server_url.filter(|u| !u.trim().is_empty()) {
                    config.server_url = Some(url);
                }
                let inner = DirectTranslationClient::with_config(parsed, config);
                Ok(Arc::new(Self { inner }))
            },
            |detail| FfiTranslationError::Translation {
                code: "TRANSLATION_PANIC".to_string(),
                detail,
            },
        )
    }

    /// 同步翻译（**必须在 Kotlin 后台线程调用**）。
    /// `source=None` 表示自动检测源语言；`target` 如 `zh` / `en` / `zh-TR`。
    pub fn translate(
        &self,
        text: String,
        source: Option<String>,
        target: String,
    ) -> Result<FfiTranslationResult, FfiTranslationError> {
        catch_unwind_result(
            || {
                let request = DirectTranslateRequest {
                    text,
                    source,
                    target,
                };
                let out = self.inner.translate_now(request)?;
                Ok(FfiTranslationResult {
                    text: out.text,
                    source_language: out.source_language,
                    target_language: out.target_language,
                    confidence: out.confidence,
                    provider: out.provider,
                    mode: out.mode.as_str().to_string(),
                })
            },
            |detail| FfiTranslationError::Translation {
                code: "TRANSLATION_PANIC".to_string(),
                detail,
            },
        )
    }

    /// 授予本地翻译 consent；返回到期时间戳（毫秒）。`ttl_ms=None` 用默认 10 分钟。
    pub fn grant_consent(&self, ttl_ms: Option<i64>) -> Result<i64, FfiTranslationError> {
        catch_unwind_result(
            || Ok(self.inner.grant_consent(now_ms(), ttl_ms)?),
            |detail| FfiTranslationError::Translation {
                code: "TRANSLATION_PANIC".to_string(),
                detail,
            },
        )
    }

    /// 撤回 consent（本地授权痕迹清除；译文从不持久化）。
    pub fn revoke_consent(&self) -> Result<(), FfiTranslationError> {
        catch_unwind_result(
            || Ok(self.inner.revoke_consent()?),
            |detail| FfiTranslationError::Translation {
                code: "TRANSLATION_PANIC".to_string(),
                detail,
            },
        )
    }

    /// 查询当前 consent 状态（不联网）。
    pub fn consent_status(&self) -> FfiConsentStatus {
        // 无 Result 方法：panic 时降级为"未授权"安全状态，绝不跨 FFI 展开。
        let fallback = FfiConsentStatus {
            granted: false,
            expires_at_ms: 0,
        };
        catch_or(
            || {
                let status = self.inner.consent_status(now_ms());
                FfiConsentStatus {
                    granted: status.granted,
                    expires_at_ms: status.expires_at_ms,
                }
            },
            fallback,
        )
    }

    /// 切换模式（显式、可读）。未知模式返回 `TRANSLATION_INVALID_ARGUMENT`。
    pub fn set_mode(&self, mode: String) -> Result<(), FfiTranslationError> {
        catch_unwind_result(
            || {
                let parsed = TranslationMode::parse(&mode).ok_or_else(|| {
                    FfiTranslationError::Translation {
                        code: "TRANSLATION_INVALID_ARGUMENT".to_string(),
                        detail: "未知翻译模式，仅支持 local_direct / server_proxy / off"
                            .to_string(),
                    }
                })?;
                self.inner.set_mode(parsed);
                Ok(())
            },
            |detail| FfiTranslationError::Translation {
                code: "TRANSLATION_PANIC".to_string(),
                detail,
            },
        )
    }

    pub fn mode(&self) -> String {
        // 无 Result 方法：panic 时降级为默认模式字符串（不返回空串以免壳侧误判）。
        catch_or(
            || self.inner.mode().as_str().to_string(),
            TranslationMode::DEFAULT.as_str().to_string(),
        )
    }

    /// 配置 `server_proxy` 模式的我方服务器地址（生产传输）。
    pub fn set_server_url(&self, url: String) -> Result<(), FfiTranslationError> {
        catch_unwind_result(
            || Ok(self.inner.set_server_url(url)?),
            |detail| FfiTranslationError::Translation {
                code: "TRANSLATION_PANIC".to_string(),
                detail,
            },
        )
    }

    /// 协作式取消：在阶段边界生效；进行中的阻塞 HTTP 由 60s 超时兜底。
    pub fn cancel(&self) {
        // 无 Result 方法：panic 也不得跨 FFI，降级为 no-op（超时兜底仍在）。
        catch_or(|| self.inner.cancel(), ());
    }

    pub fn reset_cancel(&self) {
        // 无 Result 方法：panic 也不得跨 FFI，降级为 no-op。
        catch_or(|| self.inner.reset_cancel(), ());
    }
}

/// 默认模式字符串（Kotlin 设置页初始值用）。
#[uniffi::export]
pub fn translation_default_mode() -> String {
    // 自由函数同样是 FFI 导出面：panic 时降级为默认模式常量，不跨 FFI 展开。
    catch_or(
        || TranslationMode::DEFAULT.as_str().to_string(),
        TranslationMode::DEFAULT.as_str().to_string(),
    )
}
