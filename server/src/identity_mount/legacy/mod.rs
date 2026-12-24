//! #684 Stage 3B-2：从 `Platform::router` 迁入 `identity_mount` 的旧 identity HTTP 面。
//!
//! 覆盖 `/api/devices`（注册 / 列表 / 下线）、`/api/keys`（publish / own / claim）、
//! `/api/captcha`、`/api/recovery/code`、`/api/recovery/reset`。鉴权仍只认平台会话
//! （`actor_or_response`），错误经 `platform_call_api` 走 `ApiError` 稳定码；同步
//! DB / 平台门面段全部进 `spawn_blocking`（ADR-28），不新增 `block_on` / 独立 runtime。
//!
//! 旧 `/api/qr/tickets/*` secret 流已按任务口径收敛到本模块树外的 `/api/qr/login*`
//! PKCE 流（见 `super::qr`），不在此保留旧路由，避免双挂 / 语义并存。

mod devices;
mod keys;
mod recovery;

use axum::Router;

use super::support::IdentityState;

pub(super) fn routes() -> Router<IdentityState> {
    Router::new()
        .merge(devices::routes())
        .merge(keys::routes())
        .merge(recovery::routes())
}
