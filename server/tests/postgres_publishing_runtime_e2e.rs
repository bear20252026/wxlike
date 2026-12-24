//! #683 R2 返工 P1：发布域控制面 → 真实运行时读面端到端（PostgreSQL 优先）。
//!
//! 发布/撤回小程序版本、下架/恢复小程序与服务后，直接打组合根装配的
//! `/api/miniapps`、`/api/miniapps/{id}/releases`、`/api/services`，断言读到
//! 发布域 `publishing.*` 的真实投影（不是内存空 `Catalog` 或旧 JSON 缓存）。
//! 无 `WXLIKE_TEST_PG_URL` 时跳过；测试名以 `postgres_` 开头，由 CI PG 脚本自动发现。

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_api::AppSecrets;
use wxlike_platform::storage::PostgresPool;
use wxlike_platform::{Platform, PlatformOptions};
use wxlike_publishing::{PublishingDomain, ReleaseRecord};
use wxlike_server::{discover_mount, mini_mount};

async fn send(app: &Router, method: &str, uri: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = builder.body(Body::empty()).expect("request");
    let resp = app.clone().oneshot(req).await.expect("oneshot");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

async fn register(app: &Router, name: &str) -> String {
    let req = Request::builder()
        .method("POST")
        .uri("/api/register")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({"name": name, "password": "pw"}).to_string(),
        ))
        .expect("register request");
    let resp = app.clone().oneshot(req).await.expect("register oneshot");
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let value: Value = serde_json::from_slice(&bytes).expect("register json");
    value["token"].as_str().expect("token").to_string()
}

async fn publish_version(
    domain: &PublishingDomain,
    app_id: &str,
    version: &str,
    id: &str,
    at: i64,
) {
    domain
        .insert_release(
            &ReleaseRecord {
                id: id.to_string(),
                app_id: app_id.to_string(),
                version: version.to_string(),
                state: "draft".into(),
                signed_by: None,
                published_by: None,
                signature_digest: format!("sig-{version}"),
                created_at: at,
                updated_at: at,
            },
            &format!("idem-{id}"),
        )
        .await
        .expect("insert release");
    assert!(domain
        .transition_release(id, "draft", "signing", at + 1)
        .await
        .expect("claim sign"));
    assert!(domain
        .finish_sign(id, "pub", &format!("sig-{version}"), at + 2)
        .await
        .expect("finish sign"));
    assert!(domain
        .transition_release(id, "signed", "publishing", at + 3)
        .await
        .expect("claim publish"));
    assert!(domain
        .finish_publish(id, "pub", at + 4)
        .await
        .expect("finish publish"));
}

fn miniapp_ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["app_id"].as_str().map(str::to_string))
        .collect()
}

fn service_ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["service_id"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_publishing_drives_miniapps_and_services_runtime_reads() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    std::env::set_var("WXLIKE_SERVICE_REGION", "CN");
    let pg = PostgresPool::open(&url).expect("postgres pool");
    let sql_pool = pg.pool().clone();
    let domain = Arc::new(PublishingDomain::open_pg(sql_pool.clone()));
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let app_id = format!("pub-e2e-app-{suffix}");
    let svc_id = format!("pub-e2e-svc-{suffix}");
    let rel1 = format!("pub-e2e-rel1-{suffix}");
    let rel2 = format!("pub-e2e-rel2-{suffix}");
    let dir = std::env::temp_dir().join(format!("wxlike-pub-e2e-{suffix}"));
    let dir_str = dir.to_string_lossy().to_string();
    std::fs::create_dir_all(&dir).expect("temp sidecar dir");

    let platform = Platform::in_memory_with(PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        ..Default::default()
    })
    .expect("in-memory platform")
    .shared();
    let secrets = AppSecrets::from_env_dev_allow_missing().expect("test secrets");
    let mini = mini_mount::assemble_with_pg_and_publishing(
        &platform,
        Some(&dir_str),
        Some(url.as_str()),
        Some(Arc::clone(&domain)),
    )
    .await
    .expect("assemble mini mount with publishing");
    let catalog = discover_mount::assemble_with_publishing(
        &platform,
        Some(&dir_str),
        &secrets,
        Some(url.as_str()),
        Some(Arc::clone(&domain)),
    )
    .await
    .expect("assemble discover mount with publishing")
    .catalog;
    let app = Platform::router(platform.clone())
        .merge(mini)
        .merge(catalog);
    let token = register(&app, &format!("pub-e2e-{suffix}")).await;

    // 服务配置启用（CN）；发布域写控制面。
    domain
        .upsert_service(&wxlike_publishing::ServiceConfigInput {
            id: &svc_id,
            title: "运行时服务",
            category: "tools",
            regions: r#"["CN"]"#,
            enabled: true,
            key_ref: "vault://e2e/service",
            version: 1,
            at: 1_700_000_100_000,
            actor: "e2e-ops",
        })
        .await
        .expect("upsert service");
    let (st, body) = send(&app, "GET", "/api/services", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        service_ids(&body).contains(&svc_id),
        "启用服务应出现在 /api/services: {body}"
    );

    // 发布小程序 v1 → /api/miniapps + releases 真实可见。
    publish_version(&domain, &app_id, "1.0.0", &rel1, 1_700_000_100_100).await;
    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        miniapp_ids(&body).contains(&app_id),
        "发布后应出现在 /api/miniapps: {body}"
    );
    let (st, rels) = send(
        &app,
        "GET",
        &format!("/api/miniapps/{app_id}/releases"),
        Some(&token),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rels}");
    assert_eq!(rels["items"][0]["version"], json!("1.0.0"), "{rels}");

    // 下架小程序 → 两个读面都隐藏；恢复 → 重新可见。
    domain
        .set_visibility(
            "e2e-ops",
            "miniapp",
            &app_id,
            "taken_down",
            "e2e takedown",
            &format!("e2e-vis-{suffix}"),
            1_700_000_100_200,
        )
        .await
        .expect("take down miniapp");
    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        !miniapp_ids(&body).contains(&app_id),
        "下架后应隐藏: {body}"
    );
    let (st, _) = send(
        &app,
        "GET",
        &format!("/api/miniapps/{app_id}/releases"),
        Some(&token),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "下架后 releases 应 404");
    domain
        .set_visibility(
            "e2e-ops",
            "miniapp",
            &app_id,
            "approved",
            "e2e restore",
            &format!("e2e-restore-{suffix}"),
            1_700_000_100_300,
        )
        .await
        .expect("restore miniapp");
    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        miniapp_ids(&body).contains(&app_id),
        "恢复后应重新可见: {body}"
    );

    // 撤回 v1 → /api/miniapps 消失；再发 v2 → 重新可见且 latest=v2。
    assert!(domain
        .transition_release(&rel1, "published", "revoking", 1_700_000_100_400)
        .await
        .expect("claim revoke"));
    assert!(domain
        .finish_revoke(&rel1, 1_700_000_100_410)
        .await
        .expect("finish revoke"));
    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        !miniapp_ids(&body).contains(&app_id),
        "撤回后应消失: {body}"
    );
    publish_version(&domain, &app_id, "2.0.0", &rel2, 1_700_000_100_500).await;
    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let entry = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["app_id"] == json!(app_id))
        .expect("app restored after v2 publish");
    assert_eq!(entry["latest"]["version"], json!("2.0.0"), "{entry}");

    // 下架/恢复服务 → /api/services 同步变化。
    domain
        .set_visibility(
            "e2e-ops",
            "service",
            &svc_id,
            "taken_down",
            "e2e service down",
            &format!("e2e-svis-{suffix}"),
            1_700_000_100_600,
        )
        .await
        .expect("take down service");
    let (st, body) = send(&app, "GET", "/api/services", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        !service_ids(&body).contains(&svc_id),
        "下架服务应隐藏: {body}"
    );
    domain
        .set_visibility(
            "e2e-ops",
            "service",
            &svc_id,
            "approved",
            "e2e service restore",
            &format!("e2e-svrestore-{suffix}"),
            1_700_000_100_700,
        )
        .await
        .expect("restore service");
    let (st, body) = send(&app, "GET", "/api/services", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        service_ids(&body).contains(&svc_id),
        "恢复服务应重新可见: {body}"
    );

    // 清理本测试 PG 行，避免污染共享测试库。
    let _ = sqlx::query("DELETE FROM publishing.mini_release WHERE app_id=$1")
        .bind(&app_id)
        .execute(&sql_pool)
        .await;
    let _ = sqlx::query(
        "DELETE FROM publishing.runtime_visibility WHERE subject_id=$1 OR subject_id=$2",
    )
    .bind(&app_id)
    .bind(&svc_id)
    .execute(&sql_pool)
    .await;
    let _ = sqlx::query(
        "DELETE FROM publishing.visibility_command WHERE subject_id=$1 OR subject_id=$2",
    )
    .bind(&app_id)
    .bind(&svc_id)
    .execute(&sql_pool)
    .await;
    let _ = sqlx::query("DELETE FROM publishing.release_command WHERE app_id=$1")
        .bind(&app_id)
        .execute(&sql_pool)
        .await;
    let _ = sqlx::query("DELETE FROM publishing.service_config WHERE service_id=$1")
        .bind(&svc_id)
        .execute(&sql_pool)
        .await;
    let _ = std::fs::remove_dir_all(&dir);
}
