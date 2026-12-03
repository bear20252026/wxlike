//! 在线状态路由（隐私预言机，登录可见）。

use axum::extract::State;
use axum::routing::get;
use axum::Router;
use wxlike_net::HubHandle;
use wxlike_platform::{Authed, PlatformState};

/// 在线状态是隐私预言机（"这个用户现在有没有开着 App"），不是公开信息：
/// 匿名枚举 `/api/presence/{user_id}` 等于把全站的活跃画像送给任何人。
/// 与平台 `Authed` 同一套会话校验（审计第 5 轮收紧）。
pub(crate) fn presence_routes(handle: HubHandle, platform: PlatformState) -> Router {
    Router::new()
        .route(
            "/api/presence/{user_id}",
            get(
                move |_state: State<PlatformState>,
                      _authed: Authed,
                      axum::extract::Path(user_id): axum::extract::Path<String>| {
                    let handle = handle.clone();
                    async move {
                        let online = handle.is_online(&user_id).await;
                        axum::Json(serde_json::json!({ "user_id": user_id, "online": online }))
                    }
                },
            ),
        )
        .with_state(platform)
}
