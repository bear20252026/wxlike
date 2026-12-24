//! #683 R2：发布域真实 PostgreSQL 集成验证（publishing schema，原生 async 仓储）。
use wxlike_publishing::{PublishingDomain, ReleaseRecord, ReviewItem};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_publishing_domain_state_machine_and_command_ledger() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let pool = sqlx::PgPool::connect(&url)
        .await
        .expect("postgres async pool");
    let domain = PublishingDomain::open_pg(pool);
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let item_id = format!("ri-{suffix}");
    let app = format!("app-{suffix}");
    let svc = format!("svc-pg-{suffix}");
    let item = ReviewItem {
        id: item_id.clone(),
        kind: "miniapp".into(),
        subject_id: app.clone(),
        version: "1.0.0".into(),
        rule_version: "2026-12".into(),
        state: "pending".into(),
        submitted_by: "pg-dev".into(),
        decided_by: None,
        reason: "pg review".into(),
        created_at: 1_700_000_000_000,
        decided_at: None,
    };
    domain
        .insert_item(&item, &format!("rv-{suffix}"))
        .await
        .expect("insert review item PG");
    assert!(domain
        .decide_item(
            &item_id,
            "pending",
            "approved",
            "pg-reviewer",
            "ok",
            1_700_000_000_100
        )
        .await
        .expect("decide PG"));
    assert_eq!(
        domain
            .item(&item_id)
            .await
            .expect("load item PG")
            .expect("item exists")
            .state,
        "approved"
    );

    domain
        .upsert_service(&wxlike_publishing::ServiceConfigInput {
            id: &svc,
            title: "PG 服务",
            category: "tools",
            regions: r#"["CN"]"#,
            enabled: true,
            key_ref: "keyref:pg",
            version: 1,
            at: 1_700_000_000_200,
            actor: "pg-ops",
        })
        .await
        .expect("upsert service PG");
    assert!(domain
        .service(&svc)
        .await
        .expect("load service PG")
        .is_some());

    let rel_id = format!("rel-{suffix}");
    let rel = ReleaseRecord {
        id: rel_id.clone(),
        app_id: app.clone(),
        version: "1.0.0".into(),
        state: "draft".into(),
        signed_by: None,
        published_by: None,
        signature_digest: "sig-pg".into(),
        manifest_digest: "sha256:pg-manifest".into(),
        package_url: "https://cdn.example.invalid/pg.pkg".into(),
        created_at: 1_700_000_000_300,
        updated_at: 1_700_000_000_300,
    };
    domain
        .insert_release(&rel, &format!("rel-idem-{suffix}"))
        .await
        .expect("insert release PG");
    assert!(domain
        .transition_release(&rel_id, "draft", "signing", 1_700_000_000_400)
        .await
        .expect("transition PG"));
    assert_eq!(
        domain
            .release(&rel_id)
            .await
            .expect("load release PG")
            .expect("release exists")
            .state,
        "signing"
    );
    assert!(domain
        .finish_sign(&rel_id, "pg-pub", "sig-pg", 1_700_000_000_410)
        .await
        .expect("finish sign PG"));
    assert!(domain
        .transition_release(&rel_id, "signed", "publishing", 1_700_000_000_420)
        .await
        .expect("claim publish PG"));
    assert!(domain
        .finish_publish(&rel_id, "pg-pub", 1_700_000_000_430)
        .await
        .expect("finish publish PG"));

    // 运行时投影：发布后 /api/miniapps、/api/services 可见。
    let apps = domain
        .runtime_miniapps()
        .await
        .expect("runtime miniapps PG");
    assert!(apps.iter().any(|a| a.app_id == app), "{apps:?}");
    let services = domain
        .runtime_services("CN")
        .await
        .expect("runtime services PG");
    assert!(services.iter().any(|s| s.service_id == svc), "{services:?}");

    let vr = domain
        .set_visibility(
            "pg-ops",
            "miniapp",
            &app,
            "hidden",
            "pg takedown",
            &format!("vis-{suffix}"),
            1_700_000_000_500,
        )
        .await
        .expect("visibility PG");
    assert!(vr.contains("hidden"));
    let apps = domain
        .runtime_miniapps()
        .await
        .expect("runtime miniapps PG");
    assert!(
        apps.iter().all(|a| a.app_id != app),
        "下架后应隐藏: {apps:?}"
    );
    assert!(domain
        .runtime_mini_releases(&app)
        .await
        .expect("runtime releases hidden")
        .is_empty());
    domain
        .set_visibility(
            "pg-ops",
            "miniapp",
            &app,
            "restored",
            "pg restore",
            &format!("restore-{suffix}"),
            1_700_000_000_510,
        )
        .await
        .expect("restore PG");
    let apps = domain
        .runtime_miniapps()
        .await
        .expect("runtime miniapps PG");
    assert!(
        apps.iter().any(|a| a.app_id == app),
        "恢复后应重新可见: {apps:?}"
    );
    domain
        .set_visibility(
            "pg-ops",
            "service",
            &svc,
            "taken_down",
            "service takedown",
            &format!("svc-vis-{suffix}"),
            1_700_000_000_520,
        )
        .await
        .expect("service visibility PG");
    let services = domain
        .runtime_services("CN")
        .await
        .expect("runtime services PG");
    assert!(
        services.iter().all(|s| s.service_id != svc),
        "下架服务应隐藏: {services:?}"
    );

    let rr = domain
        .release_command(
            "sign",
            "pg-pub",
            &app,
            "1.0.0",
            &format!("sig-{suffix}"),
            1_700_000_000_600,
        )
        .await
        .expect("release command PG");
    assert!(rr.contains("1.0.0"));
    assert!(domain
        .release_commands()
        .await
        .expect("release ledger PG")
        .iter()
        .any(|c| c.4.ends_with(&suffix.to_string())));
    assert!(domain
        .visibility_commands()
        .await
        .expect("visibility ledger PG")
        .iter()
        .any(|c| c.4.ends_with(&suffix.to_string())));
}
