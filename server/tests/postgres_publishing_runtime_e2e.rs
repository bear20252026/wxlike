//! #683 R2 返工 P1：管理面 PublishingService → 真实运行时读面端到端（PostgreSQL 优先）。
//!
//! 经 `wxlike_admin::publishing::PublishingService`（RBAC、step-up、审计/命令台账）
//! 发布/撤回/下架/恢复，再直接打组合根装配的 `/api/miniapps`、releases、`/api/services`
//! 与 `/api/quotes`，断言读到发布域 `publishing.*` 的真实投影（不是空 Catalog 或伪字段）。
//! 无 `WXLIKE_TEST_PG_URL` 时跳过；测试名以 `postgres_` 开头，由 CI PG 脚本自动发现。

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use wxlike_admin::publishing::{
    Decision, DomainContentPort, PublishingService, ReleaseManifest, ServicePatch, Submission,
};
use wxlike_admin::{AuditLog, Role, StepUp, Store};
use wxlike_api::AppSecrets;
use wxlike_platform::{Platform, PlatformOptions};
use wxlike_publishing::PublishingDomain;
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

async fn clear_step_up(store: &Store, actor: &str) {
    let actor = actor.to_string();
    store
        .blocking(move |conn| {
            conn.execute(
                "DELETE FROM g14_stepup WHERE account_id = ?1",
                wxlike_sqlstore::params![actor],
            )
            .map_err(|err| wxlike_admin::error::AdminError::bad_input(err.to_string()))?;
            Ok(())
        })
        .await
        .expect("clear admin step-up window");
}

async fn seed_step_up(store: &Store, actor: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    let actor = actor.to_string();
    store
        .blocking(move |conn| {
            conn.execute(
                "INSERT INTO g14_stepup (account_id, session_key, verified_at_ms, method) \
                 VALUES (?1, ?2, ?3, 'totp') \
                 ON CONFLICT(account_id) DO UPDATE SET session_key=excluded.session_key, \
                    verified_at_ms=excluded.verified_at_ms, method=excluded.method",
                wxlike_sqlstore::params![actor, "e2e-session", now],
            )
            .map_err(|err| wxlike_admin::error::AdminError::bad_input(err.to_string()))?;
            Ok(())
        })
        .await
        .expect("seed admin step-up window");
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
    // 本用例只验证发布域 → 服务/小程序读面；PG 发现域临时态在单进程测试中显式用
    // 受支持的内存兜底（不是生产配置，CI pg-integration 未启 Redis）。
    std::env::set_var("WXLIKE_DISCOVERY_MEMORY_FALLBACK", "1");
    let sql_pool = sqlx::PgPool::connect(&url)
        .await
        .expect("postgres async pool");
    let domain = Arc::new(PublishingDomain::open_pg(sql_pool.clone()));
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let app_id = format!("pub-e2e-app-{suffix}");
    let svc_id = format!("pub-e2e-svc-{suffix}");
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

    // 经真实 admin PublishingService（RBAC/step-up/审计台账）驱动控制面。
    let admin_store = Store::open_memory().expect("admin sqlite store");
    let actor = "e2e-ops";
    seed_step_up(&admin_store, actor).await;
    let audit = AuditLog::new(admin_store.clone());
    let port = Arc::new(DomainContentPort::new(Arc::clone(&domain)));
    let svc = PublishingService::new(
        Arc::clone(&domain),
        audit,
        port,
        StepUp::new(admin_store.clone()),
    );
    let role = Role::Superadmin;

    // RBAC 反例：只读岗不能经 PublishingService 写服务配置。
    assert!(
        svc.upsert_service(
            "e2e-viewer",
            Role::Viewer,
            "t-e2e-rbac",
            &svc_id,
            ServicePatch {
                title: "越权服务".into(),
                category: "tools".into(),
                regions: vec!["CN".into()],
                enabled: true,
                key_ref: "vault://e2e/denied".into(),
            },
        )
        .await
        .is_err(),
        "Viewer 经 PublishingService 写服务配置必须被 RBAC 拒绝"
    );

    // 服务配置启用（CN）：走 PublishingService，不是直调 domain。
    svc.upsert_service(
        actor,
        role,
        "t-e2e-service",
        &svc_id,
        ServicePatch {
            title: "运行时服务".into(),
            category: "tools".into(),
            regions: vec!["CN".into()],
            enabled: true,
            key_ref: "vault://e2e/service".into(),
        },
    )
    .await
    .expect("service upsert through admin service");
    let (st, body) = send(&app, "GET", "/api/services", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        service_ids(&body).contains(&svc_id),
        "启用服务应出现在 /api/services: {body}"
    );
    // 报价必须走发布域异步 resolver 到达 blocked_external（501），不能 service not found（404）。
    let (st, body) = send(
        &app,
        "GET",
        &format!("/api/quotes?service_id={svc_id}"),
        Some(&token),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::NOT_IMPLEMENTED,
        "列表可见服务报价应到 blocked_external: {body}"
    );
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("no provider configured"),
        "{body}"
    );

    // 发布小程序 v1（带真实目录/包元数据）→ /api/miniapps + releases 真实可见。
    let manifest1 = ReleaseManifest {
        name: Some("真实小程序".into()),
        icon: Some("https://cdn.example.invalid/icon.png".into()),
        description: Some("真实描述".into()),
        origins: vec!["https://app.example.invalid".into()],
        manifest_digest: "sha256:e2e-manifest-v1".into(),
        package_url: "https://cdn.example.invalid/pkg-v1.pkg".into(),
    };
    let rel1 = svc
        .create_release_with_manifest(
            actor,
            role,
            "t-e2e-rel1",
            &app_id,
            "1.0.0",
            &format!("idem-rel1-{suffix}"),
            manifest1,
        )
        .await
        .expect("create release v1 through admin service");
    svc.sign(actor, role, "t-e2e-sign1", &rel1.id)
        .await
        .expect("sign release v1 through admin service");
    svc.publish(actor, role, "t-e2e-pub1", &rel1.id)
        .await
        .expect("publish release v1 through admin service");

    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        miniapp_ids(&body).contains(&app_id),
        "发布后应出现在 /api/miniapps: {body}"
    );
    let app_entry = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["app_id"] == json!(app_id))
        .expect("published app entry");
    assert_eq!(app_entry["name"], json!("真实小程序"), "{app_entry}");
    assert_eq!(
        app_entry["icon"],
        json!("https://cdn.example.invalid/icon.png"),
        "{app_entry}"
    );
    assert_eq!(app_entry["description"], json!("真实描述"), "{app_entry}");
    assert_eq!(
        app_entry["origins"][0],
        json!("https://app.example.invalid"),
        "{app_entry}"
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
    assert_eq!(
        rels["items"][0]["manifest_digest"],
        json!("sha256:e2e-manifest-v1"),
        "{rels}"
    );
    assert_eq!(
        rels["items"][0]["package_url"],
        json!("https://cdn.example.invalid/pkg-v1.pkg"),
        "{rels}"
    );

    // 经审核命令下架小程序 → 两个读面都隐藏；恢复 → 重新可见。
    let review_mini = svc
        .submit(
            actor,
            role,
            "t-e2e-sub-mini",
            Submission {
                kind: "miniapp".into(),
                subject_id: app_id.clone(),
                version: "1.0.0".into(),
                idem: format!("sub-mini-{suffix}"),
            },
        )
        .await
        .expect("submit miniapp review");
    svc.decide(
        actor,
        role,
        "t-e2e-approve-mini",
        &review_mini.id,
        Decision::Approve,
        "ok",
    )
    .await
    .expect("approve miniapp review");
    // step-up 反例：无验码窗口时破坏性下架必须被拒绝；补窗口后再执行。
    clear_step_up(&admin_store, actor).await;
    assert!(
        svc.decide(
            actor,
            role,
            "t-e2e-td-mini-no-stepup",
            &review_mini.id,
            Decision::TakeDown,
            "no stepup",
        )
        .await
        .is_err(),
        "缺少 step-up 窗口时发布域下架命令必须被拒绝"
    );
    seed_step_up(&admin_store, actor).await;
    svc.decide(
        actor,
        role,
        "t-e2e-td-mini",
        &review_mini.id,
        Decision::TakeDown,
        "e2e takedown",
    )
    .await
    .expect("take down miniapp via admin review command");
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
    svc.decide(
        actor,
        role,
        "t-e2e-restore-mini",
        &review_mini.id,
        Decision::Restore,
        "e2e restore",
    )
    .await
    .expect("restore miniapp via admin review command");
    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        miniapp_ids(&body).contains(&app_id),
        "恢复后应重新可见: {body}"
    );

    // 撤回 v1 → /api/miniapps 消失；再经管理面发 v2 → 重新可见且 latest=v2。
    svc.revoke(actor, role, "t-e2e-revoke1", &rel1.id, "e2e revoke")
        .await
        .expect("revoke release v1 through admin service");
    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        !miniapp_ids(&body).contains(&app_id),
        "撤回后应消失: {body}"
    );
    let manifest2 = ReleaseManifest {
        name: Some("真实小程序".into()),
        icon: Some("https://cdn.example.invalid/icon.png".into()),
        description: Some("真实描述".into()),
        origins: vec!["https://app.example.invalid".into()],
        manifest_digest: "sha256:e2e-manifest-v2".into(),
        package_url: "https://cdn.example.invalid/pkg-v2.pkg".into(),
    };
    let rel2 = svc
        .create_release_with_manifest(
            actor,
            role,
            "t-e2e-rel2",
            &app_id,
            "2.0.0",
            &format!("idem-rel2-{suffix}"),
            manifest2,
        )
        .await
        .expect("create release v2 through admin service");
    svc.sign(actor, role, "t-e2e-sign2", &rel2.id)
        .await
        .expect("sign release v2");
    svc.publish(actor, role, "t-e2e-pub2", &rel2.id)
        .await
        .expect("publish release v2");
    let (st, body) = send(&app, "GET", "/api/miniapps", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let entry = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["app_id"] == json!(app_id))
        .expect("app restored after v2 publish");
    assert_eq!(entry["latest"]["version"], json!("2.0.0"), "{entry}");

    // 经审核命令下架/恢复服务 → /api/services 同步变化。
    let review_svc = svc
        .submit(
            actor,
            role,
            "t-e2e-sub-svc",
            Submission {
                kind: "service".into(),
                subject_id: svc_id.clone(),
                version: "1".into(),
                idem: format!("sub-svc-{suffix}"),
            },
        )
        .await
        .expect("submit service review");
    svc.decide(
        actor,
        role,
        "t-e2e-approve-svc",
        &review_svc.id,
        Decision::Approve,
        "ok",
    )
    .await
    .expect("approve service review");
    svc.decide(
        actor,
        role,
        "t-e2e-td-svc",
        &review_svc.id,
        Decision::TakeDown,
        "e2e service down",
    )
    .await
    .expect("take down service via admin review command");
    let (st, body) = send(&app, "GET", "/api/services", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        !service_ids(&body).contains(&svc_id),
        "下架服务应隐藏: {body}"
    );
    svc.decide(
        actor,
        role,
        "t-e2e-restore-svc",
        &review_svc.id,
        Decision::Restore,
        "e2e service restore",
    )
    .await
    .expect("restore service via admin review command");
    let (st, body) = send(&app, "GET", "/api/services", Some(&token)).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(
        service_ids(&body).contains(&svc_id),
        "恢复服务应重新可见: {body}"
    );

    // 证据：控制面命令台账真实落库（不是假同步）。
    assert!(!domain
        .visibility_commands()
        .await
        .expect("visibility command ledger")
        .is_empty());
    assert!(!domain
        .release_commands()
        .await
        .expect("release command ledger")
        .is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
