//! G14 前端静态托管 + SPA fallback 的真实路由 harness。
//!
//! 不依赖平台 HTTP 进程：用 `common::platform` 建真迁移平台库、`App::assemble`
//! 起真实 `App::router()`（含 gate、安全头、fallback），dist 用临时目录伪造。
//! 覆盖任务要求的三条：
//!   1. `GET /` → index.html；
//!   2. `GET /some/spa/route` → SPA fallback 回 index.html（带只读静态令牌过 gate；
//!      前端实际用 HashRouter，浏览器不会发起服务端深链）；
//!   3. `GET /api/nonexistent` → JSON 404（`ADMIN_API_NOT_FOUND`），不是 index.html。
//!
//! 另覆盖：缺目录 503 `ADMIN_WEB_DIR_MISSING`、未配置时旧内联页保留、`/assets` 公开。

#[path = "common/mod.rs"]
mod common;

use axum::http::StatusCode;
use wxlike_admin::{AccountStore, App, PlatformRead};

/// 建一个带真迁移平台库 + adminx 库的 App，`web_dir` 由用例指定。
fn build_app(dir: &common::TempDir, web_dir: Option<std::path::PathBuf>) -> std::sync::Arc<App> {
    let pdb = dir.join("wxlike.db");
    common::platform(&pdb); // 真迁移建出平台库表
    let adb = dir.join("adminx.db");
    let read = PlatformRead::open(&pdb).expect("只读打开平台库");
    let accounts = AccountStore::open(&adb).unwrap();
    let mut cfg = common::cfg(pdb, adb, "http://127.0.0.1:1".into());
    cfg.web_dir = web_dir;
    App::assemble(read, accounts, cfg).expect("装配 adminx")
}

fn write_dist(dir: &common::TempDir) -> std::path::PathBuf {
    let web = dir.join("dist");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(
        web.join("index.html"),
        "<!doctype html><title>SPA-MARKER</title>",
    )
    .unwrap();
    std::fs::write(web.join("assets/app.js"), "console.log('asset')").unwrap();
    web
}

#[tokio::test]
async fn spa_served_deep_link_fallback_and_api_404_is_json() {
    let dir = common::TempDir::create("g14-web-ok");
    let web = write_dist(&dir);
    let app = build_app(&dir, Some(web));
    let router = app.router();

    // 1) GET / 无凭据（公开面）→ SPA index.html
    let (status, body) = common::call(&router, common::req("GET", "/", None, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let html = body.as_str().expect("/ 必须返回 HTML 字符串");
    assert!(
        html.contains("SPA-MARKER"),
        "/ 应返回 dist/index.html：{html}"
    );

    // /assets/* 公开可读（登录页加载 JS 时还没有会话）
    let (status, body) =
        common::call(&router, common::req("GET", "/assets/app.js", None, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.as_str().unwrap_or("").contains("console.log"),
        "/assets/app.js 应原样返回"
    );

    // 2) 非 /api 深链：带只读静态令牌过 gate → SPA fallback 回 index.html
    let (status, body) = common::call(
        &router,
        common::req("GET", "/some/spa/route", None, Some(common::ADMIN_TOKEN)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.as_str().unwrap_or("").contains("SPA-MARKER"),
        "SPA fallback 必须回 index.html：{body}"
    );

    // 3) /api 未命中：带令牌到达 fallback → JSON 404，绝不是 index.html
    let (status, body) = common::call(
        &router,
        common::req("GET", "/api/nonexistent", None, Some(common::ADMIN_TOKEN)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert!(body.is_object(), "/api 404 必须是 JSON 对象：{body}");
    assert_eq!(body["code"], "ADMIN_API_NOT_FOUND");
    assert!(
        !body.to_string().contains("SPA-MARKER"),
        "/api 404 不能回退成 index.html"
    );
}

#[tokio::test]
async fn missing_web_dir_returns_503_with_code_and_never_panics() {
    let dir = common::TempDir::create("g14-web-missing");
    let missing = dir.join("does-not-exist");
    let app = build_app(&dir, Some(missing.clone()));
    let router = app.router();

    // 显式配置但目录缺失：/ 与 /assets 都给 503 + 机器可读 code。
    let (status, body) = common::call(&router, common::req("GET", "/", None, None)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "ADMIN_WEB_DIR_MISSING");
    assert!(
        body["error"]
            .as_str()
            .unwrap_or("")
            .contains(&missing.display().to_string()),
        "503 消息要带解析到的路径，便于排查：{body}"
    );

    let (status, body) =
        common::call(&router, common::req("GET", "/assets/x.js", None, None)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["code"], "ADMIN_WEB_DIR_MISSING");

    // /api 不受静态目录缺失影响：未知 api 带令牌仍是 JSON 404（不是 503/index）。
    let (status, body) = common::call(
        &router,
        common::req("GET", "/api/nope", None, Some(common::ADMIN_TOKEN)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["code"], "ADMIN_API_NOT_FOUND");
}

#[tokio::test]
async fn no_web_dir_keeps_legacy_inline_page_at_root() {
    let dir = common::TempDir::create("g14-web-legacy");
    let app = build_app(&dir, None);
    let router = app.router();

    // 未配置 SPA：`/` 必须仍是 D1 旧内联页（旧行为不破坏）。
    let (status, body) = common::call(&router, common::req("GET", "/", None, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let html = body.as_str().expect("/ 必须返回 HTML");
    assert!(html.contains("运营后台 adminx"), "旧内联页必须保留：{html}");
    assert!(
        !html.contains("SPA-MARKER"),
        "未配置 dist 时不应出现 SPA 标记"
    );
}
