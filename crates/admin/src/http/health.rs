//! 无鉴权存活面与安全响应头：`/`、`/health` 与 CSP 中间件。

use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;

use crate::offload::offload;
use crate::web;

use super::Shared;

#[derive(Serialize)]
struct Health {
    ok: bool,
    version: &'static str,
    uptime_ms: u128,
    /// 平台库的连接方式：`read_only` 或 `query_only`。
    db_open_mode: &'static str,
    missing_tables: Vec<String>,
    /// 有没有任何一个后台账号。一个都没有 = 写面不可用。
    accounts_present: bool,
    /// 这个进程会不会写平台库。恒为 false，写在这里是给监控一个锚点。
    writes_platform_db: bool,
}

pub(super) async fn health(State(app): State<Shared>) -> Response {
    // 缺表查询失败本身就是必须暴露的事实，不能当"没有缺表"。
    // 查库段进阻塞池（ADR-28）；健康面不抛错，失败折成可见文案。
    let probe = app.clone();
    let (missing, accounts_present) = offload(move || {
        let missing = match probe.read.missing_tables() {
            Ok(v) => v,
            Err(err) => vec![format!("<查询失败: {err}>")],
        };
        let accounts_present = probe.accounts.has_any_account().unwrap_or(false);
        Ok((missing, accounts_present))
    })
    .await
    .unwrap_or_else(|_| (vec!["<阻塞池任务异常结束>".to_string()], false));
    let body = Health {
        ok: missing.is_empty(),
        version: env!("CARGO_PKG_VERSION"),
        uptime_ms: app.uptime_ms(),
        db_open_mode: app.read.open_mode(),
        missing_tables: missing,
        accounts_present,
        writes_platform_db: false,
    };
    let status = if body.ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(body)).into_response()
}

pub(super) async fn page() -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        web::page(env!("CARGO_PKG_VERSION")),
    )
        .into_response()
}

/// M-10：后台页面的点击劫持与资源边界。
///
/// SPA 是内联脚本 + 内联样式（`web.rs` 的模板），所以 CSP 只能给
/// `script-src/style-src 'unsafe-inline'`；但 `default-src 'none'` +
/// `connect-src 'self'` 仍然把外部脚本、外连、表单目标全关掉，
/// `frame-ancestors 'none'` 让后台页面不能被打进任何 iframe。
/// `X-Frame-Options: DENY` 给不认 CSP 的老浏览器兜底；
/// `nosniff` 与 `no-referrer` 顺手把 MIME 嗅探和 Referer 泄露关掉。
pub(super) async fn security_headers(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static(
            "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; \
             img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; \
             frame-ancestors 'none'",
        ),
    );
    headers.insert(
        header::X_FRAME_OPTIONS,
        header::HeaderValue::from_static("DENY"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        header::HeaderValue::from_static("no-referrer"),
    );
    response
}
