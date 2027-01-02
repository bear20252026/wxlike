//! #684 3B-2b：identity 域 PostgreSQL parity（集成测试目标）。
//!
//! 这些用例曾经内联在 `src/**/tests.rs` 的 `#[cfg(test)] mod tests` 中，但
//! identity 的 dev-dependency `wxlike-platform` 反向依赖 identity，导致 lib
//! 单测目标的 `crate::sqlport::SqlExec` 与 platform 链接到的
//! `wxlike_identity::sqlport::SqlExec` 是两份不同 crate 的 trait（E0308）。
//! 放到 integration test 目标后，测试与 `wxlike-platform` 链接同一份 identity
//! rlib，trait 统一；用例、断言与 env-gated 语义保持不变。

use wxlike_identity::{
    device,
    login_challenge::{self, IssueChallengeInput, DEFAULT_LIMITS},
    preferences::{self, JobKind, JobStatus},
    qr_login::{self, QrBindInput},
    refresh::{self, RotateOutcome},
    session, Audience, IdError,
};

#[path = "common/pg.rs"]
mod pg;

const PEPPER: &[u8] = b"test-pepper-not-in-repo";
const VERIFIER: &str = "0123456789abcdef0123456789abcdef0123456789ab";

/// #684 3B-2b：短信登录挑战签发/验证/单次消费在真实 PostgreSQL 上的 parity。
#[tokio::test]
async fn postgres_login_challenge_issue_verify_and_replay() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-lc");
            pg::seed_user(exec, &user, 1_000).await;
            // 每次运行用唯一手机号，避免持久 PG 上的重发节流/过期挑战互相干扰。
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let phone = format!("139{:08}", nanos % 100_000_000);
            let issued = login_challenge::issue_with(
                exec,
                &IssueChallengeInput {
                    phone_raw: &phone,
                    default_cc: "+86",
                    purpose: "login",
                    device_id: "dev-pg-lc",
                    ip: "10.0.0.1",
                    pepper: PEPPER,
                    limits: DEFAULT_LIMITS,
                    now: 1_000,
                },
            )
            .await
            .expect("issue challenge on pg");
            let verified =
                login_challenge::verify_with(exec, &issued.id, &issued.code, PEPPER, 1_100)
                    .await
                    .expect("verify challenge on pg");
            assert_eq!(verified.phone_e164, "+86139".to_string() + &phone[3..]);
            // 同一枚码第二次验证必须失败（单次消费）。
            assert!(matches!(
                login_challenge::verify_with(exec, &issued.id, &issued.code, PEPPER, 1_200).await,
                Err(IdError::Unauthorized(_))
            ));
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}

/// #684 3B-2b：偏好字段补丁与导出作业生命周期在真实 PostgreSQL 上的 parity。
#[tokio::test]
async fn postgres_preferences_patch_and_export_job_lifecycle() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-pref");
            pg::seed_user(exec, &user, 1_000).await;
            let mut patch = std::collections::BTreeMap::new();
            patch.insert("notify.dm".to_string(), "false".to_string());
            let prefs = preferences::patch_with(exec, &user, &patch, "dev-pg", 1_000)
                .await
                .expect("patch on pg");
            assert!(!prefs.get_bool("notify.dm", true));

            let job = preferences::request_export_with(exec, &user, 1_100)
                .await
                .expect("export job on pg");
            assert!(matches!(job.status, JobStatus::Queued));
            let fetched = preferences::job_with(exec, &job.id)
                .await
                .expect("job row")
                .expect("job exists");
            assert_eq!(fetched.kind, JobKind::Export);

            let cancelled = preferences::cancel_with(exec, &job.id, &user, 1_200)
                .await
                .expect("cancel on pg");
            assert!(matches!(cancelled.status, JobStatus::Cancelled));
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}

/// #684 3B-2b：扫码登录 建码→绑定→扫码→批准→兑换 在真实 PostgreSQL 上的 parity。
#[tokio::test]
async fn postgres_qr_login_full_flow_and_single_exchange() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-qr");
            let dev = format!("{user}-dev");
            pg::seed_user(exec, &user, 1_000).await;
            let ticket = qr_login::create_with(exec, 1_000)
                .await
                .expect("create ticket on pg");
            qr_login::bind_with(
                exec,
                &QrBindInput {
                    id: &ticket.id,
                    secret: "",
                    verifier: VERIFIER,
                    device_id: &dev,
                    platform: "desktop",
                    label: "pg",
                    ip_hint: "127.0.0.1",
                    now: 1_000,
                },
            )
            .await
            .expect("bind on pg");
            qr_login::scan_with(exec, &ticket.secret, &user, 1_100)
                .await
                .expect("scan on pg");
            qr_login::approve_with(exec, &ticket.id, &user, 1_200)
                .await
                .expect("approve on pg");
            let grant = qr_login::exchange_with(
                exec,
                &ticket.id,
                VERIFIER,
                Audience::User,
                "127.0.0.1",
                1_300,
            )
            .await
            .expect("exchange on pg");
            assert!(!grant.access_token.is_empty());
            let device = device::get_with(exec, &dev)
                .await
                .expect("device query")
                .expect("device adopted on pg");
            assert_eq!(device.user_id, user);
            // 同一挑战只能兑换一次。
            assert!(qr_login::exchange_with(
                exec,
                &ticket.id,
                VERIFIER,
                Audience::User,
                "127.0.0.1",
                1_400
            )
            .await
            .is_err());
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}

/// #684 3B-2b：刷新令牌轮换在真实 PostgreSQL 上的 parity（env-gated）。
/// 先经会话签发建立存活 access 行，再轮换其 refresh 链；旧令牌在宽限窗口外重放必须被拒。
#[tokio::test]
async fn postgres_refresh_rotation_and_replay_rejected() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-refresh");
            let dev = format!("{user}-dev");
            pg::seed_user(exec, &user, 1_000).await;
            device::register_with(
                exec,
                &user,
                &dev,
                &device::Registration {
                    platform: "desktop".into(),
                    label: "pg".into(),
                    ..Default::default()
                },
                1_000,
            )
            .await
            .expect("register device on pg");
            let grant =
                session::open_default_with(exec, &user, &dev, Audience::User, "127.0.0.1", 1_000)
                    .await
                    .expect("open session on pg");
            let raw = grant.refresh_token.clone();
            let rotated = refresh::rotate_outcome_with(exec, &raw, 2_000)
                .await
                .expect("rotate on pg");
            let RotateOutcome::Rotated(r) = rotated else {
                panic!("first rotation must succeed: {rotated:?}");
            };
            assert_eq!(r.generation, 2);
            assert_eq!(r.sid, grant.sid);
            assert!(!r.refresh_token.is_empty());
            // 宽限窗口（120s）之外重放旧令牌：必须按重放吊销整链。
            let replay_at = 2_000 + refresh::REFRESH_GRACE_MS + 1;
            let replay = refresh::rotate_outcome_with(exec, &raw, replay_at)
                .await
                .expect("replay outcome");
            assert!(matches!(replay, RotateOutcome::Rejected(_)));
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}

/// #684 3B-2b：会话签发/鉴权/登出在真实 PostgreSQL 上的 parity（env-gated）。
/// 与内联 SQLite 用例走同一个 `session::*_with` 端口，仅后端换成 PG。
#[tokio::test]
async fn postgres_session_open_authenticate_logout() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-sess");
            let dev = format!("{user}-dev");
            pg::seed_user(exec, &user, 1_000).await;
            device::register_with(
                exec,
                &user,
                &dev,
                &device::Registration {
                    platform: "desktop".into(),
                    label: "pg".into(),
                    ..Default::default()
                },
                1_000,
            )
            .await
            .expect("register device on pg");
            let grant =
                session::open_default_with(exec, &user, &dev, Audience::User, "127.0.0.1", 1_000)
                    .await
                    .expect("open session on pg");
            assert_eq!(grant.audience, Audience::User);
            let ctx = session::authenticate_with(exec, &grant.access_token, Audience::User, 1_100)
                .await
                .expect("authenticate on pg");
            assert_eq!(ctx.user_id, user);
            assert_eq!(ctx.sid, grant.sid);
            let out = session::logout_with(exec, &user, &grant.sid, 1_200)
                .await
                .expect("logout on pg");
            assert_eq!(out.refresh_revoked, 1);
            assert!(matches!(
                session::authenticate_with(exec, &grant.access_token, Audience::User, 1_300).await,
                Err(IdError::Unauthorized(_))
            ));
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}

/// #684 3B-2b：设备/令牌序列号在真实 PostgreSQL 上的条件 UPSERT 抢占语义 parity。
/// 顺序两次轮换必须单调递增，且 `current_serial` 读到最新值（对应并发主题在 PG 上的落库原语）。
#[tokio::test]
async fn postgres_serial_rotation_is_monotonic_and_current() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let a = session::rotate_serial_with(exec, 1_000)
                .await
                .expect("serial a on pg");
            let b = session::rotate_serial_with(exec, 1_001)
                .await
                .expect("serial b on pg");
            assert!(
                b > a,
                "PG UPSERT ... RETURNING serial must advance: {a} -> {b}"
            );
            let current = session::current_serial_with(exec)
                .await
                .expect("current serial on pg");
            assert_eq!(current, b);
        })
    })
    .await
    else {
        return;
    };
}
