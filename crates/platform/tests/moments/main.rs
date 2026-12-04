//! WP-07 A1 + A2: publishing, visibility (read-time), likes, comment tree,
//! author-only delete, and the descending feed cursor.

// 根文件位于 tests/moments/main.rs；由 crates/platform/tests/moments.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

#[path = "../common/mod.rs"]
mod common;

use axum::http::StatusCode;

use common::{app, call, req, signup};

use serde_json::json;

use wxlike_platform::PlatformState;

async fn scene() -> (PlatformState, axum::Router) {
    let state = common::platform();
    let router = app(state.clone());
    (state, router)
}

/// Media ids must exist (WP-05) before a moment can reference them.
async fn seed_media(state: &PlatformState, count: usize) -> Vec<String> {
    let ids: Vec<String> = (0..count)
        .map(|i| {
            let mut s = String::new();
            for d in 0..64 {
                s.push(char::from(b'0' + ((i * 7 + d * 3) % 10) as u8));
            }
            s
        })
        .collect();
    {
        let c = state.db().lock().expect("db lock");
        for id in &ids {
            c.execute(
                "INSERT OR IGNORE INTO media(id, size, content_type, uploader, has_thumb, created_at)
                 VALUES(?1, 10, 'image/png', 'seeder', 0, 0)",
                rusqlite::params![id],
            )
            .unwrap();
        }
    }
    ids
}

async fn publish(
    app: &axum::Router,
    token: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    call(app, req("POST", "/api/moments", Some(body), Some(token))).await
}

async fn detail(app: &axum::Router, token: &str, id: &str) -> (StatusCode, serde_json::Value) {
    call(
        app,
        req("GET", &format!("/api/moments/{id}"), None, Some(token)),
    )
    .await
}

async fn feed(app: &axum::Router, token: &str, query: &str) -> serde_json::Value {
    let (status, body) = call(
        app,
        req(
            "GET",
            &format!("/api/moments/feed{query}"),
            None,
            Some(token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// alice + bob become mutual friends through the WP-02 endpoints.
async fn befriend(app: &axum::Router, at: &str, bob_id: &str) -> String {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_user_id": bob_id})),
            Some(at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["id"].as_str().unwrap().to_string()
}

mod feed_auth;
mod likes_comments;
mod publish_media;
mod visibility_friends;
