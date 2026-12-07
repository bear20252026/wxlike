//! G07 生活服务供应商 HTTP 动作面：
//! * 缴费/公益：`providers/utilities.rs`（`/api/v1/utilities/actions/{action}`）
//! * 出行/酒店/电影/医疗：`providers/reservations.rs`（`/api/v1/reservations/actions/{action}`）
//! * 购物：`providers/retail.rs`（`/api/v1/retail/actions/{action}`）
//! * 游戏/应用：`providers/games.rs`（`/api/v1/games/actions/{action}`）
//! * 契约登记的合并前缀：`/api/v1/services/actions/{action}`（utilities/reservations 按 action_id 路由）
//!
//! 这些域服务是泛型 vendor 适配器（`UtilitiesVendor`/`ReservationVendor`/`RetailVendor`/
//! `GamesVendor`），当前构建**没有任何供应商凭据/沙箱**。按硬约束：路由真实挂载、
//! 先做平台会话鉴权与 JSON 参数校验，再诚实返回 501 `PROVIDER_NOT_CONFIGURED`，
//! **不写注释占位、不返回假报价/假票/假订单**。凭据接入后在本文件注入真实 vendor
//! 并转发到 `wxlike_service_catalog::providers::*` 的域方法。

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use wxlike_platform::PlatformState;

use crate::mount_common::{actor_of, err_response, parse_json};

#[derive(Clone)]
struct ProviderState {
    platform: PlatformState,
    /// 域标签（utilities/reservations/retail/games/services），用于错误消息。
    domain: &'static str,
}

/// 装配 G07 供应商动作面。
pub fn assemble(platform: &PlatformState) -> Router {
    let mk = |domain: &'static str| {
        Router::new()
            .route("/actions/{action}", post(provider_action))
            .with_state(ProviderState {
                platform: platform.clone(),
                domain,
            })
    };

    Router::new()
        .nest("/api/v1/utilities", mk("utilities"))
        .nest("/api/v1/reservations", mk("reservations"))
        .nest("/api/v1/retail", mk("retail"))
        .nest("/api/v1/games", mk("games"))
        .nest("/api/v1/services", mk("services"))
}

/// 统一动作入口：鉴权 → JSON 校验 → 无供应商凭据 501。
async fn provider_action(
    State(state): State<ProviderState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(_actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    // 动作面允许空体（无参查询），但坏 JSON 必须 400。
    if parse_json(&body).is_none() {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    if action.is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    }
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "error": "PROVIDER_NOT_CONFIGURED",
            "domain": state.domain,
            "action": action,
            "message": "该生活服务域尚未配置供应商凭据/沙箱；未执行任何报价、下单或出票，不返回伪造结果"
        })),
    )
        .into_response()
}
