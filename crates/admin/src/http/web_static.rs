//! G14 管理台 SPA 静态托管（`apps/admin/dist`）与 SPA fallback。
//!
//! 路由职责（与 `http/mod.rs` 的 `App::router` 对应）：
//!
//! * `GET /`：配置了 `web_dir` 且 `index.html` 可读 → 返回 SPA 入口；
//!   `web_dir == None`（未启用 SPA）→ 保留 D1 内置旧版内联页（`health::page`），
//!   旧行为不破坏；显式配置了目录但缺失/缺入口 → **503 `ADMIN_WEB_DIR_MISSING`**，
//!   不 panic、不假装托管成功。
//! * `GET /assets/{*path}`：只读静态文件，拦截绝对路径与 `..` 穿越；文件缺失 404。
//! * 未被显式路由命中的请求进 [`fallback`]：
//!   - `/api/*`（含 `/api`）→ JSON 404 `ADMIN_API_NOT_FOUND`，**绝不回退成 index.html**；
//!   - 其余非 `/api` 路径 → SPA `index.html`（history 深链回退；前端实际用 HashRouter，
//!     浏览器不会发起服务端深链，这里是给直连/刷新与验收用的）。
//!
//! 鉴权边界：`/` 与 `/assets/*` 在 [`crate::auth::is_public`] 放行（登录页要能加载
//! JS/CSS，且这些产物不含管理数据）；其余非 api 深链仍在 `auth::gate` 之后，
//! 由带凭据的客户端访问。`/api/*` 一律在门后，未知 `/api` 路径带凭据到达本 fallback
//! 时给 JSON 404（未带凭据先被 gate 拦成 401，同样不是 index.html）。

use std::path::{Component, Path, PathBuf};

use axum::extract::{Path as AxPath, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use tokio::fs;

use super::Shared;

/// 目录缺失/入口缺失的机器可读错误码（任务要求的明确 503 标识）。
pub(super) const MISSING_CODE: &str = "ADMIN_WEB_DIR_MISSING";

fn missing_dir_response(dir: &Path) -> Response {
    let body = json!({
        "error": format!(
            "{MISSING_CODE}: 前端构建目录不存在或缺少 index.html：{}。\
             请先在 apps/admin 执行 `npm run build`，或设置 WXLIKE_ADMIN_WEB_DIR 指向 dist 目录。",
            dir.display()
        ),
        "code": MISSING_CODE,
    });
    (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response()
}

fn api_not_found(path: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({
            "error": "接口不存在",
            "code": "ADMIN_API_NOT_FOUND",
            "path": path,
        })),
    )
        .into_response()
}

fn web_disabled(path: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({
            "error": "前端静态目录未启用（未配置 WXLIKE_ADMIN_WEB_DIR 且仓库内无 apps/admin/dist）",
            "code": "ADMIN_WEB_DISABLED",
            "path": path,
        })),
    )
        .into_response()
}

/// 读 `index.html`；读不到（目录在但入口缺失/权限问题）返回 `None`，由调用方折成 503。
async fn serve_index(dir: &Path) -> Option<Response> {
    match fs::read(dir.join("index.html")).await {
        Ok(bytes) => Some(
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                bytes,
            )
                .into_response(),
        ),
        Err(_) => None,
    }
}

fn content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// `GET /`：SPA 入口优先；未启用时保留 D1 旧内联页；显式配置缺失 → 503。
pub(super) async fn root(State(app): State<Shared>) -> Response {
    let Some(dir) = app.web_dir() else {
        // 未配置 SPA：旧行为（内联单页）原样保留。
        return super::health::page().await;
    };
    if !dir.is_dir() {
        return missing_dir_response(dir);
    }
    match serve_index(dir).await {
        Some(resp) => resp,
        None => missing_dir_response(dir),
    }
}

/// `GET /assets/{*path}`：构建产物只读服务。
pub(super) async fn assets(State(app): State<Shared>, AxPath(rest): AxPath<String>) -> Response {
    let Some(dir) = app.web_dir() else {
        return web_disabled(&format!("/assets/{rest}"));
    };
    if !dir.is_dir() {
        return missing_dir_response(dir);
    }
    // axum 已剥掉 `/assets` 前缀与前导斜杠；这里再拦绝对路径/父目录/Windows 前缀，
    // 杜绝 `/assets/../../etc/passwd` 之类穿越。URL `/assets/<rest>` 对应磁盘
    // `dist/assets/<rest>`（Vite 产物就在 dist/assets/ 下），所以拼回 `assets` 前缀。
    let rest_path = PathBuf::from(&rest);
    if rest_path.is_absolute()
        || rest_path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "非法静态资源路径", "code": "ADMIN_BAD_ASSET_PATH"})),
        )
            .into_response();
    }
    let file = dir.join("assets").join(&rest_path);
    match fs::read(&file).await {
        Ok(bytes) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, content_type(&file))],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": "静态资源不存在",
                "code": "ADMIN_ASSET_NOT_FOUND",
                "path": rest,
            })),
        )
            .into_response(),
    }
}

/// 未命中路由的兜底：`/api/*` 给 JSON 404；非 `/api` 回 SPA 入口。
pub(super) async fn fallback(
    State(app): State<Shared>,
    request: axum::extract::Request,
) -> Response {
    let path = request.uri().path().to_string();
    if path == "/api" || path.starts_with("/api/") {
        return api_not_found(&path);
    }
    let Some(dir) = app.web_dir() else {
        return web_disabled(&path);
    };
    if !dir.is_dir() {
        return missing_dir_response(dir);
    }
    match serve_index(dir).await {
        Some(resp) => resp,
        None => missing_dir_response(dir),
    }
}
