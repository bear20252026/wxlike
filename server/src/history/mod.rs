//! 历史消息与搜索 HTTP 面：路由表、共享依赖 [`HistoryDeps`]、Bearer 鉴权 [`HistoryAuth`]。
//!
//! 模型/序列化辅助在 [`model`]，请求处理器在 [`handlers`]。

use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::Router;
use wxlike_net::HubHandle;
use wxlike_platform::{AccountSessionsAsync as _, Authed, PlatformState};

mod archive_port;
mod conv_search;
mod conversations_list;
mod handlers;
mod model;
mod search_port;

pub use archive_port::{HistoryArchivePort, PgHistoryArchiveAdapter, SqliteHistoryArchive};
use handlers::{
    forward_merge, forward_message, history_page, one_message, recall_message, search_messages,
    send_message, send_read_receipt, send_secret_message, send_typing,
};
pub use search_port::{
    MessageSearchCandidate, MessageSearchPort, PgArchiveMessageSearch, TantivyMessageSearch,
};

pub(crate) use model::secret_ttl_expired;

/// 解析阅后即焚 TTL 的 fail-closed 边界（#669 MEDIUM #9 / #679）。
///
/// * `Ok(state)`：正常读取。无秘密设置时仓储返回 `ttl_ms = 0`（不启用），
///   这是合法的"无 TTL"，与存储故障严格区分；
/// * `Err(err)`：SQLite/PG 等存储故障——**上抛 500**，绝不折叠成 `0`。
///   旧实现 `.map(|s| s.ttl_ms).unwrap_or(0)` 在故障时返回 0，等于告诉
///   `secret_ttl_expired` "消息永不过期"，到期消息会被误放行（fail-open）。
pub(crate) fn secret_ttl_or_fail_closed<E: std::fmt::Display>(
    state: Result<wxlike_platform::SecretState, E>,
) -> Result<u64, (StatusCode, String)> {
    match state {
        Ok(state) => Ok(state.ttl_ms),
        Err(err) => {
            tracing::error!(error = %err, "history/search handler failed");
            Err((StatusCode::INTERNAL_SERVER_ERROR, "internal error".into()))
        }
    }
}
pub use model::{
    allowed_convs, authorize_conv, authorize_conv_async, message_json, message_json_with_seq,
    MAX_DIRECT_CONV_SCAN,
};

/// Shared by the history/search handlers (they need the platform for
/// authorization and the archive port for the rows).
pub struct HistoryDeps {
    pub platform: PlatformState,
    /// 历史归档正文/消息查询的后端中立端口（#684 3B-3a）。SQLite 后端为
    /// `SqliteHistoryArchive`（包组合根打开的共享 `core::Store`）；PG 后端为
    /// [`PgHistoryArchiveAdapter`]（纯 async sqlx，多实例共享 PG 归档表）。
    /// history 读路径不再直接持有节点本地 `wxlike_core::Store`。
    pub archive: Arc<dyn HistoryArchivePort>,
    /// history 读路径的后端中立信箱端口。SQLite 下端口背后是组合根打开的共享
    /// `MessageStore`（同一 Arc 实例）；PG 下为 `PgMessageStore` 原生端口，由
    /// 组合根按 `WXLIKE_STORAGE` 装配（见 [`crate::message_backend`]）。
    /// 覆盖 fetch/游标/ack/unread 与 conversations；hub 写路径在 stack 装配期
    /// 克隆同一端口，不再保留具体 `MessageStore` 字段（PG 模式不应打开 SQLite 信箱）。
    pub message_port: Arc<dyn wxlike_message::MessageStorePort>,
    /// 发送走 hub 的入站路径（与 QUIC 帧同一条），不另写一套。
    pub hub: HubHandle,
    /// 全局消息搜索的后端中立端口（#684 3B-3g）。SQLite 后端为
    /// [`TantivyMessageSearch`]（节点本地 Tantivy 索引，写侧挂 SQLite Store
    /// AppendListener，既有路径零回归）；PG 后端为 [`PgArchiveMessageSearch`]
    /// （M039 归档表 `search_text` 原生 ILIKE 投影，跨实例共享，不依赖节点本地
    /// Store/Tantivy）。端口只产候选，撤回/TTL/可见性仍由 handler 经 `archive` 复核。
    pub search: Arc<dyn MessageSearchPort>,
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
        // PostgreSQL 走原生 async 查询；SQLite 由 Platform 内部投到 blocking pool。
        match state.platform.clone().lookup_token_async(&token).await {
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
        .route("/api/conv/{conv_id}/forward/merge", post(forward_merge))
        .route("/api/conv/{conv_id}/secret/send", post(send_secret_message))
        .route("/api/conv/{conv_id}/typing", post(send_typing))
        .route("/api/conv/{conv_id}/receipt/read", post(send_read_receipt))
        .route("/api/conv/{conv_id}/msg/{msg_id}", get(one_message))
        // P0 会话内搜索（成员校验 + 服务端 keyset 分页）。
        .route("/api/conv/{conv_id}/search", get(conv_search::search))
        // P0 会话列表（服务端归档过滤：默认排除 / archived=1 / include_archived=1）。
        .route("/api/conversations", get(conversations_list::list))
        .route("/api/search/messages", get(search_messages))
        .with_state(deps)
}
