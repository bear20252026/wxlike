//! #114（G02-05）账户四面的 HTTP 面：资料、偏好 / 数据导出 / 注销。
//!
//! 全部走 `tower::oneshot` 打**真路由**（[`wxlike_platform::Platform::router`]），
//! 断言的是**可观察状态**（再查一次库/再打一次认证），不是响应里的好话：
//!
//! * 偏好写进去之后库里真的有两行、另一个用户读不到；
//! * 导出的产物里真的有这个人的数据（收藏正文、偏好值、账目），
//!   而不是一个"status = done"的空壳；
//! * 注销之后这个令牌**再也不认证**、口令也登不进来、别人的时间线里
//!   真的不再出现他的内容；
//! * 坏数据一律报错：解析不出来的作业不会被折成 `export`。
//!
//! # 卡面要求的六类用例分别落在哪
//!
//! | 类别 | 用例 |
//! |---|---|
//! | 成功 | `preferences_round_trip_…`、`export_payload_actually_contains_…`、`delete_revokes_sessions_…`、`profile_update_…` |
//! | 空结果 | `empty_results_are_reported_as_empty_not_fabricated` |
//! | 参数错误 | `preferences_refuse_unknown_keys_…`、`delete_refuses_without_confirm_or_step_up_…`、`profile_update_…`（原子性半段） |
//! | 未授权 | 上述各面的 401/404 断言 + `step_up_ticket_is_single_use_…`、`jobs_are_listed_for_the_owner_only` |
//! | 超时/断网 | `export_fails_closed_when_the_media_store_is_unreachable`（媒体仓注入） |
//! | 取消 | `cancel_stops_a_queued_export_and_never_undoes_a_deletion` |
//! | 写操作重复提交 | `export_payload_…`（同一条作业）、`preferences_sync_…`（UPSERT）、`delete_revokes_…`（409）、`profile_update_…`、`step_up_ticket_…`（单次） |
//! | 日志脱敏/最小权限 | `logs_and_audit_never_carry_personal_values_or_credentials` |
//! | 坏数据不假装 | `a_corrupt_job_row_is_an_error_not_a_fabricated_export` |

// 根文件位于 tests/account_surfaces/main.rs，共享夹具仍在 tests/common/mod.rs，
// 用 #[path] 显式指回（不新增 #[allow]，不改任何断言）。
#[path = "../common/mod.rs"]
mod common;

use axum::http::StatusCode;

use wxlike_platform::storage::params;

use serde_json::{json, Value};

use common::{app, call, inject_zero_funds_gate, platform, req, signup};

use wxlike_platform::{AuditTrail, PlatformState};

/// 读库做断言：状态以库里行为准，不以响应为准。
async fn count(st: &PlatformState, sql: &str, arg: &str) -> i64 {
    st.db()
        .acquire()
        .query_row(sql, params![arg], |r| r.get::<_, i64>(0))
        .await
        .unwrap_or_else(|e| panic!("{sql} 读不出来: {e}"))
}

async fn text(st: &PlatformState, sql: &str, arg: &str) -> String {
    st.db()
        .acquire()
        .query_row(sql, params![arg], |r| r.get::<_, String>(0))
        .await
        .unwrap_or_else(|e| panic!("{sql} 读不出来: {e}"))
}

/// 带设备的登录：注册也会建一条会话，注销要数得清。
async fn login(app: &axum::Router, name: &str, device: &str) -> (String, String, String) {
    let _ = call(
        app,
        req(
            "POST",
            "/api/register",
            Some(json!({ "name": name, "password": "pw", "device_id": device })),
            None,
        ),
    )
    .await;
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/login",
            Some(json!({
                "name": name,
                "password": "pw",
                "device_id": device,
                "device_name": "test",
            })),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login {name}: {body}");
    (
        body["user_id"].as_str().unwrap().to_string(),
        body["token"].as_str().unwrap().to_string(),
        body["refresh_token"].as_str().unwrap().to_string(),
    )
}

async fn get_prefs(app: &axum::Router, token: &str) -> (StatusCode, Value) {
    call(app, req("GET", "/api/preferences", None, Some(token))).await
}

async fn put_prefs(app: &axum::Router, token: &str, body: Value) -> (StatusCode, Value) {
    call(app, req("PUT", "/api/preferences", Some(body), Some(token))).await
}

/// 拿一张 step-up 通行证（契约 fixture `jobRequest`：导出与注销都必须持有）。
async fn step_up(app: &axum::Router, token: &str, purpose: &str) -> (StatusCode, Value) {
    call(
        app,
        req(
            "POST",
            "/api/account/step-up",
            Some(json!({ "purpose": purpose, "password": "pw" })),
            Some(token),
        ),
    )
    .await
}

/// 走完"拿证 → 申请"两步。通行证是**单次**的，所以每次申请都要重新拿一张；
/// 这条路径本身就是 `export.request` 的契约形状。
async fn request_export(app: &axum::Router, token: &str) -> (StatusCode, Value) {
    let (status, body) = step_up(app, token, "account.export").await;
    assert_eq!(status, StatusCode::OK, "step-up export: {body}");
    call(
        app,
        req(
            "POST",
            "/api/account/export",
            Some(json!({ "step_up_purpose": "account.export" })),
            Some(token),
        ),
    )
    .await
}

async fn request_delete(app: &axum::Router, token: &str) -> (StatusCode, Value) {
    let (status, body) = step_up(app, token, "account.delete").await;
    assert_eq!(status, StatusCode::OK, "step-up delete: {body}");
    call(
        app,
        req(
            "POST",
            "/api/account/delete",
            Some(json!({ "step_up_purpose": "account.delete", "confirm": true })),
            Some(token),
        ),
    )
    .await
}

/// 建一段好友关系（注销后的可见性断言要用"别人"的视角）。
async fn befriend(app: &axum::Router, from_tok: &str, to_uid: &str, to_tok: &str) {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({ "to_user_id": to_uid, "message": "hi" })),
            Some(from_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "friend request: {body}");
    let req_id = body["id"].as_str().unwrap().to_string();
    let (status, body) = call(
        app,
        req(
            "POST",
            &format!("/api/friends/requests/{req_id}/accept"),
            None,
            Some(to_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "accept: {body}");
}

mod delete;
mod export;
mod export_failures;
mod jobs_profile;
mod preferences;
