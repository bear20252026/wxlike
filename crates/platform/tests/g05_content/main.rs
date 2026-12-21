//! G05 验收：朋友圈 / 文章订阅 / 收藏笔记表情 / 视频号 / 检索与通知 / 状态。
//!
//! 全部用真实 SQLite 域与真实 HTTP 路由；没有 mock。媒体行由测试直接落库
//! （等价于已上传），视频转码回调走真实 `/api/video/callback`。

// 根文件位于 tests/g05_content/main.rs，共享夹具仍在 tests/common/mod.rs。
#[path = "../common/mod.rs"]
mod common;

use axum::http::StatusCode;

use common::{app, call, req, signup};

use rusqlite::params;

use serde_json::json;

use wxlike_platform::{AccountSessions, Platform, PlatformOptions, PlatformState, StatusOps};

async fn scene() -> (PlatformState, axum::Router) {
    let state = common::platform();
    let router = app(state.clone());
    (state, router)
}

async fn scene_with_video_token() -> (PlatformState, axum::Router) {
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        video_callback_token: Some("video-token".into()),
        ..Default::default()
    };
    let state = Platform::in_memory_with(opts).unwrap().shared();
    let router = Platform::router(state.clone());
    (state, router)
}

fn media_id(n: u64) -> String {
    format!("{:064x}", n)
}

fn seed_media(state: &PlatformState, id: &str, uploader: &str, content_type: &str, size: u64) {
    state
        .db()
        .lock()
        .expect("db lock")
        .execute(
            "INSERT OR IGNORE INTO media(id, size, content_type, uploader, has_thumb, created_at)
             VALUES(?1, ?2, ?3, ?4, 0, 0)",
            params![id, size as i64, content_type, uploader],
        )
        .unwrap();
}

async fn befriend(app: &axum::Router, at: &str, target: &str, target_token: &str) {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_user_id": target})),
            Some(at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap();
    let (status, body) = call(
        app,
        req(
            "POST",
            &format!("/api/friends/requests/{id}/accept"),
            None,
            Some(target_token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn ok(app: &axum::Router, r: axum::http::Request<axum::body::Body>) -> serde_json::Value {
    let (status, body) = call(app, r).await;
    assert!(status.is_success(), "{status}: {body}");
    body
}

// #682 PR2.4：moments_articles / notes_stickers / videos_search 三个子模块随旧
// /api/moments、/api/articles、/api/notes、/api/stickers、/api/videos、/api/search/*
// 路由一并删除；有效断言已等价迁入 crates/features/content/tests/legacy_platform_parity.rs
// （SQLite action 真实接线）与既有 postgres_* 真 PG 测试。status_scopes 保留
// （旧 /api/statuses 路由仍在 platform status 模块，仅解耦已删 repo）。
mod status_scopes;
