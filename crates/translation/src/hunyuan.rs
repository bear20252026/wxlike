//! 腾讯混元（Hy）文本翻译供应商 —— 软件内真实可用的翻译内核。
//!
//! 权威接口规格来自用户提供的独立脚本（匿名登录 → SSE/JSON 翻译）：
//!
//! 1. `POST {base}/api/login/anon`，body `{deviceId}`（uuid v4，进程内生成、
//!    只存内存、不落盘），返回 `{userId, token, maxAge}`。
//! 2. `POST {base}/api/v1/translate`，头 `X-Source: pc_plugin`、
//!    `X-ID: <userId>`、`X-Token: <token>`，body
//!    `{source_text, source_language, target_language, scene}`；
//!    返回 SSE（chat-completions 形状）或整段 JSON。
//!
//! 设计约束（与任务红线一致）：
//! * 供应商层**绝不**返回样例译文或“看起来成功”的空串；上游任何失败都映射成
//!   [`crate::ports::ProviderError`]，由编排层统一对外报 `DEPENDENCY_UNAVAILABLE`（503）。
//! * 原文、译文、token、userId 不写日志、不写磁盘；本模块的错误信息全部是
//!   静态分类文案，不回显正文或凭据。
//! * 测试不依赖外网：[`transport::HttpTransport`] 可注入 fake，生产实现
//!   [`transport::UreqTransport`] 只在真实装配时使用。
//!
//! 阶段二（FFI/UI）对接形状见 `artifacts/agent-reports/translate-report.md`。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use auth::AuthCache;

mod auth;
mod error;
mod lang;
mod provider;
mod sse;
mod transport;

pub use error::{HunyuanError, HunyuanFailure};
pub use lang::{normalize_language, LANG_ALIASES, SUPPORTED_LANGS};
pub use sse::{SseDecoder, SseOutcome};
pub use transport::{
    HttpResponse, HttpTransport, TransportError, TransportErrorKind, UreqTransport,
};

/// 混元翻译默认基址（脚本实测可用）。
pub const DEFAULT_BASE_URL: &str = "https://translate.hunyuan.tencent.com";
/// 凭据提前续期窗口：脚本为提前 60s。
pub(super) const TOKEN_REFRESH_LEAD_MS: i64 = 60_000;
/// 上游未返回 maxAge 时的保守内存缓存 TTL（避免每次翻译都匿名登录）。
pub(super) const DEFAULT_AUTH_TTL_MS: i64 = 3_600_000;
/// 单段字符上限（Unicode 字符计数，不是字节），与扩展/脚本一致。
pub const MAX_CHARS: usize = 10_000;
/// 上游场景码：auto 通用（本供应商不暴露 scene/style，固定走通用场景）。
pub(super) const SCENE_AUTO: &str = "web_auto";
/// 结果里的供应商标识（对外响应 `provider` 字段）。
pub const PROVIDER_ID: &str = "hunyuan";

/// 腾讯混元翻译供应商。
///
/// 泛型 `T` 为传输层：生产用 [`UreqTransport`]，测试注入 fake。构造时可注入
/// `base_url`、传输层、时钟与超时；deviceId 在进程内随机生成一次，仅存内存。
///
/// 克隆句柄共享同一份内存凭据缓存与登录锁（`Arc<Mutex<_>>`），因此 async 包装
/// 把 `self` 克隆进 `spawn_blocking` 闭包时，并发登录去重与 token 缓存不会丢。
#[derive(Clone)]
pub struct HunyuanProvider<T: HttpTransport = UreqTransport> {
    base_url: String,
    device_id: String,
    transport: T,
    auth: Arc<Mutex<Option<AuthCache>>>,
    /// 并发匿名登录去重：同一时刻只允许一个登录请求，其余等锁后读缓存。
    login_lock: Arc<Mutex<()>>,
    now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    timeout: Duration,
    max_chars: usize,
}

#[cfg(test)]
mod tests;
