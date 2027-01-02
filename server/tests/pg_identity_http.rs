//! #545 线 B 阶段 5：identity_mount HTTP 链路在真实 PostgreSQL 上跑通。
//!
//! 与 `crates/platform` 的 PG 仓储测试同一约定：有 `WXLIKE_TEST_PG_URL` 就连真实
//! PG 跑，没设置就开头 return 跳过（**不使用 `#[ignore]`**）。CI 的
//! `pg-integration` job 在 `scripts/pg_apply_root_migrations.sh` 之后经
//! `ci/jobs/build/pg_platform_tests.sh` 选中本二进制的 `postgres_` 族并真实执行。
//!
//! 这里不启动整个 `start_stack`（它会另开多个 SQLite sidecar 与 QUIC/后台 worker），
//! 而是直接装配 `identity_mount::assemble` 产出的同一个 axum Router，用
//! `tower::oneshot` 打完整 handler/路由/JSON 栈（与 `server/tests/media_mount.rs`
//! 同一范式）。覆盖一条核心公开身份 HTTP 链路：
//!
//!   建票（PG 写 identity_qr + identity_qr_create_counter UPSERT/RETURNING）
//!   → 公开 PKCE 绑定 → 轮询 pending → 刷新旋转（旧票作废 + 新票签发）
//!   → 重放旧票刷新被 409 撤销。
//!
//! 注意：本测试只证明 QR 公开链路在 PG 下可用；`identity_mount` 其余 handler
//! （短信挑战/校验、session 读取等）的 PG 覆盖边界见 PR 正文。

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt as _;
use wxlike_platform::{Platform, PlatformOptions};
use wxlike_server::identity_mount;

/// 用 oneshot 打 Router；`ConnectInfo` 扩展模拟真实 TCP 对端（qr_create 取 IP 做限流键）。
async fn send(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 54321))));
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

// 与 server/tests/media_mount.rs、ai_mount.rs 一致用 multi_thread：assemble 的 PG
// DDL 经 PgStorage::block_on → block_in_place 执行，要求外层是多线程 runtime。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_identity_qr_http_chain_on_pg() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };

    // 必须在 Platform::open_with → Db::open → StorageProfile::from_env 之前设置，
    // 让平台库选 PostgreSQL；WXLIKE_TEST_PG_URL 是 CI 注入的测试 DSN。
    std::env::set_var("WXLIKE_STORAGE", "postgres");
    std::env::set_var("WXLIKE_PG_URL", &url);

    // PgStorage::open 会自建一个 multi-thread tokio runtime 作为同步 PG 连接桥
    // （storage.rs PgStorage::open），不能在本测试 runtime 的 worker 线程上直接
    // 调用，否则 tokio 报 “Cannot start a runtime from within a runtime”；放到
    // spawn_blocking 线程（无当前 runtime）打开，再把 Platform 移回 async 测试。
    let platform =
        tokio::task::spawn_blocking(|| Platform::open_with(None, PlatformOptions::default()))
            .await
            .expect("open PG platform task panicked")
            .expect("open PG platform")
            .shared();
    // assemble 内部会 tokio::spawn 建票计数清扫任务，必须在测试 runtime 内调用；
    // 其 PG DDL 经 block_in_place 执行，故外层使用上面的 multi_thread flavor。
    let app = identity_mount::assemble(&platform).expect("assemble identity_mount router on PG");

    // 每次运行用唯一 device_id，避免同一持久化 PG 库重跑时撞建票限流桶。
    let device = format!(
        "pg-http-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis()
    );
    // 合法 64-hex PKCE verifier（与 crates/platform  PG QR 测试同形）。
    let verifier = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    // 1) 建票：PG 写 identity_qr，并经 identity_qr_create_counter 原子计数。
    let (status, created) = send(
        &app,
        "POST",
        "/api/qr/login",
        Some(json!({ "device_id": device })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "qr create failed: {created}");
    let qr_id = created["qr_id"].as_str().expect("qr_id").to_string();
    let secret = created["secret"].as_str().expect("secret").to_string();
    assert!(
        !qr_id.is_empty() && !secret.is_empty(),
        "ticket ids must be present"
    );

    // 2) 公开 PKCE 绑定（不要求 Bearer）。
    let bind_uri = format!("/api/qr/login/{qr_id}/bind");
    let (status, bound) = send(
        &app,
        "POST",
        &bind_uri,
        Some(json!({
            "secret": secret,
            "verifier": verifier,
            "device_id": "pg-http-dev",
            "platform": "desktop",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "bind failed: {bound}");
    assert_eq!(bound["bound"].as_bool(), Some(true), "bind body: {bound}");

    // 3) 轮询：绑定后票据仍为 pending（bind 不推进到 scanned/approved）。
    let poll_uri = format!("/api/qr/login/{qr_id}?verifier={verifier}");
    let (status, polled) = send(&app, "GET", &poll_uri, None).await;
    assert_eq!(status, StatusCode::OK, "poll failed: {polled}");
    assert_eq!(
        polled["state"].as_str(),
        Some("pending"),
        "poll body: {polled}"
    );

    // 4) 刷新旋转：旧票被置 expired，签发带新 challenge_id/secret 的新票。
    let refresh_uri = format!("/api/qr/login/{qr_id}/refresh");
    let (status, refreshed) = send(
        &app,
        "POST",
        &refresh_uri,
        Some(json!({ "verifier": verifier })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "refresh failed: {refreshed}");
    let new_id = refreshed["challenge_id"]
        .as_str()
        .expect("challenge_id")
        .to_string();
    assert!(
        !new_id.is_empty() && new_id != qr_id,
        "refresh must rotate ticket id"
    );

    // 5) 重放旧票刷新：旧票已 expired，域内 Conflict → HTTP 409（重放撤销在 PG 成立）。
    let (status, replay) = send(
        &app,
        "POST",
        &refresh_uri,
        Some(json!({ "verifier": verifier })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "replay of consumed/expired refresh must be 409: {replay}"
    );

    // qr sweeper 改用 Weak 后不再延长 PlatformState 生命周期：本测试的 Platform 持有
    // PgStorage 自建的 multi-thread runtime，若在 async 测试线程上 drop 会触发 tokio
    // “Cannot drop a runtime in a context where blocking is not allowed”。把 app 与
    // platform 放到 blocking 线程释放（与 open 时同一口径），确认后台任务随之退出。
    tokio::task::spawn_blocking(move || {
        drop(app);
        drop(platform);
    })
    .await
    .expect("drop PG platform on blocking thread");
}
