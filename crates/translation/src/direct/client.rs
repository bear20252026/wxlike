//! 客户端翻译门面：模式 + consent + 本地限流 + 直连/代理路由。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::hunyuan::{HttpTransport, HunyuanProvider, UreqTransport, MAX_CHARS};

use super::config::{DirectClientConfig, DirectTranslateRequest, DirectTranslation};
use super::consent::{ConsentStatus, LocalConsent, MemoryConsentStore};
use super::error::{DirectErrorCode, DirectTranslationError};
use super::mode::TranslationMode;
use super::proxy::ServerProxyClient;
use super::rate_limit::LocalRateLimiter;

/// 客户端翻译门面（`Send + Sync`，可放进 FFI 对象 / Tauri State）。
///
/// 直连与代理只是不同调用位置：`local_direct` 调 [`HunyuanProvider::translate_blocking`]
/// （同一套混元实现），`server_proxy` 调 [`ServerProxyClient`]。
pub struct DirectTranslationClient<T: HttpTransport = UreqTransport> {
    pub(crate) mode: Mutex<TranslationMode>,
    pub(crate) provider: HunyuanProvider<T>,
    pub(crate) consent: LocalConsent,
    pub(crate) limiter: LocalRateLimiter,
    pub(crate) server_url: Mutex<Option<String>>,
    pub(crate) proxy: Mutex<Option<ServerProxyClient<T>>>,
    pub(crate) cancel: Arc<AtomicBool>,
    #[allow(dead_code)]
    pub(crate) config: DirectClientConfig,
}

impl DirectTranslationClient<UreqTransport> {
    /// 生产构造：默认 `local_direct` + 生产 ureq 传输 + 默认配置。
    pub fn new(mode: TranslationMode) -> Self {
        Self::with_config(mode, DirectClientConfig::default())
    }

    /// 生产构造（可配 consent TTL/限流/超时/代理地址）。
    pub fn with_config(mode: TranslationMode, config: DirectClientConfig) -> Self {
        let provider =
            HunyuanProvider::new().with_timeout(Duration::from_millis(config.timeout_ms.max(1)));
        let consent = LocalConsent::new(
            Arc::new(MemoryConsentStore::default()),
            config.consent_ttl_ms,
        );
        let limiter = LocalRateLimiter::new(config.rate_per_minute, config.rate_window_ms);
        let proxy = config
            .server_url
            .as_ref()
            .map(|url| ServerProxyClient::new(url.clone(), UreqTransport));
        Self {
            mode: Mutex::new(mode),
            provider,
            consent,
            limiter,
            server_url: Mutex::new(config.server_url.clone()),
            proxy: Mutex::new(proxy),
            cancel: Arc::new(AtomicBool::new(false)),
            config,
        }
    }

    /// 配置我方服务端代理地址（`server_proxy` 模式使用）。生产传输。
    pub fn set_server_url(&self, url: String) -> Result<(), DirectTranslationError> {
        super::validate_server_url(&url)?;
        *self
            .server_url
            .lock()
            .map_err(|_| DirectTranslationError::internal("server url lock poisoned"))? =
            Some(url.clone());
        *self
            .proxy
            .lock()
            .map_err(|_| DirectTranslationError::internal("proxy lock poisoned"))? =
            Some(ServerProxyClient::new(url, UreqTransport));
        Ok(())
    }
}

impl<T: HttpTransport> DirectTranslationClient<T> {
    /// 测试/注入构造：指定传输（离线 fake）与配置。
    pub fn with_transport(mode: TranslationMode, transport: T, config: DirectClientConfig) -> Self {
        let provider = HunyuanProvider::with_transport(transport)
            .with_timeout(Duration::from_millis(config.timeout_ms.max(1)));
        let consent = LocalConsent::new(
            Arc::new(MemoryConsentStore::default()),
            config.consent_ttl_ms,
        );
        let limiter = LocalRateLimiter::new(config.rate_per_minute, config.rate_window_ms);
        Self {
            mode: Mutex::new(mode),
            provider,
            consent,
            limiter,
            server_url: Mutex::new(config.server_url.clone()),
            proxy: Mutex::new(None),
            cancel: Arc::new(AtomicBool::new(false)),
            config,
        }
    }

    /// 注入服务端代理客户端（离线测试 `server_proxy` 模式）。
    pub fn set_server_proxy(&self, proxy: ServerProxyClient<T>) {
        if let Ok(mut guard) = self.proxy.lock() {
            *guard = Some(proxy);
        }
    }

    pub fn mode(&self) -> TranslationMode {
        self.mode.lock().map(|g| *g).unwrap_or_default()
    }

    /// 切换模式（显式、可读）。切到 `server_proxy` 但未配置地址时，翻译会诚实报
    /// [`DirectErrorCode::ServerProxyUnconfigured`]，不会静默回退直连或假成功。
    pub fn set_mode(&self, mode: TranslationMode) {
        if let Ok(mut guard) = self.mode.lock() {
            *guard = mode;
        }
    }

    pub fn server_url(&self) -> Option<String> {
        self.server_url.lock().ok().and_then(|g| g.clone())
    }

    pub fn grant_consent(
        &self,
        now_ms: i64,
        ttl_ms: Option<i64>,
    ) -> Result<i64, DirectTranslationError> {
        self.consent.grant_at(now_ms, ttl_ms)
    }

    pub fn revoke_consent(&self) -> Result<(), DirectTranslationError> {
        self.consent.revoke()
    }

    pub fn consent_status(&self, now_ms: i64) -> ConsentStatus {
        self.consent.status_at(now_ms)
    }

    /// 协作式取消：在阶段边界（发请求前、直连返回后）生效；进行中的阻塞 HTTP 由超时兜底。
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn reset_cancel(&self) {
        self.cancel.store(false, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// 用系统时钟的便捷入口（FFI/Tauri 生产调用）。
    pub fn translate_now(
        &self,
        request: DirectTranslateRequest,
    ) -> Result<DirectTranslation, DirectTranslationError> {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        self.translate(request, now_ms)
    }

    /// 翻译主入口（同步）。`now_ms` 注入便于离线测试。
    pub fn translate(
        &self,
        request: DirectTranslateRequest,
        now_ms: i64,
    ) -> Result<DirectTranslation, DirectTranslationError> {
        let mode = self.mode();
        if mode == TranslationMode::Off {
            return Err(DirectTranslationError::new(
                DirectErrorCode::Disabled,
                "translation mode is off",
            ));
        }

        // 1) 入参校验（不发请求）。
        if request.text.trim().is_empty() {
            return Err(DirectTranslationError::new(
                DirectErrorCode::InvalidArgument,
                "empty translation text",
            ));
        }
        if request.text.chars().count() > MAX_CHARS {
            return Err(DirectTranslationError::new(
                DirectErrorCode::InvalidArgument,
                "text exceeds 10000 characters",
            ));
        }
        if request.target.trim().is_empty() {
            return Err(DirectTranslationError::new(
                DirectErrorCode::InvalidArgument,
                "missing target language",
            ));
        }

        // 2) 本地 consent 前置（先于任何网络）。
        self.consent.check_at(now_ms)?;

        // 3) 本地简单限流（防误触上游 429）。
        self.limiter.check_at(now_ms)?;

        // 4) 取消检查（发请求前）。
        if self.cancel.load(Ordering::SeqCst) {
            return Err(DirectTranslationError::new(
                DirectErrorCode::Cancelled,
                "translation cancelled before request",
            ));
        }

        match mode {
            TranslationMode::LocalDirect => {
                let translation = self
                    .provider
                    .translate_blocking(&request.text, request.source.as_deref(), &request.target)
                    .map_err(DirectTranslationError::from)?;
                // 阻塞调用返回后若已被取消，不把结果当成功返回。
                if self.cancel.load(Ordering::SeqCst) {
                    return Err(DirectTranslationError::new(
                        DirectErrorCode::Cancelled,
                        "translation cancelled after request",
                    ));
                }
                Ok(DirectTranslation {
                    text: translation.text,
                    source_language: translation.source_language,
                    target_language: translation.target_language,
                    confidence: translation.confidence,
                    provider: translation.provider,
                    mode: TranslationMode::LocalDirect,
                })
            }
            TranslationMode::ServerProxy => {
                let proxy = self
                    .proxy
                    .lock()
                    .map_err(|_| DirectTranslationError::internal("proxy lock poisoned"))?;
                let proxy = proxy.as_ref().ok_or_else(|| {
                    DirectTranslationError::new(
                        DirectErrorCode::ServerProxyUnconfigured,
                        "server_proxy mode requires WXLIKE_TRANSLATION_SERVER_URL",
                    )
                })?;
                proxy.translate(&request)
            }
            TranslationMode::Off => unreachable!("off handled above"),
        }
    }
}
