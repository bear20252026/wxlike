//! G05 收藏域挂载：`POST /api/v1/favorites/actions/{action}` 转发
//! `wxlike_content::favorites::http::dispatch`（收藏/笔记/表情包）。
//!
//! 鉴权：`wxlike_api::UserSession` 提取器（#682 PR2.2 统一鉴权脊柱）；会话后端 DB 故障
//! 由提取器映射 503（不折叠成 401），未登录/无效令牌 401。收藏前的对象可见性权威端口
//! `ObjectAuthority` 用内容域 `ContentObjectAuthority`（复用同一个 `Arc<Content>`，走内容
//! 读时可见性裁决，权威故障 fail-closed 上抛 500）；媒体端口 `MediaAuthority` 用 server 侧
//! `FavoritesMediaAuthority`，复用组合根同一个 `Arc<MediaService>`，提供本人图片归属与
//! **真实字节大小**（表情包 5MiB 上限）。
//!
//! 持久化（#682 PR2.4）：**不再使用 g05.db 侧车文件**。默认 SQLite/测试栈下收藏域走
//! 显式内存实现（`Favorites::in_memory`，媒体/对象/消息权威端口仍真实注入），启动时由
//! content mount 打印非持久化告警；生产原生 PG（`PgFavoritesStore` + action 分发）割接
//! 尚未完成，缺口见 parity-matrix §9，不伪造全量 PG。读接口（收藏列表/笔记）由域内按
//! actor 过滤，不返回他人收藏。

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{FromRef, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use wxlike_api::{SessionResolver, UserSession};
use wxlike_content::favorites::http::dispatch;
use wxlike_content::favorites::pg_dispatch::PgFavoritesDispatcher;
use wxlike_content::favorites::{
    AuthoritativeMessage, Favorites, MediaAuthority, MessageAuthority, MessageAuthorityError,
    PgFavoritesStore,
};
use wxlike_content::ContentObjectAuthority;
use wxlike_content::{Content, PgContentStore};
use wxlike_core::Store;
use wxlike_media::MediaService;
use wxlike_platform::{ConversationAccess, GovernanceGate, PlatformState};

use crate::mount_common::{err_response, parse_json};
use crate::platform_sessions::PlatformSessions;

#[derive(Clone)]
struct FavoritesState {
    favorites: Arc<Favorites>,
    /// 原生 PG favorites 分发器（#682 PR2.5 §9.3④）；`None` 时走 SQLite 内存路径。
    pg: Option<Arc<PgFavoritesDispatcher>>,
    /// 统一会话解析端口（`UserSession` 提取器经 `FromRef` 取用）。
    resolver: Arc<dyn SessionResolver>,
}

/// 让 `UserSession` 提取器能从本 mount 的 state 取出会话解析器。
impl FromRef<FavoritesState> for Arc<dyn SessionResolver> {
    fn from_ref(state: &FavoritesState) -> Self {
        state.resolver.clone()
    }
}

/// 基于 G04 media 服务的收藏媒体权威：本人图片归属 + 真实字节大小。
///
/// 内容域自带的 `ContentMediaAuthority::image_size_bytes` 返回 `None`（会跳过收藏域
/// 5MiB 表情包上限，属宽松行为）；这里能从 `MediaService::object()` 拿到 `size`，
/// 故在 server 内实现更完整的端口，注入真实大小。
struct FavoritesMediaAuthority {
    media: Arc<MediaService>,
}

impl MediaAuthority for FavoritesMediaAuthority {
    fn owns_image(&self, user: &str, media_id: &str) -> bool {
        // 归属 + 图片 MIME 白名单双重校验；对象查不到一律 false（fail-closed）。
        let Ok(o) = self.media.object(media_id) else {
            return false;
        };
        o.owner == user && is_allowed_sticker_mime(&o.mime)
    }

    fn image_size_bytes(&self, media_id: &str) -> Option<u64> {
        // 查不到/取大小失败返回 None；收藏域 sticker_pack_create 对 None  fail-closed。
        self.media.object(media_id).ok().map(|o| o.size)
    }
}

/// 贴纸图片 MIME 白名单：仅位图（png/jpeg/gif/webp），显式拒绝 `image/svg+xml`
/// （SVG 可内嵌脚本，不应作为贴纸位图入库）及其它类型；剥离 `;charset=...` 等参数
/// 后按小写精确匹配。
fn is_allowed_sticker_mime(mime: &str) -> bool {
    let base = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

/// 收藏消息权威（#654 HIGH 8）：复用平台会话成员规则 + core 消息仓库回查权威
/// `StoredMessage`，再映射成收藏域快照。客户端请求体里的 `kind/text/media_id/sender/
/// sent_at_ms` 一律不采信——端口只接收 `(viewer, conv, msg_id)`，快照全部来自服务端。
struct FavoritesMessageAuthority {
    platform: PlatformState,
    store: Arc<Store>,
}

impl MessageAuthority for FavoritesMessageAuthority {
    fn authoritative_message(
        &self,
        viewer: &str,
        conv: &str,
        msg_id: &str,
    ) -> Result<Option<AuthoritativeMessage>, MessageAuthorityError> {
        // 1. 成员资格：复用平台唯一规则（直聊 id 两半 / 群成员表）；非成员是业务不可见
        //    （Ok(None) → 404 防探测），不是基础设施故障。
        if !crate::legacy_sync::block_on_platform(self.platform.may_read_conv(viewer, conv)) {
            return Ok(None);
        }
        // 2. 解析 16 字节 hex msg_id（与 history 同一形状；非法即查不到，不确认存在性）。
        let Some(id) = parse_message_id_hex(msg_id) else {
            return Ok(None);
        };
        // 3. 按 msg_id 主键取权威消息：缺失 → Ok(None)；**仓储错误 → Err（服务层 500）**，
        //    不得吞成 None 误回 404（#682 PR2.5 §9.3⑥）。
        let row = match self.store.message_by_id(&id) {
            Ok(Some(row)) => row,
            Ok(None) => return Ok(None),
            Err(err) => {
                return Err(MessageAuthorityError::Storage(format!(
                    "message_by_id 失败: {err}"
                )))
            }
        };
        // 4. 跨会话消息拒绝：知道 msg_id 也不能收藏别的会话的消息。
        if row.envelope.conv_id != conv {
            return Ok(None);
        }
        // 5. 已撤回消息不可收藏。
        if row.withdrawn {
            return Ok(None);
        }
        // 6. 阅后即焚过期消息不可收藏；secret_state 仓储故障 → Err（500），不伪装成过期。
        let ttl_ms = match crate::legacy_sync::block_on_platform(self.platform.secret_state(conv)) {
            Ok(state) => state.ttl_ms,
            Err(err) => {
                return Err(MessageAuthorityError::Storage(format!(
                    "secret_state 失败: {err}"
                )))
            }
        };
        let rendered = crate::history::message_json_with_seq(&row, row.seq);
        if crate::history::secret_ttl_expired(ttl_ms, &rendered) {
            return Ok(None);
        }
        // 7. 映射为收藏域权威快照：kind/text/media_id 取自服务端渲染，
        //    sender/时间戳取自信封（均不来自客户端）。
        Ok(Some(AuthoritativeMessage {
            kind: rendered["kind"].as_str().unwrap_or("").to_string(),
            text: rendered["text"].as_str().unwrap_or("").to_string(),
            media_id: rendered["media_id"].as_str().unwrap_or("").to_string(),
            sender: row.envelope.sender.clone(),
            sent_at_ms: row.envelope.sent_at_ms as i64,
        }))
    }
}

/// 把 32 位 hex（16 字节）消息 id 解析为 core 的 `MsgId`；空白/非 hex/长度不符均 `None`。
fn parse_message_id_hex(value: &str) -> Option<wxlike_core::MsgId> {
    let bytes = match hex::decode(value.trim()) {
        Ok(bytes) => bytes,
        Err(_) => return None,
    };
    if bytes.len() != 16 {
        return None;
    }
    let mut id = [0u8; 16];
    id.copy_from_slice(&bytes);
    Some(id)
}

/// 装配收藏域路由。默认 SQLite/测试栈使用组合根给定的**命名共享内存 URI**
/// （`file:...?mode=memory&cache=shared`，与 Content 同库，**不写 g05.db**）；
/// `message_store` 为 core 消息仓库，供消息收藏权威端口回查（#654 HIGH 8）。
/// 返回路由与 `Arc<Favorites>`（持有共享库第二连接，供路由 state 与组合根保活）。
///
/// 生产 PG 装配（`PgFavoritesStore` + favorites action 分发）尚未接线，见 parity-matrix §9。
pub(crate) fn assemble(
    platform: &PlatformState,
    content: Arc<Content>,
    media: Arc<MediaService>,
    message_store: Arc<Store>,
    content_db_uri: &str,
    pg_content: Option<PgContentStore>,
    pg_favorites: Option<PgFavoritesStore>,
) -> anyhow::Result<(Router, Arc<Favorites>)> {
    let media_auth = Arc::new(FavoritesMediaAuthority { media });
    let object_auth = Arc::new(ContentObjectAuthority::new(content));
    let message_auth = Arc::new(FavoritesMessageAuthority {
        platform: platform.clone(),
        store: message_store,
    });

    // 原生 PG favorites 分发（#682 PR2.5 §9.3④）：共享同一 PgPool（由组合根 open_content_pg
    // 建立并 clone 传入），消息/媒体权威端口复用本装配；对象收藏可见性闸用 PG 内容仓储 +
    // 平台关系适配器。PG 模式下 action 真实读写 PG；下方 SQLite Favorites 仅保留给旧端口/测试。
    let pg = pg_favorites.map(|fav_store| {
        let relations = Arc::new(crate::content_mount::PlatformRelationGraph {
            platform: platform.clone(),
        });
        Arc::new(PgFavoritesDispatcher::new(
            fav_store,
            message_auth.clone(),
            media_auth.clone(),
            pg_content,
            relations,
        ))
    });
    if pg.is_some() {
        tracing::info!("favorites action 分发已切换到原生 PostgreSQL（共享 PgPool）");
    }

    // 打开与 Content 相同的命名共享内存库（URI 标志在 favorites store open_conn 内处理）；
    // 媒体/对象/消息权威端口均真实注入。不打开任何落盘 SQLite 文件。
    let favorites = Arc::new(
        Favorites::open(Some(content_db_uri), media_auth.clone(), object_auth)?
            .with_message_authority(message_auth),
    );

    let resolver: Arc<dyn SessionResolver> = Arc::new(PlatformSessions::new(platform.clone()));
    let state = FavoritesState {
        favorites: favorites.clone(),
        pg,
        resolver,
    };
    let router = Router::new()
        .route("/api/v1/favorites/actions/{action}", post(favorites_action))
        .with_state(state);
    Ok((router, favorites))
}

/// `POST /api/v1/favorites/actions/{action}`：`UserSession` 提取器鉴权 + 域 dispatch。
///
/// 提取器在进入 handler 前完成：缺失/无效令牌 → 401；会话后端 DB 故障 → 503
/// （`AUTH_BACKEND_UNAVAILABLE`，不折叠成 401）；受众固定 User。
async fn favorites_action(
    State(state): State<FavoritesState>,
    Path(action): Path<String>,
    UserSession(actor): UserSession,
    body: Bytes,
) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };

    // PG 原生分发（#682 PR2.5 §9.3④）：真实读写 PgFavoritesStore，错误码与 SQLite 对齐。
    if let Some(pg) = state.pg.clone() {
        return match pg.dispatch(&action, &payload, &actor).await {
            Ok(value) => (StatusCode::OK, Json(value)).into_response(),
            Err(err) => {
                let status =
                    StatusCode::from_u16(err.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                (status, Json(serde_json::json!({ "error": err.code() }))).into_response()
            }
        };
    }

    let favorites = Arc::clone(&state.favorites);
    let action = action.clone();
    let ran =
        tokio::task::spawn_blocking(move || dispatch(&favorites, &action, &payload, &actor)).await;

    match ran {
        Ok(Ok(value)) => (StatusCode::OK, Json(value)).into_response(),
        Ok(Err(err)) => {
            let status =
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            (status, Json(serde_json::json!({ "error": err.code() }))).into_response()
        }
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_core::Envelope;
    use wxlike_platform::{AccountSecurity, Platform, PlatformOptions};

    fn test_platform() -> PlatformState {
        Platform::in_memory_with(PlatformOptions {
            session_ttl_ms: 60_000,
            pbkdf2_rounds: 1_000,
            ..Default::default()
        })
        .expect("in-memory platform")
        .shared()
    }

    fn seed_text(
        store: &Store,
        conv: &str,
        sender: &str,
        msg_id: [u8; 16],
        text: &str,
        sent_at_ms: u64,
    ) {
        let mut env = Envelope::text(conv, sender, 1, text);
        env.msg_id = msg_id;
        env.sent_at_ms = sent_at_ms;
        store.append_message(&env, false).expect("seed message");
    }

    fn authority(platform: &PlatformState, store: Arc<Store>) -> FavoritesMessageAuthority {
        FavoritesMessageAuthority {
            platform: platform.clone(),
            store,
        }
    }

    #[tokio::test]
    async fn member_sees_authoritative_snapshot_from_server() {
        let platform = test_platform();
        let alice = platform
            .register("alice", "pw")
            .await
            .expect("register alice");
        let bob = platform.register("bob", "pw").await.expect("register bob");
        let conv = format!("d-{alice}~{bob}");
        let store = Arc::new(Store::open(None).expect("in-memory store"));
        let msg_id = [7u8; 16];
        let now = wxlike_core::types::now_ms();
        seed_text(&store, &conv, &alice, msg_id, "权威正文", now);

        let auth = authority(&platform, store);
        let got = auth
            .authoritative_message(&alice, &conv, &hex::encode(msg_id))
            .expect("权威端口不应故障")
            .expect("成员应看到权威快照");
        // 快照字段全部来自服务端 StoredMessage，端口根本不接收客户端字段。
        assert_eq!(got.kind, "text");
        assert_eq!(got.text, "权威正文");
        assert_eq!(got.sender, alice);
        assert_eq!(got.sent_at_ms, now as i64);
        assert_eq!(got.media_id, "");
    }

    #[tokio::test]
    async fn non_member_gets_none() {
        let platform = test_platform();
        let alice = platform
            .register("alice", "pw")
            .await
            .expect("register alice");
        let bob = platform.register("bob", "pw").await.expect("register bob");
        let carol = platform
            .register("carol", "pw")
            .await
            .expect("register carol");
        let conv = format!("d-{alice}~{bob}");
        let store = Arc::new(Store::open(None).expect("in-memory store"));
        let msg_id = [8u8; 16];
        seed_text(
            &store,
            &conv,
            &alice,
            msg_id,
            "secret",
            wxlike_core::types::now_ms(),
        );

        let auth = authority(&platform, store);
        assert!(auth
            .authoritative_message(&carol, &conv, &hex::encode(msg_id))
            .expect("权威端口不应故障")
            .is_none());
    }

    #[tokio::test]
    async fn cross_conversation_message_is_none() {
        let platform = test_platform();
        let alice = platform
            .register("alice", "pw")
            .await
            .expect("register alice");
        let bob = platform.register("bob", "pw").await.expect("register bob");
        let carol = platform
            .register("carol", "pw")
            .await
            .expect("register carol");
        let conv_ab = format!("d-{alice}~{bob}");
        let conv_ac = format!("d-{alice}~{carol}");
        let store = Arc::new(Store::open(None).expect("in-memory store"));
        let msg_id = [9u8; 16];
        seed_text(
            &store,
            &conv_ab,
            &alice,
            msg_id,
            "in-ab",
            wxlike_core::types::now_ms(),
        );

        let auth = authority(&platform, store);
        // alice 是 conv_ac 成员，但消息属于 conv_ab：跨会话必须拒绝。
        assert!(auth
            .authoritative_message(&alice, &conv_ac, &hex::encode(msg_id))
            .expect("权威端口不应故障")
            .is_none());
    }

    #[tokio::test]
    async fn withdrawn_message_is_none() {
        let platform = test_platform();
        let alice = platform
            .register("alice", "pw")
            .await
            .expect("register alice");
        let bob = platform.register("bob", "pw").await.expect("register bob");
        let conv = format!("d-{alice}~{bob}");
        let store = Arc::new(Store::open(None).expect("in-memory store"));
        let msg_id = [10u8; 16];
        seed_text(
            &store,
            &conv,
            &alice,
            msg_id,
            "recalled",
            wxlike_core::types::now_ms(),
        );
        assert!(store
            .withdraw(&msg_id, &conv, &alice)
            .expect("withdraw marks row"));

        let auth = authority(&platform, store);
        assert!(auth
            .authoritative_message(&alice, &conv, &hex::encode(msg_id))
            .expect("权威端口不应故障")
            .is_none());
    }

    #[tokio::test]
    async fn expired_secret_message_is_none_but_fresh_visible() {
        let platform = test_platform();
        let alice = platform
            .register("alice", "pw")
            .await
            .expect("register alice");
        let bob = platform.register("bob", "pw").await.expect("register bob");
        let conv = format!("d-{alice}~{bob}");
        platform
            .set_secret_chat(&alice, &conv, true, 30_000)
            .await
            .expect("enable secret chat");
        let store = Arc::new(Store::open(None).expect("in-memory store"));
        let now = wxlike_core::types::now_ms();
        let old_id = [11u8; 16];
        seed_text(
            &store,
            &conv,
            &alice,
            old_id,
            "old",
            now.saturating_sub(120_000),
        );
        let fresh_id = [12u8; 16];
        seed_text(&store, &conv, &alice, fresh_id, "fresh", now);

        let auth = authority(&platform, store);
        assert!(
            auth.authoritative_message(&alice, &conv, &hex::encode(old_id))
                .expect("权威端口不应故障")
                .is_none(),
            "过期阅后即焚消息必须 None"
        );
        let fresh = auth
            .authoritative_message(&alice, &conv, &hex::encode(fresh_id))
            .expect("权威端口不应故障")
            .expect("未过期消息仍可见");
        assert_eq!(fresh.text, "fresh");
    }

    #[tokio::test]
    async fn unknown_message_id_is_none() {
        let platform = test_platform();
        let alice = platform
            .register("alice", "pw")
            .await
            .expect("register alice");
        let bob = platform.register("bob", "pw").await.expect("register bob");
        let conv = format!("d-{alice}~{bob}");
        let store = Arc::new(Store::open(None).expect("in-memory store"));
        let auth = authority(&platform, store);
        assert!(auth
            .authoritative_message(&alice, &conv, &hex::encode([99u8; 16]))
            .expect("权威端口不应故障")
            .is_none());
    }

    #[tokio::test]
    async fn parse_message_id_hex_rejects_bad_input() {
        assert!(parse_message_id_hex("not-hex").is_none());
        assert!(parse_message_id_hex("00").is_none());
        assert!(parse_message_id_hex(&"ab".repeat(16)).is_some());
    }
}

#[cfg(test)]
mod handler_session_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request};
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;
    use wxlike_api::{Audience, AuthError, FnResolver, SessionInfo};
    use wxlike_content::favorites::{DenyObject, Favorites, InMemoryMedia};

    fn test_favorites() -> Arc<Favorites> {
        Arc::new(
            Favorites::in_memory(Arc::new(InMemoryMedia::default()), Arc::new(DenyObject))
                .expect("in-memory favorites"),
        )
    }

    fn router_with(resolver: Arc<dyn SessionResolver>) -> Router {
        let state = FavoritesState {
            favorites: test_favorites(),
            pg: None,
            resolver,
        };
        Router::new()
            .route("/api/v1/favorites/actions/{action}", post(favorites_action))
            .with_state(state)
    }

    fn backend_resolver() -> Arc<dyn SessionResolver> {
        Arc::new(FnResolver(|_token: &str| {
            Err(AuthError::Backend("session db down".into()))
        }))
    }

    fn user_resolver() -> Arc<dyn SessionResolver> {
        Arc::new(FnResolver(|_token: &str| {
            Ok(Some(SessionInfo {
                user_id: "u1".into(),
                audience: Audience::User,
            }))
        }))
    }

    async fn post_action(
        app: Router,
        uri: &str,
        auth: Option<&str>,
        body: &str,
    ) -> (StatusCode, serde_json::Value) {
        let mut builder = Request::builder().method("POST").uri(uri);
        if let Some(token) = auth {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let req = builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn anonymous_request_is_401_not_500() {
        let app = router_with(backend_resolver());
        let (status, body) =
            post_action(app, "/api/v1/favorites/actions/favorite.list", None, "{}").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"], "UNAUTHORIZED");
    }

    #[tokio::test]
    async fn session_backend_failure_is_503_not_401() {
        let app = router_with(backend_resolver());
        let (status, body) = post_action(
            app,
            "/api/v1/favorites/actions/favorite.list",
            Some("any-token"),
            "{}",
        )
        .await;
        assert_eq!(
            status,
            StatusCode::SERVICE_UNAVAILABLE,
            "会话 DB 故障必须 503，不得折叠成 401"
        );
        assert_eq!(body["error"], "AUTH_BACKEND_UNAVAILABLE");
    }

    #[tokio::test]
    async fn valid_user_session_passes_extractor_to_handler() {
        let app = router_with(user_resolver());
        let (status, _body) = post_action(
            app,
            "/api/v1/favorites/actions/favorite.list",
            Some("good-token"),
            "{}",
        )
        .await;
        assert_ne!(status, StatusCode::UNAUTHORIZED);
        assert_ne!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
}
