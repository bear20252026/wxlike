//! 历史消息与搜索 HTTP 面：路由表、共享依赖 [`HistoryDeps`]、Bearer 鉴权 [`HistoryAuth`]。
//!
//! 模型/序列化辅助在 [`model`]，请求处理器在 [`handlers`]。

use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::Router;
use wxlike_core::Store;
use wxlike_net::HubHandle;
use wxlike_platform::{AccountSessions, Authed, PlatformState};

mod conv_search;
mod conversations_list;
mod handlers;
mod model;

use handlers::{
    forward_message, history_page, one_message, recall_message, search_messages, send_message,
};

pub(crate) use model::secret_ttl_expired;
pub use model::{
    allowed_convs, authorize_conv, message_json, message_json_with_seq, MAX_DIRECT_CONV_SCAN,
};

/// Shared by the history/search handlers (they need the platform for
/// authorization and the store for the rows).
pub struct HistoryDeps {
    pub platform: PlatformState,
    pub store: Arc<Store>,
    /// P3：排序与翻页游标以信箱为准（归档只提供正文）。
    ///
    /// W1b 后该具体句柄仅保留给尚未端口化的 `conversations` 列表（PG 仓储暂无
    /// `conversations` 方法，见 `conversations_list` 模块）；history 读路径走
    /// [`Self::message_port`]。
    pub mailbox: Arc<wxlike_message::MessageStore>,
    /// W1b：history 读路径的后端中立端口。SQLite 默认与 `mailbox` 同源（同一 Arc
    /// 实例）；PG 读端口由组合根在显式 env 下装配（全栈 PG 启动当前 fail-fast，
    /// 见 [`crate::message_backend`]）。
    pub message_port: Arc<dyn wxlike_message::MessageStorePort>,
    /// 发送走 hub 的入站路径（与 QUIC 帧同一条），不另写一套。
    pub hub: HubHandle,
    /// P3 ADR-22: read-only Tantivy replica over the mailbox (a projection —
    /// visibility is always re-checked against the store; the writer lives in
    /// the background indexer thread).
    pub search: std::sync::Arc<wxlike_search::SearchIndex>,
    /// G05/图片 ingress：发送 `kind:"image"` 前用它校验 media 对象存在且
    /// `owner == 发送者`。`None` 表示媒体平面未装配（发送图片诚实回 501）。
    pub media: Option<Arc<wxlike_media::MediaService>>,
}

/// Bearer auth for the history/search routes. Same token semantics as the
/// platform's [`Authed`]; it exists only because those routes carry
/// `Arc<HistoryDeps>` as state and `Authed` is implemented over
/// `Arc<Platform>`.
pub struct HistoryAuth {
    pub user_id: String,
}

impl FromRequestParts<Arc<HistoryDeps>> for HistoryAuth {
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &Arc<HistoryDeps>,
    ) -> Result<Self, Self::Rejection> {
        let token = Authed::bearer_from(&parts.headers)
            .ok_or((StatusCode::UNAUTHORIZED, "missing bearer token"))?;
        let token = token.to_string();
        match state.platform.lookup_token(&token) {
            Ok(Some(user_id)) => Ok(HistoryAuth { user_id }),
            _ => Err((StatusCode::UNAUTHORIZED, "invalid or expired token")),
        }
    }
}

pub fn history_routes(deps: Arc<HistoryDeps>) -> Router {
    Router::new()
        .route("/api/history/{conv_id}", get(history_page))
        .route("/api/conv/{conv_id}/send", post(send_message))
        .route("/api/conv/{conv_id}/recall", post(recall_message))
        .route("/api/conv/{conv_id}/forward", post(forward_message))
        .route("/api/conv/{conv_id}/msg/{msg_id}", get(one_message))
        // P0 会话内搜索（成员校验 + 服务端 keyset 分页）。
        .route("/api/conv/{conv_id}/search", get(conv_search::search))
        // P0 会话列表（服务端归档过滤：默认排除 / archived=1 / include_archived=1）。
        .route("/api/conversations", get(conversations_list::list))
        .route("/api/search/messages", get(search_messages))
        .with_state(deps)
}
