//! M-07：管理端隐私作业端点（导出 / 注销 / 终态 / 产物）。
//!
//! 审计原文的病灶是"合规请求显示完成，但既没有导出产物、也没有真的删数据"。
//! 这里钉住的是**执行面**，不是响应措辞：
//!
//! 1. 导出：管理端发起 → 作业 `queued`；产物在 `done` 之前 409；域侧 worker
//!    真的打包后，产物原文能从管理端取回，且只含本人可见数据（不含凭据列）；
//! 2. 注销：发起即撤销全部会话（旧令牌当场失效），worker 清完数据后作业 `done`，
//!    产物是每个域的清点摘要；
//! 3. 鉴权：用户令牌进不来（受众分离）；别人的作业是 404（作业 id 不是探测面）。
//!
//! 走真 axum 路由 + 内存平台：`run_account_jobs` 直接推进 worker，状态因此确定。

mod common;

use axum::body::Body;
use axum::http::{header, HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tower::ServiceExt as _;

use wxlike_identity::{session, Audience};
use wxlike_platform::{AvatarAsset, MediaAssetError, MediaAssetPort, PlatformState};

use common::{app, call, platform, req, signup};

/// 管理端导出作业的健康内存媒体端口：zip 产物按 sha256 键存内存，
/// 供 worker `put_artifact` 与管理端产物下载 `get_artifact` 闭环
/// （真实实现由 server 组合根适配 wxlike-media）。
#[derive(Default)]
struct AdminExportAssets {
    blobs: Mutex<HashMap<String, Vec<u8>>>,
}

impl MediaAssetPort for AdminExportAssets {
    fn verify_object(
        &self,
        _owner: &str,
        _object_id: &str,
        _require_image: bool,
    ) -> Result<AvatarAsset, MediaAssetError> {
        Err(MediaAssetError::NotFound)
    }
    fn verify_avatar(
        &self,
        _owner: &str,
        _object_id: &str,
    ) -> Result<AvatarAsset, MediaAssetError> {
        Err(MediaAssetError::NotFound)
    }
    fn put_artifact(&self, key: &str, bytes: &[u8]) -> Result<u64, MediaAssetError> {
        self.blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key.to_string(), bytes.to_vec());
        Ok(bytes.len() as u64)
    }
    fn get_artifact(&self, key: &str) -> Result<Option<Vec<u8>>, MediaAssetError> {
        Ok(self
            .blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .cloned())
    }
}

fn admin_req(method: &str, path: &str, body: Option<Value>, token: &str) -> Request<Body> {
    let b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-admin-token", token)
        .header("x-admin-actor", "ops-root");
    b.body(match body {
        Some(v) => Body::from(v.to_string()),
        None => Body::empty(),
    })
    .unwrap()
}

async fn raw(app: &axum::Router, r: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
    let resp = app.clone().oneshot(r).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, headers, bytes.to_vec())
}

/// 经 identity 域签发 Admin audience 会话（与生产 adminx 的信任模型一致）。
fn admin_session(st: &PlatformState, operator_user_id: &str) -> String {
    let now = wxlike_core::types::now_ms() as i64;
    let c = st.db().lock().expect("db lock");
    let reg = wxlike_identity::device::Registration {
        platform: "desktop".to_string(),
        label: "运营后台".to_string(),
        os_version: "linux".to_string(),
        app_version: "1.0.0".to_string(),
        identity_key: "key-privacy-admin".to_string(),
    };
    wxlike_identity::device::register_with(
        &wxlike_identity::sqlport::SqliteExec(&c),
        operator_user_id,
        "device-admin01",
        &reg,
        now,
    )
    .unwrap();
    session::open(
        &c,
        operator_user_id,
        "device-admin01",
        Audience::Admin,
        600_000,
        "127.0.0.1",
        now,
    )
    .unwrap()
    .access_token
}

#[tokio::test]
async fn admin_export_produces_a_real_artifact_only_after_the_domain_finishes() {
    let st = platform();
    st.set_media_asset_port(Arc::new(AdminExportAssets::default()));
    let app = app(st.clone());
    let (alice, alice_token) = signup(&app, "alice").await;
    let (ops, _) = signup(&app, "opsadmin").await;
    let admin = admin_session(&st, &ops);

    // 1) 发起：回执是域侧作业 handle，不是"已完成"。
    let (status, view) = call(
        &app,
        admin_req(
            "POST",
            &format!("/api/admin/identity/users/{alice}/privacy/export"),
            Some(json!({"reason": "本人申请导出", "actor": "ops-root", "trace": "t-1"})),
            &admin,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["kind"], "export", "{view}");
    assert_eq!(view["status"], "queued", "{view}");
    assert_eq!(view["download_ready"], false, "{view}");
    let job = view["job_id"].as_str().unwrap().to_string();

    // 2) 还没跑：产物 409，不返回空壳。
    let (status, body) = call(
        &app,
        admin_req(
            "GET",
            &format!("/api/admin/identity/users/{alice}/privacy/jobs/{job}/artifact"),
            None,
            &admin,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // 3) worker 真的打包。
    assert_eq!(st.run_account_jobs().await.unwrap(), 1);
    let (status, done) = call(
        &app,
        admin_req(
            "GET",
            &format!("/api/admin/identity/users/{alice}/privacy/jobs/{job}"),
            None,
            &admin,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["download_ready"], true, "{done}");
    assert!(done["bytes"].as_i64().unwrap() > 0, "{done}");

    // 4) 产物原文：就是这个人的导出文档；凭据列不许出现。
    let (status, headers, bytes) = raw(
        &app,
        admin_req(
            "GET",
            &format!("/api/admin/identity/users/{alice}/privacy/jobs/{job}/artifact"),
            None,
            &admin,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        headers.get(header::CONTENT_TYPE).unwrap(),
        "application/json"
    );
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["user_id"], alice, "{doc}");
    assert!(doc["scopes"].is_array(), "{doc}");
    let text = String::from_utf8_lossy(&bytes).to_lowercase();
    for leak in ["password", "password_hash", "token", "secret"] {
        assert!(!text.contains(leak), "导出泄漏了 {leak}");
    }

    // 5) 别人的作业：404（作业 id 不是存在性探测面）。
    let (bob, _) = signup(&app, "bob").await;
    let (status, _) = call(
        &app,
        admin_req(
            "GET",
            &format!("/api/admin/identity/users/{bob}/privacy/jobs/{job}"),
            None,
            &admin,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 6) 普通用户令牌进不来（受众分离）。
    let (status, _) = call(
        &app,
        req(
            "GET",
            &format!("/api/admin/identity/users/{alice}/privacy/jobs/{job}"),
            None,
            Some(&alice_token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn admin_delete_revokes_sessions_and_reports_purge_counts_only_when_done() {
    let st = platform();
    // #684：本用例验证管理端注销 worker 的终态与清点摘要，显式注入零余额闸表示钱包已结清。
    common::inject_zero_funds_gate(&st);
    let app = app(st.clone());
    let (bob, bob_token) = signup(&app, "bobdel").await;
    let (ops, _) = signup(&app, "opsadmin2").await;
    let admin = admin_session(&st, &ops);

    // 发起注销：当场撤销全部会话。
    let (status, view) = call(
        &app,
        admin_req(
            "POST",
            &format!("/api/admin/identity/users/{bob}/privacy/delete"),
            Some(json!({"reason": "本人注销", "actor": "ops-root", "trace": "t-2"})),
            &admin,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["kind"], "delete", "{view}");
    assert!(view["revoked_sessions"].as_u64().unwrap() >= 1, "{view}");
    let job = view["job_id"].as_str().unwrap().to_string();

    // 旧令牌当场失效（不等清理跑完）。
    let (status, _) = call(&app, req("GET", "/api/preferences", None, Some(&bob_token))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 清理前没有产物。
    let (status, body) = call(
        &app,
        admin_req(
            "GET",
            &format!("/api/admin/identity/users/{bob}/privacy/jobs/{job}/artifact"),
            None,
            &admin,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // worker 清数据 → done + 每域清点摘要。
    assert_eq!(st.run_account_jobs().await.unwrap(), 1);
    let (status, done) = call(
        &app,
        admin_req(
            "GET",
            &format!("/api/admin/identity/users/{bob}/privacy/jobs/{job}"),
            None,
            &admin,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "done", "{done}");

    let (status, _, bytes) = raw(
        &app,
        admin_req(
            "GET",
            &format!("/api/admin/identity/users/{bob}/privacy/jobs/{job}/artifact"),
            None,
            &admin,
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let summary: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(summary.is_array(), "注销产物是每域清点摘要: {summary}");
}

#[tokio::test]
async fn admin_privacy_endpoints_refuse_a_non_admin_operator() {
    let st = platform();
    let app = app(st.clone());
    let (carol, token) = signup(&app, "carol").await;

    // 拿用户令牌冒充 x-admin-token：受众不对，401。
    let (status, body) = call(
        &app,
        admin_req(
            "POST",
            &format!("/api/admin/identity/users/{carol}/privacy/export"),
            Some(json!({"reason": "试试", "actor": "carol", "trace": "t-3"})),
            &token,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(
        st.run_account_jobs().await.unwrap() == 0,
        "拒绝时不该排作业"
    );
}
