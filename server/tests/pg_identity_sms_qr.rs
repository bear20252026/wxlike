//! #545 线 B 阶段 6：identity_mount 的 SMS 与扫码兑换链路在真实 PostgreSQL 上取证。
//!
//! 与 `server/tests/pg_identity_http.rs` 同一约定：有 `WXLIKE_TEST_PG_URL` 就连真实
//! PG 跑，没设置就开头 return 跳过（**不使用 `#[ignore]`**）。CI 的 `pg-integration`
//! job 在迁移完成后经 `ci/jobs/build/pg_platform_tests.sh` 的 server 段选中本二进制的
//! `postgres_` 族并真实执行。
//!
//! 覆盖三条链路：
//!
//! 1. `postgres_sms_challenge_verify_roundtrip_on_pg`：经 `Db::with_identity_exec`
//!    拿到 identity `SqlExec` 端口，用测试 sender 走 `sms_channel::issue_and_deliver_with`
//!    生成挑战（PG 写 `identity_challenge`），再 `login_challenge::verify_with` 校验
//!    通过并取回 E.164 手机号——证明 SMS challenge/verify 状态机在 PG 后端真实可用。
//! 2. `postgres_sms_http_fail_closed_and_resend_cooldown_on_pg`：默认构建未接短信供应商，
//!    HTTP `POST /api/login/challenge` 必须诚实回 501 `SMS_CHANNEL_NOT_CONFIGURED`
//!    （请求确实经 PG 执行器跑到投递失败，而非 500）；`/api/login/resend` 首次 501、
//!    60s 冷却内第二次 429 `SMS_RESEND_TOO_SOON`。
//! 3. `postgres_qr_exchange_issues_session_and_refresh_rotates_on_pg`：HTTP 建票→公开
//!    PKCE 绑定→经端口播种 scan/approve（模拟手机端批准）→`/api/qr/login/{id}/exchange`
//!    一次性消费票据并由平台门面签发真实 session pair；随后 `/api/auth/refresh` 旋转
//!    签发新 pair。轮换后 120s 宽限窗口内旧 refresh 的首次重放按“响应丢失补发”幂等
//!    返回 200（超窗或二次重放吊销整条链，由 platform 段
//!    `postgres_refresh_rotate_commits_replay_revocation` 在真实 PG 覆盖）。
//!
//! 未覆盖边界：真实短信供应商投递（本构建 `UnconfiguredSmsSender` fail-closed，不回显
//! 验证码）；手机端 scan/approve 的 Bearer 鉴权 HTTP 路径（本测试用端口播种批准状态，
//! 兑换→签发→刷新的 HTTP 链路仍是真实 handler 与 PG）。`/api/keys/rotate` 的 PG 链路
//! 由 `server/tests/pg_security_keys.rs` 单独覆盖。

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use std::net::SocketAddr;
use tower::ServiceExt as _;
use wxlike_identity::login_challenge;
use wxlike_identity::qr_login;
use wxlike_identity::sms_channel;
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

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64
}

fn unique_suffix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as u64
}

/// 测试用短信 sender：投递恒成功，明文码由 `issue_and_deliver_with` 的返回值交给测试，
/// 不经过 HTTP 响应（生产 handler 仍硬编码 fail-closed 的 `UnconfiguredSmsSender`）。
struct OkSmsSender;

impl sms_channel::SmsSender for OkSmsSender {
    fn send_code(
        &self,
        _phone_e164: &str,
        _code: &str,
        _purpose: sms_channel::SmsPurpose,
    ) -> Result<(), sms_channel::SmsSendError> {
        Ok(())
    }
}

/// 打开真实 PG 平台并装配 identity_mount 路由（与 pg_identity_http.rs 同一范式）。
async fn open_pg_app() -> (std::sync::Arc<Platform>, Router) {
    let url = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .expect("WXLIKE_TEST_PG_URL set in PG integration test");
    std::env::set_var("WXLIKE_STORAGE", "postgres");
    std::env::set_var("WXLIKE_PG_URL", &url);
    // SMS handler 的 identity_pepper 在非 dev 缺省环境会 panic；测试显式注入固定 pepper。
    std::env::set_var("WXLIKE_IDENTITY_PEPPER", "pg-stage6-test-pepper");

    let platform =
        tokio::task::spawn_blocking(|| Platform::open_with(None, PlatformOptions::default()))
            .await
            .expect("open PG platform task panicked")
            .expect("open PG platform")
            .shared();
    let app = identity_mount::assemble(&platform).expect("assemble identity_mount router on PG");
    (platform, app)
}

/// 在 spawn_blocking 线程释放 Platform/Router：PgStorage 自建 tokio Runtime，
/// 若在 async worker 上 drop 会触发 “Cannot drop a runtime in an asynchronous context”。
async fn drop_platform_blocking(platform: std::sync::Arc<Platform>, app: Router) {
    tokio::task::spawn_blocking(move || {
        drop(app);
        drop(platform);
    })
    .await
    .expect("blocking platform/router drop panicked");
}

// 与 pg_identity_http.rs 一致用 multi_thread：assemble 的 PG DDL 经 block_in_place 执行。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_sms_challenge_verify_roundtrip_on_pg() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    std::env::set_var("WXLIKE_STORAGE", "postgres");
    std::env::set_var("WXLIKE_PG_URL", &url);

    let platform =
        tokio::task::spawn_blocking(|| Platform::open_with(None, PlatformOptions::default()))
            .await
            .expect("open PG platform task panicked")
            .expect("open PG platform")
            .shared();

    // 唯一手机号/设备，避免持久化 PG 库重跑时撞挑战限速桶。
    let suffix = unique_suffix();
    let phone = format!("139{:08}", suffix % 100_000_000);
    let device = format!("pg-sms-dev-{suffix}");
    let pepper = b"pg-stage6-sms-pepper";
    let now = now_ms();

    let (challenge_id, phone_e164) = {
        let platform = platform.clone();
        let phone = phone.clone();
        tokio::task::spawn_blocking(move || {
            platform.db().with_identity_exec(|exec| {
                let issued = sms_channel::issue_and_deliver_with(
                    exec,
                    &OkSmsSender,
                    &sms_channel::IssueAndDeliverInput {
                        phone_raw: &phone,
                        default_cc: "+86",
                        purpose: sms_channel::SmsPurpose::Login,
                        device_id: &device,
                        ip: "127.0.0.1",
                        pepper,
                        limits: login_challenge::DEFAULT_LIMITS,
                        now,
                    },
                )
                .expect("issue + deliver SMS challenge on PG");
                let verified = login_challenge::verify_with(
                    exec,
                    &issued.id,
                    &issued.code,
                    pepper,
                    now + 1_000,
                )
                .expect("verify SMS challenge on PG");
                (issued.id, verified.phone_e164)
            })
        })
        .await
        .expect("sms domain blocking task panicked")
    };

    assert!(!challenge_id.is_empty(), "challenge id must be present");
    assert_eq!(phone_e164, format!("+86{phone}"), "E.164 normalization");

    // PgStorage 内部 Runtime 必须在阻塞线程释放，避免 async drop panic。
    tokio::task::spawn_blocking(move || drop(platform))
        .await
        .expect("blocking platform drop panicked");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_sms_http_fail_closed_and_resend_cooldown_on_pg() {
    let Some(_url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let (platform, app) = open_pg_app().await;

    // 1) 默认构建短信供应商未配置：challenge 经 PG 执行器跑到投递失败，诚实回 501，
    //    且响应体不得回显验证码（错误体只有稳定分类码）。
    let phone = format!("138{:08}", unique_suffix() % 100_000_000);
    let (status, body) = send(
        &app,
        "POST",
        "/api/login/challenge",
        Some(json!({
            "phone": phone,
            "purpose": "login",
            "default_cc": "+86",
            "device_id": "pg-sms-http-dev",
            "ip": "127.0.0.1"
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_IMPLEMENTED,
        "unconfigured SMS channel must fail closed with 501: {body}"
    );
    assert_eq!(body["error"].as_str(), Some("SMS_CHANNEL_NOT_CONFIGURED"));
    assert!(
        body.get("code").is_none(),
        "challenge error must not echo a verification code: {body}"
    );

    // 2) resend：首次过冷却/参数校验后诚实 501；60s 共享存储冷却内第二次 429。
    // #636 P1：resend 冷却键改为挑战行内已规范化手机号，且挑战必须存在（任意
    // 虚构 challenge_id 不再能当冷却键/写垃圾行）。这里经端口播种一条真实挑战
    // （测试 sender 投递成功），再用其 id 打 HTTP resend；501/429 断言不变。
    let seed_phone = format!("137{:08}", unique_suffix() % 100_000_000);
    let seed_device = format!("pg-sms-resend-dev-{}", unique_suffix());
    let seed_pepper = b"pg-stage6-sms-pepper";
    let seed_now = now_ms();
    let cid = {
        let platform = platform.clone();
        let seed_phone = seed_phone.clone();
        let seed_device = seed_device.clone();
        tokio::task::spawn_blocking(move || {
            platform.db().with_identity_exec(|exec| {
                let issued = sms_channel::issue_and_deliver_with(
                    exec,
                    &OkSmsSender,
                    &sms_channel::IssueAndDeliverInput {
                        phone_raw: &seed_phone,
                        default_cc: "+86",
                        purpose: sms_channel::SmsPurpose::Login,
                        device_id: &seed_device,
                        ip: "127.0.0.1",
                        pepper: seed_pepper,
                        limits: login_challenge::DEFAULT_LIMITS,
                        now: seed_now,
                    },
                )
                .expect("seed challenge for resend cooldown");
                issued.id
            })
        })
        .await
        .expect("seed challenge blocking task panicked")
    };
    let resend_body = json!({ "challenge_id": cid, "purpose": "login" });
    let (s1, b1) = send(&app, "POST", "/api/login/resend", Some(resend_body.clone())).await;
    assert_eq!(
        s1,
        StatusCode::NOT_IMPLEMENTED,
        "first resend still fail-closed 501: {b1}"
    );
    assert_eq!(b1["error"].as_str(), Some("SMS_CHANNEL_NOT_CONFIGURED"));

    let (s2, b2) = send(&app, "POST", "/api/login/resend", Some(resend_body)).await;
    assert_eq!(
        s2,
        StatusCode::TOO_MANY_REQUESTS,
        "second resend within cooldown must be 429: {b2}"
    );
    assert_eq!(b2["error"].as_str(), Some("SMS_RESEND_TOO_SOON"));

    drop_platform_blocking(platform, app).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_qr_exchange_issues_session_and_refresh_rotates_on_pg() {
    let Some(_url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    let (platform, app) = open_pg_app().await;

    let suffix = unique_suffix();
    let device = format!("pg-ex-{suffix}");
    // 合法 64-hex PKCE verifier（与 pg_identity_http.rs 同形）。
    let verifier = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    // 1) HTTP 建票（PG 写 identity_qr + 限流计数）。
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

    // 2) 公开 PKCE 绑定（不要求 Bearer）。
    let bind_uri = format!("/api/qr/login/{qr_id}/bind");
    let (status, bound) = send(
        &app,
        "POST",
        &bind_uri,
        Some(json!({
            "secret": secret,
            "verifier": verifier,
            "device_id": device,
            "platform": "desktop"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "bind failed: {bound}");
    assert_eq!(bound["bound"].as_bool(), Some(true), "bind body: {bound}");

    // 3) 经 identity 端口播种手机端 scan→approve（模拟已登录手机批准；兑换 handler
    //    本身仍是真实 HTTP + PG 消费 + 平台会话签发）。
    let actor = platform
        .register(&format!("pgqr_{suffix}"), "pw")
        .expect("register approving actor");
    {
        let platform = platform.clone();
        let qr_id = qr_id.clone();
        let secret = secret.clone();
        let actor = actor.clone();
        tokio::task::spawn_blocking(move || {
            platform.db().with_identity_exec(|exec| {
                qr_login::scan_with(exec, &secret, &actor, now_ms()).expect("scan ticket");
                qr_login::approve_with(exec, &qr_id, &actor, now_ms()).expect("approve ticket");
            });
        })
        .await
        .expect("seed scan/approve blocking task panicked");
    }

    // 4) HTTP 兑换：一次性消费 approved 票据，平台门面签发真实 session pair。
    let exchange_uri = format!("/api/qr/login/{qr_id}/exchange");
    let (status, exchanged) = send(
        &app,
        "POST",
        &exchange_uri,
        Some(json!({
            "verifier": verifier,
            "device_id": device,
            "platform": "desktop",
            "user_agent": "pg-stage6-test"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "qr exchange failed: {exchanged}");
    let access = exchanged["access_token"]
        .as_str()
        .expect("access_token")
        .to_string();
    let refresh = exchanged["refresh_token"]
        .as_str()
        .expect("refresh_token")
        .to_string();
    let sid = exchanged["sid"].as_str().unwrap_or_default();
    let user_id = exchanged["user_id"].as_str().unwrap_or_default();
    assert!(!access.is_empty() && !refresh.is_empty(), "tokens present");
    assert_ne!(access, refresh, "access/refresh must differ");
    assert!(
        !sid.is_empty() && !user_id.is_empty(),
        "sid/user_id present"
    );

    // 5) /api/auth/refresh HTTP 级 PG 轮换：旧 refresh 一次性失效，签发新 pair。
    let (status, rotated) = send(
        &app,
        "POST",
        "/api/auth/refresh",
        Some(json!({ "refresh_token": refresh })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "refresh rotation failed: {rotated}");
    let new_access = rotated["access_token"]
        .as_str()
        .expect("new access_token")
        .to_string();
    let new_refresh = rotated["refresh_token"]
        .as_str()
        .expect("new refresh_token")
        .to_string();
    assert!(!new_access.is_empty() && !new_refresh.is_empty());
    assert_ne!(new_refresh, refresh, "refresh token must rotate");
    assert_ne!(new_access, new_refresh, "new access/refresh must differ");

    // 6) 轮换后立即重放旧 refresh：落在 120s 宽限窗口内，域层按“响应丢失补发”
    //    幂等再发一枚后继（200），而非误判为重放攻击；超窗/二次重放的整链吊销由
    //    platform 段 postgres_refresh_rotate_commits_replay_revocation 在真实 PG 覆盖。
    let (status, replay) = send(
        &app,
        "POST",
        "/api/auth/refresh",
        Some(json!({ "refresh_token": refresh })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "grace-window replay of rotated refresh must reissue (200): {replay}"
    );
    let grace_refresh = replay["refresh_token"]
        .as_str()
        .expect("grace successor refresh_token")
        .to_string();
    assert!(
        !grace_refresh.is_empty(),
        "grace replay returns a usable refresh"
    );
    assert_ne!(grace_refresh, refresh, "grace successor is a fresh token");
    assert_ne!(
        replay["access_token"].as_str().unwrap_or(""),
        grace_refresh.as_str(),
        "grace pair access/refresh differ"
    );

    // 7) 在 spawn_blocking 线程释放 Platform/Router（PgStorage 自建 runtime），
    //    避免在 async worker 上 drop 触发 runtime shutdown panic。
    drop_platform_blocking(platform, app).await;
}
