//! WP-04 A1 + A4: group model, permissions, member cap, idempotent adds,
//! membership-cache invalidation, and the system envelopes group ops emit.

// 根文件位于 tests/groups/main.rs；由 crates/platform/tests/groups.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

#[path = "../common/mod.rs"]
mod common;

use axum::http::StatusCode;

use common::{app, call, platform, req, signup, PlatformRelExt, Recorder};

use serde_json::json;

use std::sync::Arc;

use wxlike_core::MsgKind;

use wxlike_platform::storage::params;
use wxlike_platform::PlatformState;

async fn mk_app() -> (PlatformState, axum::Router, Recorder) {
    let state = platform();
    let rec = Recorder::new();
    state.set_event_sink(Arc::new(rec.clone()));
    let router = app(state.clone());
    (state, router, rec)
}

async fn create(app: &axum::Router, token: &str, name: &str, members: &[String]) -> String {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": name, "member_ids": members})),
            Some(token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create group: {body}");
    body["group_id"].as_str().unwrap().to_string()
}

async fn roster(app: &axum::Router, token: &str, group: &str) -> Vec<(String, String)> {
    let (_, body) = call(
        app,
        req("GET", &format!("/api/groups/{group}"), None, Some(token)),
    )
    .await;
    body["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["user_id"].as_str().unwrap().to_string(),
                m["role"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

async fn add_with_key(
    app: &axum::Router,
    token: &str,
    gid: &str,
    user_ids: Vec<String>,
    key: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut r = req(
        "POST",
        &format!("/api/groups/{gid}/members"),
        Some(json!({ "user_ids": user_ids })),
        Some(token),
    );
    if let Some(k) = key {
        r.headers_mut()
            .insert("idempotency-key", k.parse().unwrap());
    }
    call(app, r).await
}

async fn members_page(app: &axum::Router, token: &str, path: String) -> Vec<String> {
    let (s, b) = call(app, req("GET", &path, None, Some(token))).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    b.as_array()
        .unwrap()
        .iter()
        .map(|m| m["user_id"].as_str().unwrap().to_string())
        .collect()
}

/// Grants a role directly: WP-04's contract has no promotion endpoint, but the
/// permission checks for `admin` are still under test.
async fn promote(state: &PlatformState, group: &str, user: &str, role: &str) {
    {
        let c = state.db().acquire();
        c.execute(
            "UPDATE group_members SET role = ?3 WHERE group_id = ?1 AND user_id = ?2",
            params![group, user, role],
        )
        .await
        .unwrap();
    }
    state.invalidate_group(group);
}

/// The owner's own user id, read back from the roster so the assertion does not
/// depend on which row is which by position.
fn alice_id(view: &serde_json::Value) -> String {
    view["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"].as_str() == Some("owner"))
        .map(|m| m["user_id"].as_str().unwrap().to_string())
        .unwrap_or_default()
}

/// Seeds many users directly: the cap is under test, not registration.
async fn seed_users(state: &PlatformState, prefix: &str, count: usize) -> Vec<String> {
    let ids: Vec<String> = (0..count).map(|i| format!("{prefix}{i:04}")).collect();
    {
        let c = state.db().acquire();
        for id in &ids {
            c.execute(
                "INSERT INTO users(id, name, pw_salt, pw_hash, pw_rounds, avatar, signature, created_at)
                 VALUES(?1, ?1, 'x', 'x', 1, '', '', 0)",
                params![id],
            )
            .await
            .unwrap();
        }
    }
    ids
}

mod admins;
mod cache_idempotency_paging;
mod convergence;
mod create_membership;
mod cross_node_cache;
mod leave_remark;
mod mentions;
mod qr_joinability;
mod query_auth;
mod rename;
mod roles_permissions;
