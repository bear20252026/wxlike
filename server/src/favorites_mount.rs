//! G05 收藏域挂载：`POST /api/v1/favorites/actions/{action}` 转发
//! `wxlike_favorites::http::dispatch`（收藏/笔记/表情包）。
//!
//! 鉴权：平台会话 actor；收藏前的对象可见性权威端口 `ObjectAuthority` 用内容域
//! `ContentObjectAuthority`（复用同一个 `Arc<Content>`，走内容读时可见性裁决）；
//! 媒体端口 `MediaAuthority` 用 server 侧 `FavoritesMediaAuthority`，复用组合根
//! 同一个 `Arc<MediaService>`，提供本人图片归属与**真实字节大小**（表情包 5MiB 上限）。
//!
//! 持久化：与 content 共用同一个 G05 SQLite 文件（`shared_db`），使内容删帖事务能经
//! `revoke_object_on_conn` 在同一连接上撤对象收藏；content 降级内存时 favorites 也用内存库。
//! 读接口（收藏列表/笔记）由域内按 actor 过滤，不返回他人收藏。

use std::path::Path as FsPath;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use wxlike_content::Content;
use wxlike_content::ContentObjectAuthority;
use wxlike_favorites::http::dispatch;
use wxlike_favorites::{Favorites, MediaAuthority};
use wxlike_media::MediaService;
use wxlike_platform::PlatformState;

use crate::mount_common::{actor_or_response, err_response, parse_json};

#[derive(Clone)]
struct FavoritesState {
    favorites: Arc<Favorites>,
    platform: PlatformState,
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
    let base = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    matches!(
        base.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

/// 装配收藏域路由。`shared_db` 为 content/favorites 共用的持久化文件；`None` 表示
/// content 已降级内存，favorites 同样用内存库。返回路由与 `Arc<Favorites>`（供组合根
/// 晚绑定到 content 的撤权端口）。
pub(crate) fn assemble(
    platform: &PlatformState,
    shared_db: Option<&FsPath>,
    content: Arc<Content>,
    media: Arc<MediaService>,
) -> anyhow::Result<(Router, Arc<Favorites>)> {
    let media_auth = Arc::new(FavoritesMediaAuthority { media });
    let object_auth = Arc::new(ContentObjectAuthority::new(content));

    let favorites = Arc::new(match shared_db {
        Some(path) => {
            let path_str = path.to_string_lossy();
            Favorites::open(Some(path_str.as_ref()), media_auth, object_auth)?
        }
        None => Favorites::open(None, media_auth, object_auth)?,
    });

    let state = FavoritesState {
        favorites: favorites.clone(),
        platform: platform.clone(),
    };
    let router = Router::new()
        .route("/api/v1/favorites/actions/{action}", post(favorites_action))
        .with_state(state);
    Ok((router, favorites))
}

/// `POST /api/v1/favorites/actions/{action}`：会话鉴权 + 域 dispatch。
async fn favorites_action(
    State(state): State<FavoritesState>,
    Path(action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers) {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };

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
