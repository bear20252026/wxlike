//! WebSocket 网关路由与 hub 会话认证器（token 指纹只用于客户端对照，不回传 token 本身）。

use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use wxlike_net::HubHandle;
use wxlike_platform::{AccountSessionsAsync, PlatformState};

/// 把 platform 的 `sessions` 表包装成 hub 的认证器（issue #3 / A01）。
///
/// hub 不认识 session 表，也不该认识——`crates/net` 只定义
/// [`wxlike_net::HubAuthenticator`]，实现由装配层给。这里就是那一层：
/// `Hello { token }` 里的 token 走 `Platform::lookup_token`（它自己会删过期行），
/// 解析出 `user_id` 后才注册 peers、才 `drain` 离线队列。
pub(crate) struct SessionAuth {
    pub(crate) platform: PlatformState,
}

#[async_trait::async_trait]
impl wxlike_net::HubAuthenticator for SessionAuth {
    async fn authenticate(&self, token: &str) -> Option<wxlike_net::HubIdentity> {
        if token.is_empty() {
            return None;
        }
        match self.platform.clone().lookup_token_async(token).await {
            Ok(Some(user_id)) => Some(wxlike_net::HubIdentity {
                user_id,
                // 发给客户端的会话标识**不是 token 本身**：用它的指纹，
                // 客户端拿去做"这是我的哪个设备"的对照，泄露了也换不来凭据。
                session_id: session_fingerprint(token),
            }),
            Ok(None) => None,
            Err(err) => {
                // 库坏了不等于"凭据有效"，但也不能放行——两者都返回 None，
                // 区别只在日志里，运维能从 error 与 warn 分开看。
                tracing::error!(error = %err, "lookup_token failed during hub hello");
                None
            }
        }
    }

    async fn is_revoked(&self, token: &str) -> bool {
        // 会话被删（退出登录 / 远程下线）或过期 → 长连接也该断。
        // `lookup_token` 对过期行会顺手删掉，所以这里直接复用它的语义。
        // 查库失败一律按"已吊销"fail-closed（#654 HIGH ws）：旧实现 Err 分支返回
        // false（放行），DB 故障期间被踢/过期会话会残留长连接；现在心跳查库失败
        // 即断开，客户端在 DB 恢复后重连。
        revoked_decision(self.platform.clone().lookup_token_async(token).await)
    }
}

/// 吊销裁决纯函数：有效会话（Ok(Some)）→ 不吊销；不存在/过期（Ok(None)）或
/// 查库错误（Err）→ 吊销。抽成纯函数以便在无故障注入的内存库上单测 fail-closed。
fn revoked_decision<E>(lookup: Result<Option<String>, E>) -> bool {
    match lookup {
        Ok(Some(_)) => false,
        Ok(None) => true,
        Err(_) => true,
    }
}

/// WS 浏览器 Origin 白名单环境变量（逗号分隔的精确 Origin，如
/// `https://app.example.com,https://app2.example.com`）。未配置时任何带 `Origin`
/// 头的浏览器请求都被拒绝（fail-closed）；不带 `Origin` 的原生/服务端客户端放行，
/// 其身份仍由 Hello 帧 token 认证兜底。
const WS_ALLOWED_ORIGINS_ENV: &str = "WXLIKE_WS_ALLOWED_ORIGINS";

/// 解析 WS Origin 白名单；空白项忽略。
fn ws_allowed_origins() -> Vec<String> {
    crate::non_empty_env(WS_ALLOWED_ORIGINS_ENV)
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|origin| !origin.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Origin 校验：无 `Origin` 头（原生/非浏览器）放行；有则必须与白名单**精确**匹配
/// （不做前缀/子域宽松匹配，避免 `evil.example.com` 或 `app.example.com.evil.com` 绕过）。
fn origin_allowed(origin: Option<&str>, allowed: &[String]) -> bool {
    match origin {
        None => true,
        Some(origin) => allowed.iter().any(|allowed| allowed == origin),
    }
}

/// token 的短指纹（16 hex）。用既有的 `sha256_hex`，不再写第二份 hash。
fn session_fingerprint(token: &str) -> String {
    wxlike_core::msgmeta::sha256_hex(token.as_bytes())[..16].to_string()
}

/// P3 ADR-8: the WebSocket gateway. Upgraded sockets speak the SAME wire
/// protocol (bincode WireFrame, Hello first) as QUIC streams — one binary WS
/// message per frame — and enter the hub through the same serve path, so
/// multi-device fan-out, parking, dedup and receipts behave identically.
pub(crate) fn ws_routes(handle: HubHandle) -> Router {
    use axum::extract::ws::WebSocketUpgrade;
    use axum::extract::ConnectInfo;
    use std::net::SocketAddr;
    Router::new().route(
        "/ws",
        get(
            move |ConnectInfo(peer): ConnectInfo<SocketAddr>,
                  headers: HeaderMap,
                  upgrade: WebSocketUpgrade| async move {
                // 浏览器跨站 WebSocket 握手先过 Origin 白名单（#654 HIGH ws）；
                // 非法 Origin 在升级前直接 403，不进入 hub。
                let origin = headers
                    .get(header::ORIGIN)
                    .and_then(|value| value.to_str().ok());
                if !origin_allowed(origin, &ws_allowed_origins()) {
                    tracing::warn!(?origin, "ws handshake rejected by origin policy");
                    return (StatusCode::FORBIDDEN, "origin not allowed").into_response();
                }
                // AR-2/H-9 (audit round 4): one resource boundary for both
                // transports. The QUIC path caps frames at MAX_FRAME before
                // allocating; an unauthenticated WS peer used to be able to push
                // the axum default (64 MiB) per message.
                upgrade
                    .max_message_size(wxlike_net::framing::MAX_FRAME as usize)
                    .max_frame_size(wxlike_net::framing::MAX_FRAME as usize)
                    .on_upgrade(move |socket| async move {
                        let conn = wxlike_net::conn::ws::peer_conn(socket, peer.ip());
                        let _ = handle.attach_transport(conn).await;
                    })
                    .into_response()
            },
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn revoked_decision_fails_closed_on_db_error() {
        // 查到有效会话 → 不吊销。
        assert!(!revoked_decision::<&str>(Ok(Some("user-1".to_string()))));
        // 会话不存在/已过期 → 吊销。
        assert!(revoked_decision::<&str>(Ok(None)));
        // 查库错误 → fail-closed 吊销（旧实现 Err 分支返回 false 放行）。
        assert!(revoked_decision::<&str>(Err("database unavailable")));
    }

    #[tokio::test]
    async fn origin_policy_allows_absent_and_exact_whitelisted_only() {
        let allowed = vec!["https://app.example.com".to_string()];
        // 无 Origin（原生/服务端客户端）放行，身份仍由 Hello token 兜底。
        assert!(origin_allowed(None, &allowed));
        // 白名单精确匹配。
        assert!(origin_allowed(Some("https://app.example.com"), &allowed));
        // 子域/前缀伪造与未登记来源一律拒绝。
        assert!(!origin_allowed(Some("https://evil.example.com"), &allowed));
        assert!(!origin_allowed(
            Some("https://app.example.com.evil.com"),
            &allowed
        ));
        // 空白名单（未配置）：任何带 Origin 的浏览器请求 fail-closed 拒绝。
        assert!(!origin_allowed(Some("https://app.example.com"), &[]));
    }
}
