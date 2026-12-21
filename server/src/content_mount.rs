//! G05 内容域挂载：`POST /api/v1/content/actions/{action}` 转发
//! `wxlike_content::http::dispatch`（朋友圈/相册/文章/视频号/状态/通知）。
//!
//! 鉴权：`wxlike_api::UserSession` 提取器（#682 PR2.2 起统一鉴权脊柱），viewer 只来自
//! 令牌解析出的可信主体；会话后端故障由提取器映射 503（不折叠成 401），未登录/无效令牌 401。
//! 域内做读时可见性过滤（作者本人/好友/分组/双向拉黑/删除态），服务端不把无权内容返回给调用方。
//!
//! 装配语义（#682 PR2.4 拆除 g05.db SQLite 侧车）：
//! * **不再写 `g05/g05.db`**：本 mount 不再调用 `Content::open_with_ports(Some(path))`
//!   落盘，也不存在 `sidecar_dir(.., "g05")` / `g05_db_path`。内容与收藏在默认 SQLite
//!   测试/开发栈下走**显式内存实现**（`Content::open_with_ports(None, ..)`，端口仍真实
//!   注入关系图/媒体闸/撤权/举报），启动时打印醒目 `warn!` 说明其非持久化性质——
//!   这不是"打开文件失败后静默退回内存"，而是本 PR 明确的无 PG 依赖测试实现。
//! * **生产原生 PG 割接为显式阻断项（不伪造）**：`PgContentStore`/`PgFavoritesStore`
//!   仓储与真实 PG 集成测试已在 PR2.1 落盘，但 action→PG service 分发（46+25 动作的
//!   业务编排/可见性/JSON 形状）尚未接线；在该分发完成前，生产 PG 部署不得宣称 content/
//!   favorites 已全量 PG。缺口与证据见 `docs/plan/issue682-pr2-parity-matrix.md` §9。
//! * 关系图 `RelationGraph` 由平台库 `friends`/`blocks` 只读适配（G02 好友/分组/拉黑）；
//! * 媒体闸 `MediaGate` 复用组合根已装配的同一个 `Arc<MediaService>`（G04 对象归属/状态）；
//! * 收藏撤权端口 `FavoritesRevoke`：无侧车栈下 Content/Favorites 各持独立内存连接，
//!   经 Favorites 自身连接执行撤权（best-effort，非跨库原子）；生产 PG 的同事务撤权由
//!   `PgContentStore::delete_*_and_revoke_favorites_in_tx` 保证。
//!
//! 启动失败语义：端口/装配构造失败时 `assemble` 直接返回 `Err` 中止启动，不静默吞错。

use std::sync::{Arc, OnceLock};

use axum::body::Bytes;
use axum::extract::{FromRef, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use wxlike_api::{SessionResolver, UserSession};
use wxlike_content::favorites::Favorites;
use wxlike_content::http::dispatch;
use wxlike_content::{
    Content, ContentError, ContentReportPort, FavoriteRevokePort, MediaGate, RelationGraph,
};
use wxlike_media::MediaService;
use wxlike_platform::{AdminAccess, PlatformState, ReportDesk, SocialGraph, SocialRelations};

use crate::mount_common::{err_response, parse_json};
use crate::platform_sessions::PlatformSessions;

#[derive(Clone)]
struct ContentState {
    content: Arc<Content>,
    platform: PlatformState,
    /// 统一会话解析端口（`UserSession` 提取器经 `FromRef` 取用）。
    resolver: Arc<dyn SessionResolver>,
}

/// 让 `UserSession` 提取器能从本 mount 的 state 取出会话解析器。
impl FromRef<ContentState> for Arc<dyn SessionResolver> {
    fn from_ref(state: &ContentState) -> Self {
        state.resolver.clone()
    }
}

/// content 装配产物：路由 + 共享的 `Arc<Content>`（favorites/search 复用同一实例）
/// + 晚绑定的收藏撤权端口。
///
/// #682 PR2.4 起不再携带任何 SQLite 侧车路径（`shared_db` 已删除）：默认栈为显式
/// 内存实现，生产 PG 分发割接前不写 `g05.db`。
pub(crate) struct ContentAssembly {
    pub(crate) router: Router,
    pub(crate) content: Arc<Content>,
    pub(crate) revoke: Arc<FavoritesRevoke>,
}

/// 装配内容域路由，并返回供 favorites/search 复用的共享句柄。
///
/// 本函数是默认 SQLite/测试栈的**显式无 PG 依赖装配**：Content 走内存 SQLite
/// （`open_with_ports(None, ..)`），关系图/媒体闸/撤权/举报端口均真实注入。它**不**
/// 创建或打开任何 `g05.db` 文件。生产原生 PG 装配（`PgPool` + `PgContentStore`/
/// `PgFavoritesStore` + action 分发）尚未接线，缺口见 parity-matrix §9；在该缺口补齐前，
/// 生产 PG 部署应在组合根 fail-fast，而不是经此内存路径伪装持久化。
pub(crate) fn assemble(
    platform: &PlatformState,
    media: Arc<MediaService>,
) -> anyhow::Result<ContentAssembly> {
    // 撤权端口先于 Content 构造（内部晚绑定 Favorites，打破构造期环，见类型文档）。
    let revoke = FavoritesRevoke::new();
    let relations = Arc::new(PlatformRelationGraph {
        platform: platform.clone(),
    });
    let media_gate = Arc::new(ContentMediaGate { media });

    // 显式内存实现（None = 不打开任何文件）。端口全部真实注入；这不是文件打开失败后的
    // 静默降级——本装配从设计上就不依赖 g05.db 侧车。
    tracing::warn!(
        "content/favorites 以显式内存 SQLite 装配（无 g05.db 侧车、重启不保留）；\
         生产原生 PG action 分发割接尚未完成，详见 issue682-pr2-parity-matrix.md §9"
    );
    // 举报工单端口：content 动作面只做可见性授权，工单落库走平台 ReportDesk（G14）。
    let report_port = Arc::new(PlatformReportAdapter {
        platform: platform.clone(),
    });
    let content = Arc::new(
        Content::open_with_ports(None, relations, media_gate, revoke.clone())
            .map_err(|e| anyhow::anyhow!("content 内存装配失败: {e}"))?
            .with_report_port(report_port),
    );

    let resolver: Arc<dyn SessionResolver> = Arc::new(PlatformSessions::new(platform.clone()));
    let state = ContentState {
        content: content.clone(),
        platform: platform.clone(),
        resolver,
    };
    let router = Router::new()
        .route("/api/v1/content/actions/{action}", post(content_action))
        .with_state(state);
    Ok(ContentAssembly {
        router,
        content,
        revoke,
    })
}

/// `POST /api/v1/content/actions/{action}`：`UserSession` 提取器鉴权 + 域 dispatch。
///
/// 提取器在进入 handler 前完成：缺失/无效令牌 → 401；会话后端 DB 故障 → 503
/// （`AUTH_BACKEND_UNAVAILABLE`，不折叠成 401）；受众固定 User。`x-admin-token`
/// 的 `status.sweep` 闸仍在 handler 内保留（见 [`status_sweep_admin_gate`]）。
async fn content_action(
    State(state): State<ContentState>,
    Path(action): Path<String>,
    UserSession(actor): UserSession,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };

    // status.sweep 是服务端维护动作：普通会话用户一律 403，仅持平台 x-admin-token
    // （未配置 = 整面关闭，fail-closed）的管理员/内部调用可在路由层放行后直调服务
    // （#654 HIGH content）。feature 层 dispatch 也对该动作兜底拒绝。
    if action == "status.sweep" {
        if let Some(resp) = status_sweep_admin_gate(&state.platform, &headers) {
            return resp;
        }
        let content = Arc::clone(&state.content);
        let ran = tokio::task::spawn_blocking(move || content.status_sweep_expired()).await;
        return match ran {
            Ok(Ok(value)) => (StatusCode::OK, Json(value)).into_response(),
            Ok(Err(err)) => {
                let status =
                    StatusCode::from_u16(err.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                (status, Json(err.body())).into_response()
            }
            Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
        };
    }

    let content = Arc::clone(&state.content);
    let action = action.clone();
    let ran =
        tokio::task::spawn_blocking(move || dispatch(&content, &action, &payload, &actor)).await;

    match ran {
        Ok(Ok(value)) => (StatusCode::OK, Json(value)).into_response(),
        Ok(Err(err)) => {
            let status =
                StatusCode::from_u16(err.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            (status, Json(err.body())).into_response()
        }
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}

/// `status.sweep` 受众闸门：只认平台 `x-admin-token`（与 /metrics、commerce 后台面
/// 同一口径：**没配 = 整面关闭，不是放行**）。放行返回 `None`，否则返回 403 响应。
/// 普通会话用户（即使已登录）没有该令牌，一律被挡在批量过期清扫之外（#654 HIGH）。
fn status_sweep_admin_gate(platform: &PlatformState, headers: &HeaderMap) -> Option<Response> {
    let presented = headers.get("x-admin-token").and_then(|v| v.to_str().ok());
    if platform.admin_ok(presented) {
        return None;
    }
    Some(
        (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "FORBIDDEN"})),
        )
            .into_response(),
    )
}

// ---------------------------------------------------------------------------
// 收藏撤权端口：Content 删帖事务 → favorites 同连接 UPDATE
// ---------------------------------------------------------------------------

/// Content 与 Favorites 构造期互相需要对方的 `Arc`（Content 的撤权端口 vs
/// Favorites 的内容权威端口），构成环。这里用 `OnceLock` 晚绑定打破：Content 先以
/// 本适配器构造，Favorites 建好后由组合根 [`FavoritesRevoke::bind`] 注入。
///
/// 运行期撤权仍调用 favorites 域提供的同连接原语
/// [`wxlike_content::favorites::revoke_object_on_conn`]：content 删帖把自己的事务连接透传进来，
/// 使「删内容 → 撤对象收藏」落在同一 SQLite 事务，无异步窗口。
pub(crate) struct FavoritesRevoke {
    favorites: Arc<OnceLock<Arc<Favorites>>>,
}

impl FavoritesRevoke {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            favorites: Arc::new(OnceLock::new()),
        })
    }

    /// Favorites 装配完成后由组合根调用（仅一次）。
    pub(crate) fn bind(&self, favorites: Arc<Favorites>) {
        let _ = self.favorites.set(favorites);
    }
}

impl FavoriteRevokePort for FavoritesRevoke {
    fn revoke_object(
        &self,
        _conn: &rusqlite::Connection,
        kind: &str,
        source_id: &str,
    ) -> wxlike_content::Result<u64> {
        // 无侧车栈下 Content 与 Favorites 各持独立内存连接，无法复用 Content 事务连接；
        // 经 Favorites 自身连接执行撤权（best-effort，非跨库原子）。生产 PG 路径的同事务
        // 撤权由 PgContentStore::delete_*_and_revoke_favorites_in_tx 保证。
        let favorites = self
            .favorites
            .get()
            .ok_or_else(|| ContentError::Internal("Favorites 尚未绑定到撤权端口".into()))?;
        // FavError 经 `?` 转 ContentError（Storage/NotFound 等）。
        Ok(favorites.revoke_object(kind, source_id)? as u64)
    }
}

// ---------------------------------------------------------------------------
// 举报工单端口：content 动作面 → 平台 ReportDesk（G14/report）
// ---------------------------------------------------------------------------

/// 把 content 域的 [`ContentReportPort`] 适配到平台 [`ReportDesk`]。
///
/// reason 字符串在适配器内解析为 `wxlike_report::Reason`（非法值 → 400）；
/// 平台工单后端故障映射为 [`ContentError::Internal`]（HTTP 500），绝不误变 404/成功。
struct PlatformReportAdapter {
    platform: PlatformState,
}

impl ContentReportPort for PlatformReportAdapter {
    fn create_report(
        &self,
        reporter: &str,
        target_kind: &str,
        target_id: &str,
        reason: &str,
        detail: &str,
    ) -> wxlike_content::Result<serde_json::Value> {
        let reason = wxlike_report::Reason::parse(reason)
            .ok_or_else(|| ContentError::BadInput("unknown report reason".into()))?;
        let ticket = ReportDesk::create_report(
            self.platform.as_ref(),
            reporter,
            target_kind,
            target_id,
            reason,
            detail,
        )
        .map_err(|e| ContentError::Internal(format!("举报工单创建失败: {e}")))?;
        Ok(serde_json::json!({
            "ticket_id": ticket.id,
            "state": format!("{:?}", ticket.state).to_lowercase(),
            "created_at": ticket.created_at,
        }))
    }
}

// ---------------------------------------------------------------------------
// 关系图端口：平台库 friends / blocks 只读适配（G02 好友/分组/拉黑）
// ---------------------------------------------------------------------------

/// 复用平台同一个 SQLite 库（关系域 `wxlike_relations` 已把 `friends`/`blocks`/
/// `friends.friend_group` 迁移到平台库）。只读查询，不写关系表。
struct PlatformRelationGraph {
    platform: PlatformState,
}

impl RelationGraph for PlatformRelationGraph {
    fn is_friend(&self, a: &str, b: &str) -> bool {
        // 好友专属内容：关系查询失败时保守隐藏（fail-closed），不把存储故障当成"是好友"。
        match self.platform.are_friends(a, b) {
            Ok(is_friend) => is_friend,
            Err(err) => {
                tracing::warn!("content relation is_friend 查询失败，按非好友隐藏: {err}");
                false
            }
        }
    }

    fn friend_group(&self, owner: &str, friend: &str) -> Option<String> {
        // 分组可见性：取作者好友列表中该好友的分组标签。查询失败或无分组均返回 None
        // （content 可见性里 None != 受众分组，天然保守隐藏）。
        let friends = match self.platform.friends(owner) {
            Ok(friends) => friends,
            Err(err) => {
                tracing::warn!("content relation friend_group 查询失败，按无分组处理: {err}");
                return None;
            }
        };
        friends
            .into_iter()
            .find(|f| f.friend_id == friend)
            .map(|f| f.friend_group)
            .filter(|group| !group.is_empty())
    }

    fn blocked_either(&self, a: &str, b: &str) -> bool {
        // 双向拉黑是安全闸门：任一方向查询失败都按"已拉黑"拒绝可见性（fail-closed），
        // 不能像旧实现那样 .unwrap_or(false) 在存储故障时放行被拉黑者。
        blocked_either_decision(
            self.platform.is_blocked(a, b),
            self.platform.is_blocked(b, a),
        )
    }
}

/// 双向拉黑裁决：两个方向都成功且均未拉黑才放行；任一方向存储失败即 fail-closed。
///
/// 抽成纯函数是为了让"查询失败必须拒绝"这条安全策略在无数据库的单测里被直接钉住
/// （变异守卫：若把 Err 分支改回放行，`blocked_either_fails_closed_on_any_query_error` 立即变红）。
fn blocked_either_decision<E: std::fmt::Display>(
    forward: Result<bool, E>,
    reverse: Result<bool, E>,
) -> bool {
    match (forward, reverse) {
        (Ok(forward), Ok(reverse)) => forward || reverse,
        (Err(err), _) | (_, Err(err)) => {
            tracing::warn!("content blocked_either 关系查询失败，按 fail-closed 拒绝可见性: {err}");
            true
        }
    }
}

// ---------------------------------------------------------------------------
// 媒体闸端口：复用组合根同一个 MediaService（G04 对象归属/转码状态）
// ---------------------------------------------------------------------------

/// 内容域媒体闸：归属判定走 `MediaService::object`（对象不存在/他人均 fail-closed）。
struct ContentMediaGate {
    media: Arc<MediaService>,
}

impl MediaGate for ContentMediaGate {
    fn owns_uploaded(&self, user: &str, media_id: &str) -> bool {
        self.media
            .object(media_id)
            .map(|o| o.owner == user)
            .unwrap_or(false)
    }

    fn transcode_succeeded(&self, media_id: &str) -> bool {
        // 视频发布门禁：媒体对象状态为 ready（上传/转码完成）才放行；未知/处理中 fail-closed。
        self.media
            .object(media_id)
            .map(|o| o.status == "ready")
            .unwrap_or(false)
    }

    fn image_owned(&self, user: &str, media_id: &str) -> bool {
        self.media
            .object(media_id)
            .map(|o| o.owner == user)
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod relation_graph_tests {
    use super::blocked_either_decision;

    #[test]
    fn blocked_either_allows_only_when_both_directions_ok_and_unblocked() {
        assert!(!blocked_either_decision::<&str>(Ok(false), Ok(false)));
        assert!(blocked_either_decision::<&str>(Ok(true), Ok(false)));
        assert!(blocked_either_decision::<&str>(Ok(false), Ok(true)));
    }

    #[test]
    fn blocked_either_fails_closed_on_any_query_error() {
        // 变异守卫：旧实现 .unwrap_or(false) 会在存储故障时放行；故障必须按拉黑拒绝。
        assert!(blocked_either_decision::<&str>(Err("db down"), Ok(false)));
        assert!(blocked_either_decision::<&str>(Ok(false), Err("db down")));
        assert!(blocked_either_decision::<&str>(
            Err("db down"),
            Err("db down")
        ));
    }
}

#[cfg(test)]
mod status_sweep_gate_tests {
    use super::*;
    use wxlike_platform::{Platform, PlatformOptions};

    fn platform_with_token(token: Option<&str>) -> PlatformState {
        let opts = PlatformOptions {
            admin_token: token.map(str::to_string),
            ..PlatformOptions::default()
        };
        Arc::new(Platform::in_memory_with(opts).expect("in-memory platform"))
    }

    #[test]
    fn sweep_gate_is_closed_without_configured_admin_token() {
        let platform = platform_with_token(None);
        // 未配置 admin token：无 header 与任意 token 都必须 403（fail-closed）。
        let no_header = HeaderMap::new();
        let resp = status_sweep_admin_gate(&platform, &no_header).expect("必须拒绝");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        let mut guess = HeaderMap::new();
        guess.insert("x-admin-token", "guess".parse().unwrap());
        assert!(status_sweep_admin_gate(&platform, &guess).is_some());
    }

    #[test]
    fn sweep_gate_accepts_only_correct_admin_token() {
        let platform = platform_with_token(Some("secret-token"));

        let mut wrong = HeaderMap::new();
        wrong.insert("x-admin-token", "wrong".parse().unwrap());
        let resp = status_sweep_admin_gate(&platform, &wrong).expect("错误令牌必须拒绝");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        let mut good = HeaderMap::new();
        good.insert("x-admin-token", "secret-token".parse().unwrap());
        assert!(
            status_sweep_admin_gate(&platform, &good).is_none(),
            "正确 admin token 放行给内部/管理员调用"
        );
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
    use wxlike_platform::{Platform, PlatformOptions};

    fn test_platform() -> PlatformState {
        Platform::in_memory_with(PlatformOptions {
            session_ttl_ms: 60_000,
            pbkdf2_rounds: 1_000,
            ..Default::default()
        })
        .expect("in-memory platform")
        .shared()
    }

    fn test_content() -> Arc<Content> {
        Arc::new(
            Content::open_with_ports(
                None,
                Arc::new(wxlike_content::DenyRelations),
                Arc::new(wxlike_content::DenyMedia),
                Arc::new(wxlike_content::NoopFavoriteRevoke),
            )
            .expect("in-memory content"),
        )
    }

    fn router_with(resolver: Arc<dyn SessionResolver>) -> Router {
        let state = ContentState {
            content: test_content(),
            platform: test_platform(),
            resolver,
        };
        Router::new()
            .route("/api/v1/content/actions/{action}", post(content_action))
            .with_state(state)
    }

    /// 会话后端（DB）故障：提取器必须映射 503，绝不折叠成 401。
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
            post_action(app, "/api/v1/content/actions/moment.feed", None, "{}").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"], "UNAUTHORIZED");
    }

    #[tokio::test]
    async fn session_backend_failure_is_503_not_401() {
        let app = router_with(backend_resolver());
        let (status, body) = post_action(
            app,
            "/api/v1/content/actions/moment.feed",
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
            "/api/v1/content/actions/moment.feed",
            Some("good-token"),
            "{}",
        )
        .await;
        assert_ne!(status, StatusCode::UNAUTHORIZED);
        assert_ne!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
}
