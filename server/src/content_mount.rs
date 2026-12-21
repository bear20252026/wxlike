//! G05 内容域挂载：`POST /api/v1/content/actions/{action}` 转发
//! `wxlike_content::http::dispatch`（朋友圈/相册/文章/视频号/状态/通知）。
//!
//! 鉴权：`wxlike_api::UserSession` 提取器（#682 PR2.2 起统一鉴权脊柱），viewer 只来自
//! 令牌解析出的可信主体；会话后端故障由提取器映射 503（不折叠成 401），未登录/无效令牌 401。
//! 域内做读时可见性过滤（作者本人/好友/分组/双向拉黑/删除态），服务端不把无权内容返回给调用方。
//!
//! 真实装配（G05 领域侧阻塞解除后）：
//! * 持久化走 `Content::open_with_ports`，库文件放在现有 server 数据目录下的
//!   `g05/g05.db`，与 favorites **共用同一 SQLite 文件**——内容删帖在事务内经
//!   `FavoriteRevokePort` 调 `wxlike_content::favorites::revoke_object_on_conn`，该原语在
//!   传入的内容事务连接上 `UPDATE favorites`，同文件才能落在同一事务（见 favorites
//!   crate 对 `revoke_object_on_conn` 的文档）。
//! * 关系图 `RelationGraph` 由平台库 `friends`/`blocks` 只读适配（G02 好友/分组/拉黑）；
//! * 媒体闸 `MediaGate` 复用组合根已装配的同一个 `Arc<MediaService>`（G04 对象归属/状态）；
//! * 收藏撤权端口 `FavoritesRevoke` 内部透传内容事务连接到 favorites 原语，
//!   rusqlite 错误经 `ContentError::Storage` 上抛（`?` 直接转换）。
//!
//! 启动失败语义（#682 PR2.2）：数据目录不可创建或内容库打开失败时，`assemble` 直接
//! 返回 `Err` 中止启动（`?`/anyhow context），**不再** `tracing::warn!` 后静默退回
//! `Content::in_memory()` 掩盖持久化故障；内存库只允许显式测试/演示路径使用。

use std::path::PathBuf;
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
/// + 晚绑定的收藏撤权端口 + 实际使用的持久化文件（`None` 表示降级内存）。
pub(crate) struct ContentAssembly {
    pub(crate) router: Router,
    pub(crate) content: Arc<Content>,
    pub(crate) revoke: Arc<FavoritesRevoke>,
    pub(crate) shared_db: Option<PathBuf>,
}

/// G05 content/favorites 共用的 SQLite 文件（同文件才能同事务撤对象收藏）。
pub(crate) fn g05_db_path(db_path: Option<&str>) -> PathBuf {
    crate::sidecar_dir(db_path, "g05").join("g05.db")
}

/// 装配内容域路由，并返回供 favorites/search 复用的共享句柄。
pub(crate) fn assemble(
    platform: &PlatformState,
    db_path: Option<&str>,
    media: Arc<MediaService>,
) -> anyhow::Result<ContentAssembly> {
    // 撤权端口先于 Content 构造（内部晚绑定 Favorites，打破构造期环，见类型文档）。
    let revoke = FavoritesRevoke::new();
    let relations = Arc::new(PlatformRelationGraph {
        platform: platform.clone(),
    });
    let media_gate = Arc::new(ContentMediaGate { media });

    let shared_path = g05_db_path(db_path);
    // 持久化目录/库打开失败必须中止启动（fail-fast）：不得 warn 后静默退回内存库，
    // 否则收藏撤权同事务、持久化与重启数据都被悄悄绕过（#682 PR2.2）。
    let parent = shared_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| anyhow::anyhow!("G05 content 数据目录创建失败 {}: {e}", parent.display()))?;
    let path_str = shared_path.to_string_lossy();
    // 举报工单端口：content 动作面只做可见性授权，工单落库走平台 ReportDesk（G14）。
    let report_port = Arc::new(PlatformReportAdapter {
        platform: platform.clone(),
    });
    let content = Arc::new(
        Content::open_with_ports(
            Some(path_str.as_ref()),
            relations,
            media_gate,
            revoke.clone(),
        )
        .map_err(|e| {
            anyhow::anyhow!(
                "G05 content 持久化库打开失败 {}: {e}",
                shared_path.display()
            )
        })?
        .with_report_port(report_port),
    );
    // content 已成功落盘：favorites 与它共用同一文件（同事务撤对象收藏）。
    let shared_db = Some(shared_path.clone());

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
        shared_db,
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
        conn: &rusqlite::Connection,
        kind: &str,
        source_id: &str,
    ) -> wxlike_content::Result<u64> {
        // 运行期 favorites 已 bind；读取句柄仅用于保持存活/自检，真正撤权用传入事务连接。
        let _bound = self.favorites.get();
        // rusqlite::Error 经 ContentError::Storage(#[from]) 由 `?` 直接上抛。
        Ok(wxlike_content::favorites::revoke_object_on_conn(conn, kind, source_id)? as u64)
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
