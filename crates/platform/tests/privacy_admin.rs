//! M-07：嵌入式 admin 隐私作业直调面的验收（导出 / 注销 / 终态 / 产物）。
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
//! 走嵌入式 admin 的 `AdminOpsDesk` 进程内直调面；公网 `/api/admin/identity/*`
//! 已退役。内存平台 + `run_account_jobs` 直接推进 worker，状态因此确定。

mod common;

use axum::http::StatusCode;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use wxlike_identity::{session, Audience};
use wxlike_platform::{AdminOpsDesk, AvatarAsset, MediaAssetError, MediaAssetPort, PlatformState};

use common::{app, call, platform, req, signup};

/// 管理端导出作业的健康内存媒体端口：zip 产物按 sha256 键存内存，
/// 供 worker `put_artifact` 与管理端产物下载 `get_artifact` 闭环
/// （真实实现由 server 组合根适配 wxlike-media）。
#[derive(Default)]
struct AdminExportAssets {
    blobs: Mutex<HashMap<String, Vec<u8>>>,
}

#[async_trait::async_trait]
impl MediaAssetPort for AdminExportAssets {
    async fn verify_object(
        &self,
        _owner: &str,
        _object_id: &str,
        _require_image: bool,
    ) -> Result<AvatarAsset, MediaAssetError> {
        Err(MediaAssetError::NotFound)
    }
    async fn verify_avatar(
        &self,
        _owner: &str,
        _object_id: &str,
    ) -> Result<AvatarAsset, MediaAssetError> {
        Err(MediaAssetError::NotFound)
    }
    async fn put_artifact(&self, key: &str, bytes: &[u8]) -> Result<u64, MediaAssetError> {
        self.blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key.to_string(), bytes.to_vec());
        Ok(bytes.len() as u64)
    }
    async fn get_artifact(&self, key: &str) -> Result<Option<Vec<u8>>, MediaAssetError> {
        Ok(self
            .blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .cloned())
    }
}

/// 经 identity 域签发 Admin audience 会话（与生产 adminx 的信任模型一致）。
async fn admin_session(st: &PlatformState, operator_user_id: &str) -> String {
    let now = wxlike_core::types::now_ms() as i64;
    let c = st.db().acquire();
    let reg = wxlike_identity::device::Registration {
        platform: "desktop".to_string(),
        label: "运营后台".to_string(),
        os_version: "linux".to_string(),
        app_version: "1.0.0".to_string(),
        identity_key: "key-privacy-admin".to_string(),
    };
    wxlike_identity::device::register_with(&c, operator_user_id, "device-admin01", &reg, now)
        .await
        .unwrap();
    session::open_tx_with(
        &c,
        &session::SessionOpenInput {
            user_id: operator_user_id,
            device_id: "device-admin01",
            audience: Audience::Admin,
            ttl_ms: 600_000,
            ip: "127.0.0.1",
            now,
            features: session::Features::empty(),
        },
    )
    .await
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
    let admin = admin_session(&st, &ops).await;

    // 1) 发起：回执是域侧作业 handle，不是"已完成"。
    let view = st
        .admin_privacy_start_direct(&admin, &alice, "export", "ops-root", "本人申请导出", "t-1")
        .await
        .expect("start export");
    assert_eq!(view["kind"], "export", "{view}");
    assert_eq!(view["status"], "queued", "{view}");
    assert_eq!(view["download_ready"], false, "{view}");
    let job = view["job_id"].as_str().unwrap().to_string();

    // 2) 还没跑：产物 409，不返回空壳。
    let err = st
        .admin_privacy_artifact_direct(&admin, &alice, &job)
        .await
        .expect_err("artifact before worker must fail");
    assert_eq!(err.status, StatusCode::CONFLICT, "{err:?}");

    // 3) worker 真的打包。
    assert_eq!(st.run_account_jobs().await.unwrap(), 1);
    let done = st
        .admin_privacy_job_direct(&admin, &alice, &job)
        .await
        .expect("privacy job view");
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["download_ready"], true, "{done}");
    assert!(done["bytes"].as_i64().unwrap() > 0, "{done}");

    // 4) 产物原文：就是这个人的导出文档；凭据列不许出现。
    let bytes = st
        .admin_privacy_artifact_direct(&admin, &alice, &job)
        .await
        .expect("privacy artifact");
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["user_id"], alice, "{doc}");
    assert!(doc["scopes"].is_array(), "{doc}");
    let text = String::from_utf8_lossy(&bytes).to_lowercase();
    for leak in ["password", "password_hash", "token", "secret"] {
        assert!(!text.contains(leak), "导出泄漏了 {leak}");
    }

    // 5) 别人的作业：404（作业 id 不是存在性探测面）。
    let (bob, _) = signup(&app, "bob").await;
    let err = st
        .admin_privacy_job_direct(&admin, &bob, &job)
        .await
        .expect_err("other user's job must 404");
    assert_eq!(err.status, StatusCode::NOT_FOUND);

    // 6) 普通用户令牌进不来（受众分离）。
    let err = st
        .admin_privacy_job_direct(&alice_token, &alice, &job)
        .await
        .expect_err("user token must be rejected");
    assert_eq!(err.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn admin_delete_revokes_sessions_and_reports_purge_counts_only_when_done() {
    let st = platform();
    // #684：本用例验证管理端注销 worker 的终态与清点摘要，显式注入零余额闸表示钱包已结清。
    common::inject_zero_funds_gate(&st);
    let app = app(st.clone());
    let (bob, bob_token) = signup(&app, "bobdel").await;
    let (ops, _) = signup(&app, "opsadmin2").await;
    let admin = admin_session(&st, &ops).await;

    // 发起注销：当场撤销全部会话。
    let view = st
        .admin_privacy_start_direct(&admin, &bob, "delete", "ops-root", "本人注销", "t-2")
        .await
        .expect("start delete");
    assert_eq!(view["kind"], "delete", "{view}");
    assert!(view["revoked_sessions"].as_u64().unwrap() >= 1, "{view}");
    let job = view["job_id"].as_str().unwrap().to_string();

    // 旧令牌当场失效（不等清理跑完）。
    let (status, _) = call(&app, req("GET", "/api/preferences", None, Some(&bob_token))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 清理前没有产物。
    let err = st
        .admin_privacy_artifact_direct(&admin, &bob, &job)
        .await
        .expect_err("artifact before worker must fail");
    assert_eq!(err.status, StatusCode::CONFLICT, "{err:?}");

    // worker 清数据 → done + 每域清点摘要。
    assert_eq!(st.run_account_jobs().await.unwrap(), 1);
    let done = st
        .admin_privacy_job_direct(&admin, &bob, &job)
        .await
        .expect("privacy job view");
    assert_eq!(done["status"], "done", "{done}");

    let bytes = st
        .admin_privacy_artifact_direct(&admin, &bob, &job)
        .await
        .expect("delete summary artifact");
    let summary: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(summary.is_array(), "注销产物是每域清点摘要: {summary}");
}

#[tokio::test]
async fn admin_privacy_endpoints_refuse_a_non_admin_operator() {
    let st = platform();
    let app = app(st.clone());
    let (carol, token) = signup(&app, "carol").await;

    // 拿用户令牌冒充管理端令牌：受众不对，401。
    let err = st
        .admin_privacy_start_direct(&token, &carol, "export", "carol", "试试", "t-3")
        .await
        .expect_err("user token must be rejected");
    assert_eq!(err.status, StatusCode::UNAUTHORIZED, "{err:?}");
    assert!(
        st.run_account_jobs().await.unwrap() == 0,
        "拒绝时不该排作业"
    );
}
