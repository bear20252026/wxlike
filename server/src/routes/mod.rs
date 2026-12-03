//! HTTP 路由分组：WS 网关、在线状态、开发/运维辅助（TURN 凭据、演示水龙头）。

mod dev;
mod presence;
mod ws;

pub(crate) use dev::{dev_routes, turn_routes};
pub(crate) use presence::presence_routes;
pub(crate) use ws::{ws_routes, SessionAuth};
