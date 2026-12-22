//! #684 3B-2a：`/api/keys/rotate` 与 PG 设备密钥持久化在真实 PostgreSQL 上取证。
//!
//! 与 `server/tests/pg_identity_sms_qr.rs` 同一约定：有 `WXLIKE_TEST_PG_URL` 就连真实
//! PG 跑，没设置就开头 return 跳过（**不使用 `#[ignore]`**）。CI 的 `pg-integration`
//! job 在 M032 迁移应用后经 `ci/jobs/build/pg_platform_tests.sh` 的 server 段自动发现
//! 本二进制的 `postgres_` 族并真实执行（非跳过）。
//!
//! 覆盖（需求 4）：
//! 1. 首次 rotate 设备不存在 → 404 NOT_FOUND，且不写审计；
//! 2. publish 种子后 rotate 成功 → 200 epoch=1，`security_rotation` 审计行写入；
//! 3. 身份公钥未变化 → 409 CONFLICT，epoch/审计不变；
//! 4. 验签失败 / 结构非法 / 归属错误 → 400 BAD_INPUT；
//! 5. 无会话凭据 → 401；
//! 6. 并发轮换：事务 `FOR UPDATE` + epoch CAS 下恰好一个成功，其余 Conflict，
//!    最终 epoch=1、审计仅一行（CAS/串行化语义）。
//!
//! 种子与断言走 `wxlike_security::device_keys_pg` 原生 async 仓储（与 HTTP handler
//! 同一条 PG 路径），HTTP 层只负责鉴权/解析/状态码分类。

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;
use wxlike_core::e2ee::Device;
use wxlike_platform::{AccountSessions, Platform, PlatformOptions};
use wxlike_security::device_keys_pg;
use wxlike_security::SecError;
use wxlike_server::identity_mount;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_suffix() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos() as u64;
    nanos.wrapping_add(SEQ.fetch_add(1, Ordering::Relaxed))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64
}

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

/// 打开真实 PG 平台并装配 identity_mount 路由（与 pg_identity_sms_qr 同一范式）。
async fn open_pg_app() -> (Arc<Platform>, Router) {
    let url = pg_url().expect("WXLIKE_TEST_PG_URL set in PG integration test");
    std::env::set_var("WXLIKE_STORAGE", "postgres");
    std::env::set_var("WXLIKE_PG_URL", &url);
    std::env::set_var("WXLIKE_IDENTITY_PEPPER", "pg-stage6-security-pepper");

    let platform =
        tokio::task::spawn_blocking(|| Platform::open_with(None, PlatformOptions::default()))
            .await
            .expect("open PG platform task panicked")
            .expect("open PG platform")
            .shared();
    let app = identity_mount::assemble(&platform).expect("assemble identity_mount router on PG");
    (platform, app)
}

/// PgStorage 自建 tokio Runtime，必须在阻塞线程释放，避免 async drop panic。
async fn drop_platform_blocking(platform: Arc<Platform>, app: Router) {
    tokio::task::spawn_blocking(move || {
        drop(app);
        drop(platform);
    })
    .await
    .expect("blocking platform/router drop panicked");
}

async fn register_user(platform: &Arc<Platform>, name: &str) -> String {
    let platform = platform.clone();
    let name = name.to_string();
    tokio::task::spawn_blocking(move || platform.register(&name, "pg-test-pw"))
        .await
        .expect("register task panicked")
        .expect("register user")
}

async fn mint_access(platform: &Arc<Platform>, user_id: &str) -> String {
    let platform = platform.clone();
    let uid = user_id.to_string();
    let pair = tokio::task::spawn_blocking(move || {
        use wxlike_platform::AccountSessions;
        platform.issue_session_pair(&uid, "user", 3_600_000)
    })
    .await
    .expect("mint task panicked")
    .expect("issue session pair");
    pair.access_token
}

/// 测试专用直连池：与平台 PgStorage 内部 runtime 解耦，种子/断言/并发域调用都在
/// 本测试的 multi_thread runtime 上原生 await；HTTP handler 仍走平台池连同一库。
async fn connect_test_pool() -> sqlx::PgPool {
    let url = pg_url().expect("WXLIKE_TEST_PG_URL set in PG integration test");
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .connect(&url)
        .await
        .expect("connect test PG pool")
}

/// 用 oneshot 打 Router；可选 Bearer 凭据；`ConnectInfo` 模拟真实 TCP 对端。
async fn send_auth(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 54321))));
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let request = if let Some(value) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&value).expect("serialize body"),
            ))
            .expect("build request")
    } else {
        builder.body(Body::empty()).expect("build request")
    };
    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("oneshot response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

fn rotate_body(device_id: &str, reason: &str, bundle: &Value) -> Value {
    json!({ "device_id": device_id, "reason": reason, "bundle": bundle })
}

// 1) 首次 rotate：设备不存在 → 404，不写审计。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_keys_rotate_unknown_device_404() {
    if pg_url().is_none() {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    }
    let (platform, app) = open_pg_app().await;
    let suffix = unique_suffix();
    let user = register_user(&platform, &format!("pgkeys_404_{suffix}")).await;
    let token = mint_access(&platform, &user).await;
    let pool = connect_test_pool().await;
    let device = format!("pg-keys-404-{suffix}");
    let bundle = serde_json::to_value(Device::new().bundle(&user)).expect("bundle json");

    let (status, body) = send_auth(
        &app,
        "POST",
        "/api/keys/rotate",
        Some(&token),
        Some(rotate_body(&device, "first", &bundle)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "unknown device must 404: {body}"
    );
    assert_eq!(body["error"], "NOT_FOUND");
    assert_eq!(
        device_keys_pg::rotation_count_pg(&pool, &device)
            .await
            .expect("audit count"),
        0,
        "no audit row on not-found"
    );

    drop_platform_blocking(platform, app).await;
}

// 2) publish 种子后 rotate 成功：epoch=1，审计行写入；重复提交同一新身份 → 409。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_keys_rotate_success_epoch_one_and_audit() {
    if pg_url().is_none() {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    }
    let (platform, app) = open_pg_app().await;
    let suffix = unique_suffix();
    let user = register_user(&platform, &format!("pgkeys_ok_{suffix}")).await;
    let token = mint_access(&platform, &user).await;
    let pool = connect_test_pool().await;
    let device = format!("pg-keys-ok-{suffix}");
    let now = now_ms();

    let seed = Device::new().bundle(&user);
    device_keys_pg::publish_pg(&pool, &user, &device, &seed, now)
        .await
        .expect("publish seed");
    assert_eq!(
        device_keys_pg::epoch_of_pg(&pool, &user, &device)
            .await
            .expect("epoch"),
        Some(0)
    );

    // 新身份包（与种子不同的设备密钥）。
    let next = Device::new().bundle(&user);
    let next_json = serde_json::to_value(&next).expect("bundle json");
    let reason = format!("rotate-ok-{suffix}");
    let (status, body) = send_auth(
        &app,
        "POST",
        "/api/keys/rotate",
        Some(&token),
        Some(rotate_body(&device, &reason, &next_json)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "rotate must succeed: {body}");
    assert_eq!(body["epoch"], 1);
    assert_eq!(body["rotated"], true);
    assert_eq!(body["device_id"], device);

    assert_eq!(
        device_keys_pg::epoch_of_pg(&pool, &user, &device)
            .await
            .expect("epoch"),
        Some(1)
    );
    let audit = device_keys_pg::latest_rotation_pg(&pool, &device)
        .await
        .expect("latest audit")
        .expect("audit row exists");
    assert_eq!(audit.0, 1, "audit epoch = 1");
    assert_eq!(audit.1, reason, "audit reason persisted");
    assert_eq!(
        device_keys_pg::rotation_count_pg(&pool, &device)
            .await
            .expect("count"),
        1
    );

    // 重复提交同一新身份：identity 未变化 → 409，不新增审计。
    let (status, body) = send_auth(
        &app,
        "POST",
        "/api/keys/rotate",
        Some(&token),
        Some(rotate_body(&device, "duplicate", &next_json)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "same identity repeat must 409: {body}"
    );
    assert_eq!(body["error"], "CONFLICT");
    assert_eq!(
        device_keys_pg::rotation_count_pg(&pool, &device)
            .await
            .expect("count"),
        1,
        "conflict must not write audit"
    );

    drop_platform_blocking(platform, app).await;
}

// 3) 身份公钥未变化 → 409，epoch/审计不变。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_keys_rotate_identity_unchanged_conflict() {
    if pg_url().is_none() {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    }
    let (platform, app) = open_pg_app().await;
    let suffix = unique_suffix();
    let user = register_user(&platform, &format!("pgkeys_same_{suffix}")).await;
    let token = mint_access(&platform, &user).await;
    let pool = connect_test_pool().await;
    let device = format!("pg-keys-same-{suffix}");
    let now = now_ms();

    let seed = Device::new().bundle(&user);
    device_keys_pg::publish_pg(&pool, &user, &device, &seed, now)
        .await
        .expect("publish seed");
    let seed_json = serde_json::to_value(&seed).expect("bundle json");

    let (status, body) = send_auth(
        &app,
        "POST",
        "/api/keys/rotate",
        Some(&token),
        Some(rotate_body(&device, "same-identity", &seed_json)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "unchanged identity must 409: {body}"
    );
    assert_eq!(body["error"], "CONFLICT");
    assert_eq!(
        device_keys_pg::epoch_of_pg(&pool, &user, &device)
            .await
            .expect("epoch"),
        Some(0)
    );
    assert_eq!(
        device_keys_pg::rotation_count_pg(&pool, &device)
            .await
            .expect("count"),
        0
    );

    drop_platform_blocking(platform, app).await;
}

// 4) 验签失败 / 结构非法 / 归属错误 → 400，且不写审计、不抬 epoch。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_keys_rotate_bad_signature_shape_owner_400() {
    if pg_url().is_none() {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    }
    let (platform, app) = open_pg_app().await;
    let suffix = unique_suffix();
    let user = register_user(&platform, &format!("pgkeys_bad_{suffix}")).await;
    let token = mint_access(&platform, &user).await;
    let pool = connect_test_pool().await;
    let device = format!("pg-keys-bad-{suffix}");
    let now = now_ms();

    let seed = Device::new().bundle(&user);
    device_keys_pg::publish_pg(&pool, &user, &device, &seed, now)
        .await
        .expect("publish seed");

    // 4a) 签名被清空 → 验签失败。
    let mut forged = seed.clone();
    forged.signature = String::new();
    let forged_json = serde_json::to_value(&forged).expect("bundle json");
    let (status, body) = send_auth(
        &app,
        "POST",
        "/api/keys/rotate",
        Some(&token),
        Some(rotate_body(&device, "forged", &forged_json)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "bad signature must 400: {body}"
    );
    assert_eq!(body["error"], "BAD_INPUT");

    // 4b) identity 不是合法 base64 → 结构/解码失败。
    let malformed = json!({
        "user_id": user,
        "identity": "!!!not-base64!!!",
        "identity_signing": "c2ln",
        "signature": "c2ln"
    });
    let (status, body) = send_auth(
        &app,
        "POST",
        "/api/keys/rotate",
        Some(&token),
        Some(rotate_body(&device, "malformed", &malformed)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "malformed bundle must 400: {body}"
    );

    // 4c) bundle 归属其他用户 → 归属校验失败。
    let foreign = serde_json::to_value(Device::new().bundle("someone-else")).expect("bundle json");
    let (status, body) = send_auth(
        &app,
        "POST",
        "/api/keys/rotate",
        Some(&token),
        Some(rotate_body(&device, "foreign-owner", &foreign)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "foreign owner must 400: {body}"
    );

    assert_eq!(
        device_keys_pg::epoch_of_pg(&pool, &user, &device)
            .await
            .expect("epoch"),
        Some(0),
        "failed rotations must not advance epoch"
    );
    assert_eq!(
        device_keys_pg::rotation_count_pg(&pool, &device)
            .await
            .expect("count"),
        0,
        "failed rotations must not write audit"
    );

    drop_platform_blocking(platform, app).await;
}

// 5) 无会话凭据 → 401（鉴权先于 body 解析）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_keys_rotate_requires_session_401() {
    if pg_url().is_none() {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    }
    let (platform, app) = open_pg_app().await;
    let suffix = unique_suffix();
    let user = register_user(&platform, &format!("pgkeys_auth_{suffix}")).await;
    let device = format!("pg-keys-auth-{suffix}");
    let bundle = serde_json::to_value(Device::new().bundle(&user)).expect("bundle json");

    let (status, body) = send_auth(
        &app,
        "POST",
        "/api/keys/rotate",
        None,
        Some(rotate_body(&device, "no-token", &bundle)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "missing session must 401: {body}"
    );
    assert_eq!(body["error"], "UNAUTHORIZED");

    drop_platform_blocking(platform, app).await;
}

// 6) 并发轮换：FOR UPDATE + epoch CAS 下恰好一个成功，其余 Conflict，审计仅一行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_keys_rotate_concurrent_cas_serializes() {
    if pg_url().is_none() {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    }
    let (platform, app) = open_pg_app().await;
    let suffix = unique_suffix();
    let user = register_user(&platform, &format!("pgkeys_conc_{suffix}")).await;
    let pool = connect_test_pool().await;
    let device = format!("pg-keys-conc-{suffix}");
    let now = now_ms();

    let seed = Device::new().bundle(&user);
    device_keys_pg::publish_pg(&pool, &user, &device, &seed, now)
        .await
        .expect("publish seed");

    // 8 个并发任务提交【同一个新身份包】：FOR UPDATE 串行化后，首个把 A→B 抬到
    // epoch=1，其余读到当前身份 B 与提交身份相同 → identity unchanged Conflict，
    // 不会重复抬 epoch / 重复写审计（重复轮换的幂等与 CAS 语义）。
    let next_bundle = Device::new().bundle(&user);
    let mut handles = Vec::new();
    for i in 0..8u64 {
        let pool = pool.clone();
        let user = user.clone();
        let device = device.clone();
        let bundle = next_bundle.clone();
        let reason = format!("concurrent-{i}");
        handles.push(tokio::spawn(async move {
            device_keys_pg::rotate_pg(&pool, &user, &device, &bundle, &reason, now).await
        }));
    }

    let mut ok = 0u32;
    let mut conflict = 0u32;
    for handle in handles {
        match handle.await.expect("concurrent rotate task panicked") {
            Ok(epoch) => {
                assert_eq!(epoch, 1, "winner must advance to epoch 1");
                ok += 1;
            }
            Err(SecError::Conflict(_)) => conflict += 1,
            Err(other) => panic!("unexpected concurrent rotate error: {other}"),
        }
    }
    assert_eq!(ok, 1, "exactly one concurrent rotation must win");
    assert_eq!(conflict, 7, "losers must serialize to Conflict");
    assert_eq!(
        device_keys_pg::epoch_of_pg(&pool, &user, &device)
            .await
            .expect("epoch"),
        Some(1)
    );
    assert_eq!(
        device_keys_pg::rotation_count_pg(&pool, &device)
            .await
            .expect("count"),
        1,
        "exactly one audit row under concurrency"
    );

    drop_platform_blocking(platform, app).await;
}
