//! 本地 consent（前置授权）：状态快照、持久化端口与进程内默认实现。

use std::sync::{Arc, Mutex};

use serde::Serialize;

use super::error::{DirectErrorCode, DirectTranslationError};

/// consent 状态快照（不携带任何原文/译文/token）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ConsentStatus {
    pub granted: bool,
    /// 授权到期的 Unix 毫秒时间戳；未授权为 0。
    pub expires_at_ms: i64,
}

/// consent 持久化端口。默认实现 [`MemoryConsentStore`] 只在进程内存；
/// Android/Windows 可在 UI 层把“已同意”布尔存进各自设置存储，并在启动时
/// 调 [`LocalConsent::grant_at`] 重新授予（token 仍只在内存，consent 布尔可持久化）。
pub trait ConsentStore: Send + Sync {
    fn load_expires_at_ms(&self) -> Option<i64>;
    fn save_expires_at_ms(&self, expires_at_ms: i64) -> Result<(), DirectTranslationError>;
    fn clear(&self) -> Result<(), DirectTranslationError>;
}

/// 进程内 consent 存储（默认）。
#[derive(Default)]
pub struct MemoryConsentStore {
    expires_at_ms: Mutex<Option<i64>>,
}

impl ConsentStore for MemoryConsentStore {
    fn load_expires_at_ms(&self) -> Option<i64> {
        self.expires_at_ms.lock().ok().and_then(|g| *g)
    }
    fn save_expires_at_ms(&self, expires_at_ms: i64) -> Result<(), DirectTranslationError> {
        self.expires_at_ms
            .lock()
            .map(|mut g| *g = Some(expires_at_ms))
            .map_err(|_| DirectTranslationError::internal("consent store lock poisoned"))
    }
    fn clear(&self) -> Result<(), DirectTranslationError> {
        self.expires_at_ms
            .lock()
            .map(|mut g| *g = None)
            .map_err(|_| DirectTranslationError::internal("consent store lock poisoned"))
    }
}

/// 客户端本地 consent 闸门：授权有 TTL，到期需重新确认。
pub struct LocalConsent {
    store: Arc<dyn ConsentStore>,
    default_ttl_ms: i64,
}

impl LocalConsent {
    pub fn new(store: Arc<dyn ConsentStore>, default_ttl_ms: i64) -> Self {
        Self {
            store,
            default_ttl_ms: default_ttl_ms.max(1),
        }
    }

    /// 授予 consent，返回到期时间戳（毫秒）。`ttl_ms=None` 用默认 TTL。
    pub fn grant_at(
        &self,
        now_ms: i64,
        ttl_ms: Option<i64>,
    ) -> Result<i64, DirectTranslationError> {
        let ttl = ttl_ms.unwrap_or(self.default_ttl_ms).max(1);
        let expires_at_ms = now_ms.saturating_add(ttl);
        self.store.save_expires_at_ms(expires_at_ms)?;
        Ok(expires_at_ms)
    }

    /// 撤回 consent（同时清掉本地授权痕迹；译文从不持久化，无需额外删除）。
    pub fn revoke(&self) -> Result<(), DirectTranslationError> {
        self.store.clear()
    }

    pub fn status_at(&self, now_ms: i64) -> ConsentStatus {
        match self.store.load_expires_at_ms() {
            Some(expires_at_ms) if expires_at_ms > now_ms => ConsentStatus {
                granted: true,
                expires_at_ms,
            },
            Some(expires_at_ms) => ConsentStatus {
                granted: false,
                expires_at_ms,
            },
            None => ConsentStatus {
                granted: false,
                expires_at_ms: 0,
            },
        }
    }

    /// 翻译前闸门：未授权/已过期返回 [`DirectErrorCode::ConsentRequired`]，不发任何网络请求。
    pub fn check_at(&self, now_ms: i64) -> Result<(), DirectTranslationError> {
        if self.status_at(now_ms).granted {
            Ok(())
        } else {
            Err(DirectTranslationError::new(
                DirectErrorCode::ConsentRequired,
                "local translation consent required",
            ))
        }
    }
}
