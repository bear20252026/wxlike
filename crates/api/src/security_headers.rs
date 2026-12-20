//! 全局安全响应头中间件（#680 PR-B）。
//!
//! 挂在 server 组合根 `build_app` 的所有 `.merge(...)` 之后（最外层），因此覆盖
//! 媒体/对象/视频/错误响应/静态页等**所有**响应：
//!
//! * `X-Content-Type-Options: nosniff`
//! * `X-Frame-Options: DENY`
//! * `Referrer-Policy: no-referrer`
//! * 基线 CSP（`default-src 'none'` 起，按静态资源/图片/媒体/字体/连接/框架/基址/表单收紧）。
//!
//! 关键取舍：CSP 用 [`HeaderMap::entry`] + `or_insert`，**不覆盖**路由已设置的更强
//! CSP（例如 media 下载响应的 `Content-Security-Policy: sandbox`）；其余三个头直接
//! `insert`（基线统一，不允许路由悄悄放宽）。

use axum::extract::Request;
use axum::http::header::{
    HeaderMap, HeaderValue, CONTENT_SECURITY_POLICY, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
    X_FRAME_OPTIONS,
};
use axum::middleware::Next;
use axum::response::Response;

/// 基线内容安全策略。
///
/// * `default-src 'none'`：默认拒绝一切资源加载；
/// * `script-src 'self'`：仅同源脚本（本服务不内联脚本）；
/// * `style-src 'self' 'unsafe-inline'`：静态页/后台模板有内联样式，保留；
/// * `img-src 'self' data: blob:`：图片允许同源 + data/blob（对象下载/预览）；
/// * `media-src 'self' blob:`：视频/音频走同源与 blob；
/// * `font-src 'self' data:`：字体同源 + data URI；
/// * `connect-src 'self'`：XHR/fetch/WS 仅同源；
/// * `frame-ancestors 'none'`：禁止被任意页面 iframe 嵌入（与 XFO:DENY 双保险）；
/// * `base-uri 'none'` / `form-action 'self'`：禁 base 劫持、表单仅提交同源。
pub const BASELINE_CSP: &str =
    "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
     img-src 'self' data: blob:; media-src 'self' blob:; font-src 'self' data:; \
     connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// 中间件入口：先放行到内层路由，再统一改写响应头。
pub async fn security_headers(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    apply_security_headers(response.headers_mut());
    response
}

/// 纯函数：把安全头写入响应头表。抽出来便于在不启动 HTTP 栈的情况下单测
/// （含"已有更强 CSP 不被覆盖"这一关键契约）。
pub(crate) fn apply_security_headers(headers: &mut HeaderMap) {
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    // 已有 CSP（如 media 的 `sandbox`）时保留，不覆盖；仅在缺失时补基线。
    headers
        .entry(CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(BASELINE_CSP));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_all_four_headers_with_baseline_csp() {
        let mut headers = HeaderMap::new();
        apply_security_headers(&mut headers);

        assert_eq!(
            headers
                .get(X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        assert_eq!(
            headers.get(X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
        assert_eq!(
            headers.get(REFERRER_POLICY).and_then(|v| v.to_str().ok()),
            Some("no-referrer")
        );
        let csp = headers
            .get(CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok())
            .expect("基线 CSP 必须存在");
        assert!(csp.contains("default-src 'none'"));
        assert!(csp.contains("frame-ancestors 'none'"));
        assert!(csp.contains("form-action 'self'"));
    }

    #[test]
    fn preserves_existing_stronger_csp() {
        let mut headers = HeaderMap::new();
        // media 对象下载响应自带的沙箱 CSP（比基线更强/更具体）。
        headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
        apply_security_headers(&mut headers);

        assert_eq!(
            headers
                .get(CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some("sandbox"),
            "已有更强 CSP 不得被基线覆盖"
        );
        // 其余三个头仍统一写入。
        assert_eq!(
            headers.get(X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
    }

    #[test]
    fn baseline_csp_is_valid_header_value() {
        // 不含非 ASCII / 控制字符，可直接作为 HeaderValue。
        HeaderValue::from_static(BASELINE_CSP);
        assert!(BASELINE_CSP.chars().all(|c| !c.is_control()));
    }
}
