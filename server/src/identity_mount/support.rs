//! `identity_mount` 各子域共享的状态、常量与阻塞 DB / 平台门面辅助函数。
//!
//! 这些项只在本模块树内可见（`pub(super)`），不改变 `identity_mount::assemble`
//! 的公开路由装配与任何 HTTP 行为。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use axum::response::Response;
use serde_json::Value;
use wxlike_identity::qr_rate;
use wxlike_identity::sqlport::SqliteExec;
use wxlike_identity::IdError;
use wxlike_platform::PlatformState;

use crate::mount_common::err_response;

/// 身份域共享状态：平台会话校验 + 会话签发门面 + 重发限流表。
#[derive(Clone)]
pub(super) struct IdentityState {
    pub(super) platform: PlatformState,
    /// 短信重发进程内限流：键（手机号或 challenge_id）→ 上次发送毫秒时间戳。
    /// 单进程 server 足够；多实例部署时应由 G00 落到共享存储（见汇报缺口）。
    pub(super) resend_cooldown: Arc<Mutex<HashMap<String, i64>>>,
}

/// 重发冷却窗口：同手机号/挑战 60s 内只允许一次。
pub(super) const RESEND_COOLDOWN_MS: i64 = 60_000;
/// 扫码建票默认有效期 120s；可用环境变量 `WXLIKE_QR_TTL_MS` 覆盖（正数生效）。
/// 限流阈值/窗口/清理参数在 `wxlike_identity::qr_rate`（共享库计数，多实例安全）。
pub(super) const QR_CREATE_DEFAULT_TTL_MS: i64 = 120_000;

/// 建票计数表后台低频清理：45s 一轮，每轮限量删除过期桶（≤100 行），
/// 避免 `identity_qr_create_counter` 随时间膨胀。多实例各自运行也安全：
/// DELETE 按 `expires_at` 条件幂等，且与建票路径的顺带清理同语义。
pub(super) fn spawn_qr_counter_sweeper(platform: PlatformState) {
    tokio::spawn(async move {
        let mut ticker =
            tokio::time::interval(Duration::from_secs(qr_rate::QR_CREATE_SWEEP_INTERVAL_SECS));
        // 跳过启动后的首次立即 tick，避免与启动迁移抢同一把库锁。
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let p = platform.clone();
            let ran = tokio::task::spawn_blocking(move || {
                let Ok(conn) = p.db().lock() else {
                    return;
                };
                let exec = SqliteExec(&conn);
                let _ =
                    qr_rate::sweep_expired_with(&exec, now_ms(), qr_rate::QR_CREATE_SWEEP_LIMIT);
            })
            .await;
            if let Err(join_err) = ran {
                tracing::warn!(%join_err, "qr counter sweeper blocking task failed");
            }
        }
    });
}

/// 身份挑战码哈希 pepper：优先环境变量。缺省时仅 `WXLIKE_DEV_INSECURE=1` 的
/// 本地开发允许内置固定兜底并打印告警；非 dev 缺省直接 panic（`check_secrets`
/// 已在启动时拦截，这里是防御性第二道，避免源码内固定常量流入生产）。pepper 只
/// 用于服务端哈希，绝不回传。
pub(super) fn identity_pepper() -> Vec<u8> {
    if let Some(pepper) = crate::non_empty_env("WXLIKE_IDENTITY_PEPPER") {
        return pepper.into_bytes();
    }
    // 本文件属于 wxlike_server lib（集成测试经 start_stack 启动），不能引用
    // binary main.rs 的 dev_insecure；这里直接读同一个 WXLIKE_DEV_INSECURE 开关。
    let dev_insecure = std::env::var("WXLIKE_DEV_INSECURE").as_deref() == Ok("1");
    if dev_insecure {
        tracing::warn!(
            "WXLIKE_IDENTITY_PEPPER 未配置：WXLIKE_DEV_INSECURE=1 下使用内置开发 pepper；生产必须显式注入（check_secrets 会拒绝非 dev 缺省）"
        );
        return b"wxlike-dev-identity-pepper-change-me".to_vec();
    }
    panic!(
        "WXLIKE_IDENTITY_PEPPER 未配置：生产环境拒绝使用硬编码 pepper（check_secrets 应已在启动时拦截）"
    );
}

pub(super) fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

/// 阻塞池内执行的同步 DB 段：持连接锁跑 `f`，锁中毒映射成 500。
///
/// 必须是**同步 `fn`**：ADR-28 静态守卫只扫描 `async fn` 函数体的文本形状，
/// `db().lock()` 即使写在 `spawn_blocking` 闭包里也会被判违规；把锁下沉到同步
/// 辅助函数后，async 侧只负责 `spawn_blocking` 调度，与文件内其它阻塞段一致。
pub(super) fn db_value_blocking<F>(platform: &PlatformState, f: F) -> Result<Value, Response>
where
    F: FnOnce(&rusqlite::Connection) -> Result<Value, Response> + Send + 'static,
{
    let conn = match platform.db().lock() {
        Ok(c) => c,
        Err(_) => return Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")),
    };
    f(&conn)
}

/// 同步 DB 段进阻塞池；闭包返回 `Result<Value, Response>`，错误已映射成 HTTP 响应。
pub(super) async fn db_value<F>(platform: &PlatformState, f: F) -> Result<Value, Response>
where
    F: FnOnce(&rusqlite::Connection) -> Result<Value, Response> + Send + 'static,
{
    let p = platform.clone();
    let ran = tokio::task::spawn_blocking(move || db_value_blocking(&p, f)).await;
    match ran {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(r)) => Err(r),
        Err(_) => Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")),
    }
}

/// 同步平台门面调用（session pair 签发/旋转）进阻塞池（ADR-28）：
/// 门面内部走 rusqlite 与事务，async handler 不持连接锁跨 await。
pub(super) async fn platform_call<T, F>(
    platform: &PlatformState,
    f: F,
) -> Result<T, wxlike_platform::PlatformError>
where
    T: Send + 'static,
    F: FnOnce(&wxlike_platform::Platform) -> Result<T, wxlike_platform::PlatformError>
        + Send
        + 'static,
{
    let p = platform.clone();
    tokio::task::spawn_blocking(move || f(&p))
        .await
        .map_err(|join_err| {
            wxlike_platform::PlatformError::Internal(format!("platform blocking task: {join_err}"))
        })?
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
