//! G05 内容域挂载：`POST /api/v1/content/actions/{action}` 转发
//! `wxlike_content::http::dispatch`（朋友圈/相册/文章/视频号/状态/通知）。
//!
//! 鉴权：平台会话 actor（`actor_of`），viewer 只来自令牌；域内做读时可见性过滤
//! （作者本人/好友/分组/双向拉黑/删除态），服务端不把无权内容返回给调用方。
//!
//! 真实装配（G05 领域侧阻塞解除后）：
//! * 持久化走 [`Content::open_with_ports`]，库文件放在现有 server 数据目录下的
//!   `g05/g05.db`，与 favorites **共用同一 SQLite 文件**——内容删帖在事务内经
//!   [`FavoriteRevokePort`] 调 `wxlike_favorites::revoke_object_on_conn`，该原语在
//!   传入的内容事务连接上 `UPDATE favorites`，同文件才能落在同一事务（见 favorites
//!   crate 对 `revoke_object_on_conn` 的文档）。
//! * 关系图 [`RelationGraph`] 由平台库 `friends`/`blocks` 只读适配（G02 好友/分组/拉黑）；
//! * 媒体闸 [`MediaGate`] 复用组合根已装配的同一个 `Arc<MediaService>`（G04 对象归属/状态）；
//! * 收藏撤权端口 [`FavoritesRevoke`] 内部透传内容事务连接到 favorites 原语，
//!   rusqlite 错误经 `ContentError::Storage` 上抛（`?` 直接转换）。
//!
//! 降级：数据目录不可创建或内容库打开失败时，启动日志写明原因并退回 `Content::in_memory()`
//! （fail-closed 端口默认拒绝），不静默、不伪造持久化。

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use wxlike_content::http::dispatch;
use wxlike_content::{Content, FavoriteRevokePort, MediaGate, RelationGraph};
use wxlike_favorites::Favorites;
use wxlike_media::MediaService;
use wxlike_platform::PlatformState;

use crate::mount_common::{actor_of, err_response, parse_json};

#[derive(Clone)]
struct ContentState {
    content: Arc<Content>,
    platform: PlatformState,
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
    let mut shared_db: Option<PathBuf> = None;
    let content = match std::fs::create_dir_all(
        shared_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new(".")),
    ) {
        Ok(()) => {
            let path_str = shared_path.to_string_lossy();
            match Content::open_with_ports(
                Some(path_str.as_ref()),
                relations,
                media_gate,
                revoke.clone(),
            ) {
                Ok(c) => {
                    shared_db = Some(shared_path.clone());
                    Arc::new(c)
                }
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        path = %shared_path.display(),
                        "G05 content 持久化打开失败，降级为内存库（收藏撤权同事务不可用，仅用于演示/只读环境）"
                    );
                    Arc::new(Content::in_memory()?)
                }
            }
        }
        Err(e) => {
            tracing::warn!(
                error = %e,
                path = %shared_path.display(),
                "G05 content 数据目录不可创建，降级为内存库"
            );
            Arc::new(Content::in_memory()?)
        }
    };

    let state = ContentState {
        content: content.clone(),
        platform: platform.clone(),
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

/// `POST /api/v1/content/actions/{action}`：会话鉴权 + 域 dispatch。
async fn content_action(
    State(state): State<ContentState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };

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

// ---------------------------------------------------------------------------
// 收藏撤权端口：Content 删帖事务 → favorites 同连接 UPDATE
// ---------------------------------------------------------------------------

/// Content 与 Favorites 构造期互相需要对方的 `Arc`（Content 的撤权端口 vs
/// Favorites 的内容权威端口），构成环。这里用 `OnceLock` 晚绑定打破：Content 先以
/// 本适配器构造，Favorites 建好后由组合根 [`FavoritesRevoke::bind`] 注入。
///
/// 运行期撤权仍调用 favorites 域提供的同连接原语
/// [`wxlike_favorites::revoke_object_on_conn`]：content 删帖把自己的事务连接透传进来，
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
        Ok(wxlike_favorites::revoke_object_on_conn(conn, kind, source_id)? as u64)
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
        self.platform
            .db()
            .lock()
            .ok()
            .map(|c| {
                c.query_row(
                    "SELECT 1 FROM friends \
                     WHERE (user_id=?1 AND friend_id=?2) OR (user_id=?2 AND friend_id=?1) \
                     LIMIT 1",
                    rusqlite::params![a, b],
                    |_| Ok(()),
                )
                .is_ok()
            })
            .unwrap_or(false)
    }

    fn friend_group(&self, owner: &str, friend: &str) -> Option<String> {
        let c = self.platform.db().lock().ok()?;
        c.query_row(
            "SELECT friend_group FROM friends WHERE user_id=?1 AND friend_id=?2 LIMIT 1",
            rusqlite::params![owner, friend],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .filter(|s| !s.is_empty())
    }

    fn blocked_either(&self, a: &str, b: &str) -> bool {
        self.platform
            .db()
            .lock()
            .ok()
            .map(|c| {
                c.query_row(
                    "SELECT 1 FROM blocks \
                     WHERE (user_id=?1 AND blocked_id=?2) OR (user_id=?2 AND blocked_id=?1) \
                     LIMIT 1",
                    rusqlite::params![a, b],
                    |_| Ok(()),
                )
                .is_ok()
            })
            .unwrap_or(false)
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
