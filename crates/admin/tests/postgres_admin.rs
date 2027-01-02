//! 原生 PostgreSQL admin schema 真实集成测试（issue #683 Stage 3A）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行；CI pg-integration 已应用
//! `migrations/0002_admin_native.sql`。缺失时返回跳过，不使用 `#[ignore]`。
//! 测试函数以 `postgres_` 开头，由 ci/jobs/build/pg_platform_tests.sh 自动发现。

use wxlike_admin::{AccountStore, AuditLog, PlatformRead, Store};
use wxlike_platform::storage::PostgresPool;

#[tokio::test]
async fn postgres_admin_schema_runtime_uses_shared_pool() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    if std::env::var_os("WXLIKE_ADMIN_MASTER_KEY").is_none() {
        std::env::set_var("WXLIKE_ADMIN_MASTER_KEY", "11".repeat(32));
    }
    let pool = PostgresPool::open(&url).expect("postgres pool");

    // 读面复用同一共享池，以只读连接查 public 平台 schema。
    let read = PlatformRead::from_pool(pool.clone())
        .await
        .expect("read face from shared pool");
    assert_eq!(read.open_mode(), "query_only");
    assert_eq!(
        read.missing_tables().await.expect("public schema shape"),
        Vec::<String>::new(),
        "平台 public 表应由根迁移全部建好"
    );

    // 写面落在独立 admin schema（根迁移 0002），不再创建任何 SQLite 文件。
    let store = Store::open_pg(pool.clone())
        .await
        .expect("admin g14 store on shared pool");
    let tables = store.tables().await.expect("admin.g14_* tables");
    for want in ["g14_audit", "g14_stepup", "g14_privacy_evidence"] {
        assert!(tables.iter().any(|t| t == want), "缺表 {want}: {tables:?}");
    }
    assert!(
        !tables.iter().any(|t| t == "g14_journal"),
        "第 3 套账本 admin.g14_journal 必须已由 0004 删除: {tables:?}"
    );
    for old in [
        "g14_merchant",
        "g14_order",
        "g14_card",
        "g14_card_redeem",
        "g14_refund",
        "g14_recon_diff",
        "g14_review_item",
        "g14_mini_release",
        "g14_service_config",
    ] {
        assert!(
            !tables.iter().any(|t| t == old),
            "admin schema 不应再有平行表 {old}: {tables:?}"
        );
    }

    let accounts = AccountStore::open_pg(pool)
        .await
        .expect("admin account store on shared pool");
    // 管理账号名上限 32 字节：保留 pid/nanos 唯一性，前缀压到 3 字节内。
    let name = format!(
        "pa-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    accounts
        .add(
            &name,
            "correct-horse-battery",
            wxlike_admin::Role::Superadmin,
        )
        .await
        .expect("insert admin account on PG");
    let (session, token) = accounts
        .login(&name, "correct-horse-battery", None, 60_000, "127.0.0.1")
        .await
        .expect("login on PG");
    assert_eq!(session.actor, name);
    assert!(accounts
        .session(&token)
        .await
        .expect("session lookup")
        .is_some());

    // 审计追加走 RETURNING id（PG 没有 last_insert_rowid），链可验证。
    let audit = AuditLog::new(store);
    let entry = audit
        .append(
            wxlike_admin::audit::Draft::new(
                "pg-admin",
                "superadmin",
                "postgres.test",
                "system",
                &name,
            )
            .reason("postgres admin runtime verification")
            .trace("pg-admin-test"),
        )
        .await
        .expect("append audit on PG");
    assert!(entry.id > 0);
    let report = audit.verify().await.expect("verify chain on PG");
    assert!(report.broken_at.is_none(), "{report:?}");
}
