//! #683 R2：发布域真实 PostgreSQL 集成验证（publishing schema）。
use wxlike_platform::storage::PostgresPool;
use wxlike_publishing::{PublishingDomain, ReleaseRecord, ReviewItem};

#[test]
fn postgres_publishing_domain_state_machine_and_command_ledger() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let pool = PostgresPool::open(&url).expect("postgres pool");
    let domain = PublishingDomain::open_pg(pool).expect("open publishing domain on PG");
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let item_id = format!("ri-{suffix}");
    let item = ReviewItem {
        id: item_id.clone(),
        kind: "miniapp".into(),
        subject_id: format!("app-{suffix}"),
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
        .expect("decide PG"));
    assert_eq!(
        domain
            .item(&item_id)
            .expect("load item PG")
            .expect("item exists")
            .state,
        "approved"
    );

    domain
        .upsert_service(&wxlike_publishing::ServiceConfigInput {
            id: "svc-pg",
            title: "PG 服务",
            category: "tools",
            regions: "[]",
            enabled: true,
            key_ref: "keyref:pg",
            version: 1,
            at: 1_700_000_000_200,
            actor: "pg-ops",
        })
        .expect("upsert service PG");
    assert!(domain.service("svc-pg").expect("load service PG").is_some());

    let rel_id = format!("rel-{suffix}");
    let app = format!("app-{suffix}");
    let rel = ReleaseRecord {
        id: rel_id.clone(),
        app_id: app.clone(),
        version: "1.0.0".into(),
        state: "draft".into(),
        signed_by: None,
        published_by: None,
        signature_digest: String::new(),
        created_at: 1_700_000_000_300,
        updated_at: 1_700_000_000_300,
    };
    domain
        .insert_release(&rel, &format!("rel-idem-{suffix}"))
        .expect("insert release PG");
    assert!(domain
        .transition_release(&rel_id, "draft", "signing", 1_700_000_000_400)
        .expect("transition PG"));
    assert_eq!(
        domain
            .release(&rel_id)
            .expect("load release PG")
            .expect("release exists")
            .state,
        "signing"
    );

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
        .expect("visibility PG");
    assert!(vr.contains("hidden"));
    let rr = domain
        .release_command(
            "sign",
            "pg-pub",
            &app,
            "1.0.0",
            &format!("sig-{suffix}"),
            1_700_000_000_600,
        )
        .expect("release command PG");
    assert!(rr.contains("1.0.0"));
    assert!(domain
        .release_commands()
        .expect("release ledger PG")
        .iter()
        .any(|c| c.4.ends_with(&suffix.to_string())));
    assert!(domain
        .visibility_commands()
        .expect("visibility ledger PG")
        .iter()
        .any(|c| c.4.ends_with(&suffix.to_string())));
}
