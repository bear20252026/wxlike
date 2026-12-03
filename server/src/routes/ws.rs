//! WebSocket 网关路由与 hub 会话认证器（token 指纹只用于客户端对照，不回传 token 本身）。

use axum::routing::get;
use axum::Router;
use wxlike_net::HubHandle;
use wxlike_platform::{AccountSessions, PlatformState};

/// 把 platform 的 `sessions` 表包装成 hub 的认证器（issue #3 / A01）。
///
/// hub 不认识 session 表，也不该认识——`crates/net` 只定义
/// [`wxlike_net::HubAuthenticator`]，实现由装配层给。这里就是那一层：
/// `Hello { token }` 里的 token 走 `Platform::lookup_token`（它自己会删过期行），
/// 解析出 `user_id` 后才注册 peers、才 `drain` 离线队列。
pub(crate) struct SessionAuth {
    pub(crate) platform: PlatformState,
}

impl wxlike_net::HubAuthenticator for SessionAuth {
    fn authenticate(&self, token: &str) -> Option<wxlike_net::HubIdentity> {
        if token.is_empty() {
            return None;
        }
        match self.platform.lookup_token(token) {
            Ok(Some(user_id)) => Some(wxlike_net::HubIdentity {
                user_id,
                // 发给客户端的会话标识**不是 token 本身**：用它的指纹，
                // 客户端拿去做"这是我的哪个设备"的对照，泄露了也换不来凭据。
                session_id: session_fingerprint(token),
            }),
            Ok(None) => None,
            Err(err) => {
                // 库坏了不等于"凭据无效"，但也不能放行——两者都返回 None，
                // 区别只在日志里，运维能从 error 与 warn 分开看。
                tracing::error!(error = %err, "lookup_token failed during hub hello");
                None
            }
        }
    }

    fn is_revoked(&self, token: &str) -> bool {
        // 会话被删（退出登录 / 远程下线）或过期 → 长连接也该断。
        // `lookup_token` 对过期行会顺手删掉，所以这里直接复用它的语义。
        // 查库失败按"没被吊销"处理：网络抖动不该把所有人踢下线，
        // 真正的过期会在下一次成功查询时生效。
        match self.platform.lookup_token(token) {
            Ok(Some(_)) => false,
            Ok(None) => true,
            Err(err) => {
                tracing::error!(error = %err, "lookup_token failed during hub heartbeat");
                false
            }
        }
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
            move |ConnectInfo(peer): ConnectInfo<SocketAddr>, upgrade: WebSocketUpgrade| async move {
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
            },
        ),
    )
}
