//! #684 Stage 3B-3d：`MiniPgStore`（小程序控制面 apps/grants/installs）真实 PG 集成测试。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，已应用 M035
//! `mini_apps`/`mini_grants`/`mini_installs` 与 M011 `identity_user`）；缺失时
//! early-return，**不使用 `#[ignore]`**。测试函数统一 `postgres_` 前缀，由
//! `ci/jobs/build/pg_platform_tests.sh` 的 server 段自动发现
//! （扫描 `server/tests/*.rs` 中的 `fn postgres_`，`cargo test --test <bin> -- postgres_`）。
//!
//! 覆盖：
//! 1. apps 上架/列举/读取/更新（ON CONFLICT 幂等）；
//! 2. grants 授予/列举/撤销（幂等）；
//! 3. grants 过期语义（惰性过滤 + 显式 sweep）；
//! 4. installs 安装/列表/卸载，卸载同事务撤权、重复卸载幂等；
//! 5. 并发授予同一 (user,app) 幂等收敛为一行；
//! 6. 用户隔离（alice/bob 互不可见、撤销/卸载不串用户）；
//! 7. identity_user 删除经 ON DELETE CASCADE 清理 grants/installs。
//!
//! 每个用例使用进程 id + 纳秒唯一 user/app 前缀，互不碰撞；结束时删除
//! identity_user（grants/installs 经 CASCADE 连带清理）与全局 mini_apps 行。

use sqlx::PgPool;
use wxlike_server::mini_mount::{MiniApp, MiniGrant, MiniRelease, MiniStore};
use wxlike_server::mini_pg::MiniPgStore;

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

async fn connect_pool(url: &str) -> PgPool {
    PgPool::connect(url).await.expect("connect pg pool")
}

fn unique_tag(tag: &str) -> String {
    format!(
        "pgmini-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    )
}

/// 播种 FK 父行（M011 identity_user；mini_grants/installs.user_id 外键 ON DELETE CASCADE）。
async fn seed_user(pool: &PgPool, user: &str) {
    sqlx::query(
        "INSERT INTO identity_user (user_id, name, pw_hash, created_at) \
         VALUES ($1, $2, 'pg-test-pw', 0) \
         ON CONFLICT (user_id) DO NOTHING",
    )
    .bind(user)
    .bind(format!("pgmini-{user}"))
    .execute(pool)
    .await
    .expect("seed identity_user");
}

async fn cleanup_user(pool: &PgPool, user: &str) {
    // 级联删除 mini_grants/mini_installs；best-effort，不掩盖用例断言失败。
    let _ = sqlx::query("DELETE FROM identity_user WHERE user_id = $1")
        .bind(user)
        .execute(pool)
        .await;
}

async fn cleanup_app(pool: &PgPool, app_id: &str) {
    // mini_apps 是全局目录，无 user FK；显式清理（grants/installs 已随用户级联删除）。
    let _ = sqlx::query("DELETE FROM mini_apps WHERE app_id = $1")
        .bind(app_id)
        .execute(pool)
        .await;
}

fn sample_app(app_id: &str, name: &str) -> MiniApp {
    MiniApp {
        app_id: app_id.to_string(),
        name: name.to_string(),
        icon: Some("🧭".to_string()),
        description: Some("pg test app".to_string()),
        origins: vec!["https://mini.example.com".to_string()],
        releases: vec![MiniRelease {
            version: "1.0.0".to_string(),
            manifest_digest: "aa".repeat(32),
            signature: "sig".to_string(),
            package_url: "https://mini.example.com/pkgs/1.0.0".to_string(),
            released_at: 1_700_000_000_000,
            revoked: false,
        }],
    }
}

fn grant(app_id: &str, scopes: Vec<&str>, expires_at: Option<i64>) -> MiniGrant {
    MiniGrant {
        app_id: app_id.to_string(),
        scopes: scopes.into_iter().map(str::to_string).collect(),
        granted_at: wxlike_core::types::now_ms() as i64,
        expires_at,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_mini_apps_upsert_list_get_update() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG mini 测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = MiniPgStore::open(&url).await.expect("open mini pg store");
    let app_id = unique_tag("app");

    // 首次上架。
    store
        .upsert_app(sample_app(&app_id, "出行助手"))
        .await
        .expect("upsert app");
    let listed = store.list_apps().await.expect("list apps");
    let found = listed
        .iter()
        .find(|a| a.app_id == app_id)
        .expect("app in list");
    assert_eq!(found.name, "出行助手");
    assert_eq!(found.origins, vec!["https://mini.example.com".to_string()]);
    assert_eq!(found.releases.len(), 1);
    assert_eq!(found.releases[0].version, "1.0.0");

    // get_app 命中 / 未命中。
    let got = store
        .get_app(&app_id)
        .await
        .expect("get app")
        .expect("some");
    assert_eq!(got.name, "出行助手");
    assert!(store
        .get_app("no-such-app")
        .await
        .expect("get missing")
        .is_none());

    // 同 app_id 再上架（更新）：ON CONFLICT 收敛为一行，名称/版本被覆盖。
    let mut updated = sample_app(&app_id, "出行助手 v2");
    updated.releases[0].version = "2.0.0".to_string();
    store.upsert_app(updated).await.expect("upsert update");
    let listed = store.list_apps().await.expect("list after update");
    let hits: Vec<_> = listed.iter().filter(|a| a.app_id == app_id).collect();
    assert_eq!(hits.len(), 1, "同 app_id 重复 upsert 不得产生重复行");
    assert_eq!(hits[0].name, "出行助手 v2");
    assert_eq!(hits[0].releases[0].version, "2.0.0");

    cleanup_app(&pool, &app_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_mini_grants_grant_list_revoke_idempotent() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG mini 测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = MiniPgStore::open(&url).await.expect("open mini pg store");
    let user = unique_tag("u");
    let app_id = unique_tag("gapp");
    seed_user(&pool, &user).await;
    store
        .upsert_app(sample_app(&app_id, "grant-app"))
        .await
        .expect("seed app");

    store
        .grant(
            &user,
            grant(&app_id, vec!["profile.read", "location.read"], None),
        )
        .await
        .expect("grant");
    let grants = store.list_grants(&user, None).await.expect("list grants");
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].app_id, app_id);
    assert_eq!(grants[0].scopes.len(), 2);
    assert!(grants[0].expires_at.is_none(), "缺省 = 永久授权");

    // 按 app_id 过滤。
    let filtered = store
        .list_grants(&user, Some(&app_id))
        .await
        .expect("filter grants");
    assert_eq!(filtered.len(), 1);
    let other = store
        .list_grants(&user, Some("other-app"))
        .await
        .expect("other filter");
    assert!(other.is_empty());

    // 撤销后列表为空；重复撤销幂等不报错。
    store.revoke_grant(&user, &app_id).await.expect("revoke");
    assert!(store
        .list_grants(&user, None)
        .await
        .expect("list after revoke")
        .is_empty());
    store
        .revoke_grant(&user, &app_id)
        .await
        .expect("revoke idempotent");

    cleanup_user(&pool, &user).await;
    cleanup_app(&pool, &app_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_mini_grants_expiry_filter_and_sweep() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG mini 测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = MiniPgStore::open(&url).await.expect("open mini pg store");
    let user = unique_tag("exp");
    let app_id = unique_tag("eapp");
    seed_user(&pool, &user).await;
    store
        .upsert_app(sample_app(&app_id, "expiry-app"))
        .await
        .expect("seed app");
    let now = wxlike_core::types::now_ms() as i64;

    // 永久、未过期、已过期三条授权（同一 app 的复合 PK 只能一行，故用三个 app）。
    let app_perm = format!("{app_id}-perm");
    let app_future = format!("{app_id}-future");
    let app_past = format!("{app_id}-past");
    for (aid, exp) in [
        (app_perm.as_str(), None),
        (app_future.as_str(), Some(now + 60_000)),
        (app_past.as_str(), Some(now - 1_000)),
    ] {
        store
            .upsert_app(sample_app(aid, "exp"))
            .await
            .expect("seed app");
        store
            .grant(&user, grant(aid, vec!["scope"], exp))
            .await
            .expect("grant");
    }

    // 读路径惰性过滤：过期行不可见，永久 + 未来可见。
    let visible = store.list_grants(&user, None).await.expect("list visible");
    let visible_apps: Vec<String> = visible.iter().map(|g| g.app_id.clone()).collect();
    assert!(visible_apps.contains(&app_perm));
    assert!(visible_apps.contains(&app_future));
    assert!(!visible_apps.contains(&app_past), "过期授权必须被惰性过滤");

    // 显式 sweep 物理删除过期行，返回删除行数；永久/未来保留。
    let deleted = store.sweep_expired_grants(now).await.expect("sweep");
    assert!(deleted >= 1, "至少删除刚播种的过期授权");
    let remaining = store
        .list_grants(&user, None)
        .await
        .expect("list after sweep");
    let remaining_apps: Vec<String> = remaining.iter().map(|g| g.app_id.clone()).collect();
    assert!(remaining_apps.contains(&app_perm));
    assert!(remaining_apps.contains(&app_future));
    assert!(!remaining_apps.contains(&app_past));

    cleanup_user(&pool, &user).await;
    for aid in [app_perm, app_future, app_past] {
        cleanup_app(&pool, &aid).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_mini_installs_install_list_uninstall_cascades_grant() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG mini 测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = MiniPgStore::open(&url).await.expect("open mini pg store");
    let user = unique_tag("inst");
    let app_id = unique_tag("iapp");
    seed_user(&pool, &user).await;
    store
        .upsert_app(sample_app(&app_id, "install-app"))
        .await
        .expect("seed app");

    // 先授权再安装。
    store
        .grant(&user, grant(&app_id, vec!["profile.read"], None))
        .await
        .expect("grant");
    store
        .install(&user, &app_id, "1.2.0")
        .await
        .expect("install");

    let installs = store.list_installs(&user).await.expect("list installs");
    assert_eq!(installs.get(&app_id).map(String::as_str), Some("1.2.0"));

    // 重复安装同 app：ON CONFLICT 覆盖版本，不产生重复行。
    store
        .install(&user, &app_id, "1.3.0")
        .await
        .expect("reinstall");
    let installs = store
        .list_installs(&user)
        .await
        .expect("list after reinstall");
    assert_eq!(installs.len(), 1);
    assert_eq!(installs.get(&app_id).map(String::as_str), Some("1.3.0"));

    // 卸载：install 与 grant 在同一事务内一起删除。
    store.uninstall(&user, &app_id).await.expect("uninstall");
    assert!(store
        .list_installs(&user)
        .await
        .expect("list after uninstall")
        .is_empty());
    assert!(
        store
            .list_grants(&user, None)
            .await
            .expect("grants after uninstall")
            .is_empty(),
        "卸载必须同时撤权"
    );

    // 重复卸载幂等不报错。
    store
        .uninstall(&user, &app_id)
        .await
        .expect("uninstall idempotent");

    cleanup_user(&pool, &user).await;
    cleanup_app(&pool, &app_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_mini_grants_concurrent_upsert_idempotent() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG mini 测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = MiniPgStore::open(&url).await.expect("open mini pg store");
    let user = unique_tag("conc");
    let app_id = unique_tag("capp");
    seed_user(&pool, &user).await;
    store
        .upsert_app(sample_app(&app_id, "conc-app"))
        .await
        .expect("seed app");

    // 8 个并发任务对同一 (user,app) 授予不同 scopes：复合 PK + ON CONFLICT
    // 必须收敛为恰好一行，且全部成功（无唯一约束冲突错误）。
    let mut handles = Vec::new();
    for i in 0..8u32 {
        let store = store.clone();
        let user = user.clone();
        let app_id = app_id.clone();
        handles.push(tokio::spawn(async move {
            store
                .grant(
                    &user,
                    grant(&app_id, vec![format!("scope.{i}").as_str()], None),
                )
                .await
        }));
    }
    for handle in handles {
        handle
            .await
            .expect("spawned task")
            .expect("concurrent grant");
    }

    let grants = store
        .list_grants(&user, None)
        .await
        .expect("list after concurrency");
    assert_eq!(
        grants.len(),
        1,
        "并发授予同一 (user,app) 必须幂等收敛为一行"
    );
    assert_eq!(grants[0].app_id, app_id);

    cleanup_user(&pool, &user).await;
    cleanup_app(&pool, &app_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_mini_user_isolation() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG mini 测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = MiniPgStore::open(&url).await.expect("open mini pg store");
    let alice = unique_tag("alice");
    let bob = unique_tag("bob");
    let app_id = unique_tag("isoapp");
    seed_user(&pool, &alice).await;
    seed_user(&pool, &bob).await;
    store
        .upsert_app(sample_app(&app_id, "iso-app"))
        .await
        .expect("seed app");

    store
        .grant(&alice, grant(&app_id, vec!["alice.scope"], None))
        .await
        .expect("alice grant");
    store
        .install(&alice, &app_id, "1.0.0")
        .await
        .expect("alice install");
    store
        .grant(&bob, grant(&app_id, vec!["bob.scope"], None))
        .await
        .expect("bob grant");
    store
        .install(&bob, &app_id, "2.0.0")
        .await
        .expect("bob install");

    // 各自只能看到自己的授权/安装。
    let alice_grants = store.list_grants(&alice, None).await.expect("alice grants");
    let bob_grants = store.list_grants(&bob, None).await.expect("bob grants");
    assert_eq!(alice_grants.len(), 1);
    assert_eq!(bob_grants.len(), 1);
    assert_eq!(alice_grants[0].scopes, vec!["alice.scope"]);
    assert_eq!(bob_grants[0].scopes, vec!["bob.scope"]);
    assert_eq!(
        store
            .list_installs(&alice)
            .await
            .expect("alice installs")
            .get(&app_id)
            .map(String::as_str),
        Some("1.0.0")
    );
    assert_eq!(
        store
            .list_installs(&bob)
            .await
            .expect("bob installs")
            .get(&app_id)
            .map(String::as_str),
        Some("2.0.0")
    );

    // alice 撤销/卸载不影响 bob。
    store
        .revoke_grant(&alice, &app_id)
        .await
        .expect("alice revoke");
    assert!(store
        .list_grants(&alice, None)
        .await
        .expect("alice after revoke")
        .is_empty());
    assert_eq!(bob_grants.len(), 1, "bob 的授权不受 alice 撤销影响");
    store
        .uninstall(&alice, &app_id)
        .await
        .expect("alice uninstall");
    assert!(store
        .list_installs(&alice)
        .await
        .expect("alice installs after uninstall")
        .is_empty());
    assert_eq!(
        store
            .list_installs(&bob)
            .await
            .expect("bob installs")
            .get(&app_id)
            .map(String::as_str),
        Some("2.0.0"),
        "bob 的安装不受 alice 卸载影响"
    );

    cleanup_user(&pool, &alice).await;
    cleanup_user(&pool, &bob).await;
    cleanup_app(&pool, &app_id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_mini_user_delete_cascades_grants_installs() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG mini 测试");
        return;
    };
    let pool = connect_pool(&url).await;
    let store = MiniPgStore::open(&url).await.expect("open mini pg store");
    let user = unique_tag("cascade");
    let app_id = unique_tag("capp");
    seed_user(&pool, &user).await;
    store
        .upsert_app(sample_app(&app_id, "cascade-app"))
        .await
        .expect("seed app");
    store
        .grant(&user, grant(&app_id, vec!["scope"], None))
        .await
        .expect("grant");
    store
        .install(&user, &app_id, "1.0.0")
        .await
        .expect("install");

    // 删除 identity_user：mini_grants/mini_installs 经 ON DELETE CASCADE 连带清理。
    sqlx::query("DELETE FROM identity_user WHERE user_id = $1")
        .bind(&user)
        .execute(&pool)
        .await
        .expect("delete user");

    let grant_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM mini_grants WHERE user_id = $1")
            .bind(&user)
            .fetch_one(&pool)
            .await
            .expect("count grants");
    let install_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM mini_installs WHERE user_id = $1")
            .bind(&user)
            .fetch_one(&pool)
            .await
            .expect("count installs");
    assert_eq!(grant_count, 0, "用户删除应级联清理 grants");
    assert_eq!(install_count, 0, "用户删除应级联清理 installs");

    cleanup_app(&pool, &app_id).await;
}
