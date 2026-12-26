//! 通话 HTTP API 单一入口：多人房间与 1v1 会话都在 `/api/call/*` 这一族路由下。
//!
//! - [`room`]：多人房间 `/api/call/{conv}/*`（状态/开始/加入/静音/踢人/录音/信令/egress）；
//! - [`signaling`]：1v1 会话 `/api/call/invite`、`/api/call/session/{id}`、
//!   `/api/call/{id}/accept|decline|hangup`、`/api/call/ice`。
//!
//! 组合根只 merge 这一个 [`routes`]，不再分别挂两族 handler 路由器；路由 handler
//! 仍只做提取器/鉴权/错误映射，状态机分别在 `domain::call` 与 `domain::call_signaling`。

use crate::PlatformState;
use axum::Router;

mod room;
mod signaling;

/// 整套通话 HTTP 路由（`/api/call/*` 单一 API 族）。
pub fn routes() -> Router<PlatformState> {
    Router::new()
        .merge(room::routes())
        .merge(signaling::routes())
}
