//! `identity_mount` 各子域共享的状态、常量与阻塞 DB / 平台门面辅助函数。
//!
//! 这些项只在本模块树内可见（`pub(super)`），不改变 `identity_mount::assemble`
//! 的公开路由装配与任何 HTTP 行为。

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::Response;
use serde_json::Value;
use wxlike_identity::qr_rate;
use wxlike_identity::sms_cooldown::{self, SMS_COOLDOWN_SWEEP_LIMIT, SMS_RESEND_COOLDOWN_MS};
use wxlike_identity::IdError;
use wxlike_platform::storage::sql_port::StorageSqlExec;
use wxlike_platform::storage::StorageConnection;
use wxlike_platform::PlatformState;

use crate::mount_common::err_response;

/// 身份域共享状态：平台会话校验 + 会话签发门面；短信重发冷却走共享表
/// （`wxlike_identity::sms_cooldown`，SQLite/PG 同一实现）。
#[derive(Clone)]
pub(super) struct IdentityState {
    pub(super) platform: PlatformState,
    /// 启动期集中加载的验证码哈希 pepper 原值（空串 = 未配置；见
    /// `wxlike_api::AppSecrets`）。延迟到短信 handler 才走 dev 兜底/非 dev panic，
    /// 保持与旧实现一致：未触碰短信路径的进程/测试不会在装配期崩溃。
    pub(super) pepper: Arc<String>,
}

/// 扫码建票默认有效期 120s；可用环境变量 `WXLIKE_QR_TTL_MS` 覆盖（正数生效）。
/// 限流阈值/窗口/清理参数在 `wxlike_identity::qr_rate`（共享库计数，多实例安全）。
pub(super) const QR_CREATE_DEFAULT_TTL_MS: i64 = 120_000;

/// 建票计数表后台低频清理：45s 一轮，每轮限量删除过期桶（≤100 行），
/// 避免 `identity_qr_create_counter` 随时间膨胀。多实例各自运行也安全：
/// DELETE 按 `expires_at` 条件幂等，且与建票路径的顺带清理同语义。
///
/// 持有 `Weak<Platform>` 而非强 `Arc`：一旦服务端/测试栈释放 `PlatformState`，
/// 后台循环会在下一轮立即退出，不泄漏 `Arc` 与后台任务（#564）。
pub(super) fn spawn_qr_counter_sweeper(platform: PlatformState) {
    let weak = Arc::downgrade(&platform);
    tokio::spawn(async move {
        let mut ticker =
            tokio::time::interval(Duration::from_secs(qr_rate::QR_CREATE_SWEEP_INTERVAL_SECS));
        // 跳过启动后的首次立即 tick，避免与启动迁移抢同一把库锁。
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let Some(p) = weak.upgrade() else {
                break;
            };
            let conn = p.db().acquire();
            let exec = StorageSqlExec(&conn);
            let _ = qr_rate::sweep_expired_with(
                &exec,
                now_ms(),
                qr_rate::QR_CREATE_SWEEP_LIMIT,
            )
            .await;
        }
    });
}

/// 身份挑战码哈希 pepper：优先环境变量。缺省时仅 `WXLIKE_DEV_INSECURE=1` 的
/// 本地开发允许内置固定兜底并打印告警；非 dev 缺省直接 panic（启动密钥闸
/// `AppSecrets::from_env` 已在启动时拦截，这里是防御性第二道，避免源码内固定
/// 常量流入生产）。pepper 只用于服务端哈希，绝不回传。
pub(super) fn identity_pepper(secret: &str) -> Vec<u8> {
    if !secret.is_empty() {
        return secret.as_bytes().to_vec();
    }
    // 本文件属于 wxlike_server lib（集成测试经 start_stack 启动），不能引用
    // binary main.rs 的 dev_insecure；这里直接读同一个 WXLIKE_DEV_INSECURE 开关。
    let dev_insecure = std::env::var("WXLIKE_DEV_INSECURE").as_deref() == Ok("1");
    if dev_insecure {
        tracing::warn!(
            "WXLIKE_IDENTITY_PEPPER 未配置：WXLIKE_DEV_INSECURE=1 下使用内置开发 pepper；生产必须显式注入（AppSecrets::from_env 会拒绝非 dev 缺省）"
        );
        return b"wxlike-dev-identity-pepper-change-me".to_vec();
    }
    panic!(
        "WXLIKE_IDENTITY_PEPPER 未配置：生产环境拒绝使用硬编码 pepper（AppSecrets::from_env 应已在启动时拦截）"
    );
}

pub(super) fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

/// 身份域 DB 段：经共享端口取 owned 连接，在 async 上下文直接把连接交给
/// [`StorageSqlExec`] 执行；SQLite 单条语句由端口收进阻塞池，PG 原生 await。
pub(super) async fn db_value<F, Fut>(platform: &PlatformState, f: F) -> Result<Value, Response>
where
    F: FnOnce(StorageConnection) -> Fut,
    Fut: std::future::Future<Output = Result<Value, Response>> + Send,
{
    let conn = platform.db().acquire();
    f(conn).await
}

/// 短信重发冷却判定：经共享端口取连接，在 async 上下文原子判定并记录。
/// SQLite 与 PG 走同一份实现（`wxlike_identity::sms_cooldown`）：窗口内返回
/// `Ok(false)`；放行 `Ok(true)`；DB 错误映射成 500（不回退内存表、不静默放行）。
pub(super) async fn sms_resend_allowed(
    platform: &PlatformState,
    key: String,
    now: i64,
) -> Result<bool, Response> {
    let conn = platform.db().acquire();
    let exec = StorageSqlExec(&conn);
    let allowed = sms_cooldown::check_and_record_with(
        &exec,
        &key,
        now,
        SMS_RESEND_COOLDOWN_MS,
    )
    .await
    .map_err(|e| id_error_response(&e))?;
    if allowed {
        let _ = sms_cooldown::sweep_expired_with(
            &exec,
            now,
            SMS_COOLDOWN_SWEEP_LIMIT,
        )
        .await;
    }
    Ok(allowed)
}

/// identity 域错误 → 稳定 HTTP 状态码 + 分类码。
pub(super) fn id_error_response(e: &IdError) -> Response {
    let (status, code) = match e {
        IdError::BadInput(_) => (StatusCode::BAD_REQUEST, "BAD_INPUT"),
        IdError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "LOGIN_CHALLENGE_INVALID"),
        IdError::Forbidden(_) => (StatusCode::FORBIDDEN, "FORBIDDEN"),
        IdError::NotFound(_) => (StatusCode::NOT_FOUND, "NOT_FOUND"),
        IdError::Conflict(_) => (StatusCode::CONFLICT, "CONFLICT"),
        IdError::Expired => (StatusCode::GONE, "EXPIRED"),
        IdError::RateLimited { .. } => (StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED"),
        IdError::Corrupt(_) | IdError::Db(_) | IdError::Storage(_) | IdError::Json(_) => {
            (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")
        }
    };
    err_response(status, code)
}

pub(super) fn require_str<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}

/// 契约 `default_cc`：`+` 后 1–3 位数字（`^\+[0-9]{1,3}$`）。
pub(super) fn valid_default_cc(cc: &str) -> bool {
    cc.starts_with('+')
        && (2..=4).contains(&cc.len())
        && cc[1..].chars().all(|c| c.is_ascii_digit())
}
