//! 客户端直连模式（`local_direct`）/ 服务端代理回退（`server_proxy`）/ 关闭（`off`）。
//!
//! # 架构口径（第二轮任务，优先级高于旧的服务端代理收尾）
//!
//! * **`local_direct`（默认）**：安装包内客户端在 App 进程内（Android 经 FFI/Rust、
//!   Windows 经 Tauri Rust command）直接 HTTPS 调用腾讯混元，**不经过 WxLike 服务器**。
//!   复用 [`crate::hunyuan::HunyuanProvider`] 这唯一一套翻译实现；FFI/JS/Kotlin 都不接触
//!   匿名 token——token 只存在于 Rust 内存（`HunyuanProvider` 的 `Arc<Mutex<Option<AuthCache>>>`），
//!   不落盘、不打日志、不进 crash 报告。
//! * **`server_proxy`（可选回退/企业模式）**：客户端改走我们自己的服务端
//!   `POST /api/v1/translation`（`server/src/ai_mount.rs` 保留，不删除）。服务端仍用同一个
//!   `HunyuanProvider` 调混元；此模式下客户端不持有混元 token。
//! * **`off`**：完全关闭翻译能力，调用返回 [`DirectErrorCode::Disabled`]，不发任何请求。
//!
//! # 直连的安全与诚实错误
//!
//! * 仅 HTTPS（混元基址是常量 `https://translate.hunyuan.tencent.com`，见
//!   [`crate::hunyuan::DEFAULT_BASE_URL`]）；`server_proxy` 的基址是我方服务器，允许本地
//!   开发用 http://localhost，但生产必须 https。
//! * 本地保留 **consent 前置**（[`LocalConsent`]）与**简单滑动窗口限流**
//!   （[`LocalRateLimiter`]，默认 30 次/分钟/进程），防止误触上游 429。
//! * 加载中/超时/取消/无网络/上游 503/429 都映射成可区分的 [`DirectErrorCode`]；
//!   **禁止样例译文兜底、禁止空串假成功、禁止把无网络降级成成功**。
//!
//! # 异步边界
//!
//! 本模块全部是**同步** API：`HunyuanProvider::translate_blocking` 直接在调用线程做阻塞 IO。
//! * Android UniFFI 导出同步方法，Kotlin 侧必须在 `Dispatchers.IO` 调用（见
//!   `apps/mobile-android/.../data/TranslationDirectClient.kt`），不阻塞 UI 主线程。
//! * Windows Tauri command 是 async，内部用 `tauri::async_runtime::spawn_blocking` 调本模块。
//! * 服务端 async 编排（`TranslationService`）经 `TranslationProvider::translate` 的
//!   `tokio::task::spawn_blocking` 调同一内核。

mod client;
mod config;
mod consent;
mod error;
mod mode;
mod proxy;
mod rate_limit;

pub use client::DirectTranslationClient;
pub use config::{DirectClientConfig, DirectTranslateRequest, DirectTranslation};
pub use consent::{ConsentStatus, ConsentStore, LocalConsent, MemoryConsentStore};
pub use error::{DirectErrorCode, DirectTranslationError};
pub use mode::TranslationMode;
pub use proxy::ServerProxyClient;
pub use rate_limit::LocalRateLimiter;

/// 校验服务端代理地址必须是 http(s)://host（生产建议 https）。
pub(crate) fn validate_server_url(url: &str) -> Result<(), DirectTranslationError> {
    let lower = url.trim().to_ascii_lowercase();
    if (lower.starts_with("https://") || lower.starts_with("http://"))
        && url.trim().len() > "https://".len()
    {
        return Ok(());
    }
    Err(DirectTranslationError::new(
        DirectErrorCode::InvalidArgument,
        "server url must be http(s)://host",
    ))
}

#[cfg(test)]
mod tests;
