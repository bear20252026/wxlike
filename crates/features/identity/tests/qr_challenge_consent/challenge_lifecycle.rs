//! challenge_lifecycle：由 crates/features/identity/tests/qr_challenge_consent.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：授权边界/过期刷新/单次使用/手机号归一化。

use super::*;

#[tokio::test]
async fn qr_authorization_boundaries() {
    let conn = db();
    let (id, _) = to_approved(&conn, "phone-1").await;

    // 没扫码的账号想替别人批准。
    assert!(matches!(
        qr_login::approve_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &id,
            "phone-2",
            1_300
        )
        .await,
        Err(IdError::Conflict(_)) | Err(IdError::Forbidden(_))
    ));
    // 拿不到 verifier 的人：拍二维码的人只有 secret。
    let err = qr_login::exchange_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &id,
        "wrong-verifier-value-padded-to-the-min-length-xx",
        Audience::User,
        "ip",
        1_300,
    )
    .await
    .expect_err("verifier 不对就不能兑换");
    assert!(
        matches!(err, IdError::Unauthorized(_) | IdError::BadInput(_)),
        "实际: {err}"
    );
    let err = qr_login::poll_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &id,
        "short",
        1_300,
    )
    .await
    .expect_err("过短的 verifier 要拒");
    assert!(matches!(err, IdError::BadInput(_)), "实际: {err}");

    // 兑换成功之前，会话一条也没有；批准者之外的人拿不到任何 sid。
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn qr_expiry_and_refresh_rotate_the_challenge() {
    let conn = db();
    let t = qr_login::create_with(&wxlike_identity::sqlport::SqliteExec(&conn), 1_000)
        .await
        .unwrap();
    device::register_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u",
        DEV,
        &device::Registration {
            platform: "desktop".to_string(),
            ..Default::default()
        },
        1_000,
    )
    .await
    .unwrap();
    qr_login::bind_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &qr_login::QrBindInput {
            id: &t.id,
            secret: "",
            verifier: VERIFIER,
            device_id: DEV,
            platform: "desktop",
            label: "本机",
            ip_hint: "ip",
            now: 1_000,
        },
    )
    .await
    .unwrap();

    // 到期之前的正常换码：旧码立刻作废，新码继承同一份设备与 PKCE 绑定。
    let nt = qr_login::refresh_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &t.id,
        VERIFIER,
        1_500,
    )
    .await
    .expect("refresh");
    assert_ne!(nt.id, t.id);
    let e = qr_login::scan_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &t.secret,
        "phone-1",
        1_600,
    )
    .await
    .err()
    .unwrap_or_else(|| panic!("旧 secret 不能还能扫"));
    assert!(
        matches!(e, IdError::Expired | IdError::Conflict(_)),
        "实际: {e}"
    );
    qr_login::scan_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &nt.secret,
        "phone-1",
        1_600,
    )
    .await
    .expect("新码可扫");
    // verifier 不对的人换不了码。
    assert!(matches!(
        qr_login::refresh_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &nt.id,
            "nope-nope-nope-nope-nope-nope-nope-nope-nope-x",
            1_700
        )
        .await,
        Err(IdError::Unauthorized(_)) | Err(IdError::BadInput(_))
    ));

    // 真正过期：轮询给 Expired（好让桌面去换码），扫码直接 Expired，
    // 而且 expired 之后 refresh 也拒——过期的码不能被"续命"。
    let late = nt.expires_at + 1;
    assert_eq!(
        qr_login::poll_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &nt.id,
            VERIFIER,
            late
        )
        .await
        .unwrap(),
        qr_login::PollState::Expired,
        "过期轮询返回 Expired 而不是报错"
    );
    assert!(matches!(
        qr_login::scan_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &nt.secret,
            "phone-2",
            late
        )
        .await,
        Err(IdError::Expired)
    ));
    assert!(matches!(
        qr_login::refresh_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &nt.id,
            VERIFIER,
            late
        )
        .await,
        Err(IdError::Conflict(_)) | Err(IdError::Expired)
    ));
}

#[tokio::test]
async fn challenge_code_is_single_use_and_attempt_limited() {
    let conn = db();
    let issued = lc::issue_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &lc::IssueChallengeInput {
            phone_raw: "13800000000",
            default_cc: "+86",
            purpose: "login",
            device_id: DEV,
            ip: "9.9.9.1",
            pepper: PEPPER,
            limits: lc::DEFAULT_LIMITS,
            now: 1_000,
        },
    )
    .await
    .expect("issue");
    assert_eq!(issued.code.len(), lc::CODE_DIGITS as usize);

    // 错码：达到上限后一律拒绝，而且不给"差一位"这类线索。
    let wrong = if issued.code == "000000" {
        "111111"
    } else {
        "000000"
    };
    for i in 0..lc::DEFAULT_LIMITS.max_attempts {
        let e = lc::verify_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &issued.id,
            wrong,
            PEPPER,
            1_100 + i * 10,
        )
        .await
        .expect_err("错码必须失败");
        assert!(
            matches!(e, IdError::Unauthorized(_) | IdError::RateLimited { .. }),
            "错码的答复不该更详细: {e}"
        );
    }
    // 上限之后即使给对码也不行。答复必须是"不行"这一类，而且不许区分
    // "码错了"和"次数用完了"——那等于告诉探测者还剩几次机会。
    let e = lc::verify_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &issued.id,
        &issued.code,
        PEPPER,
        1_200,
    )
    .await
    .expect_err("尝试用满后正确码也必须被挡");
    assert!(
        matches!(e, IdError::Unauthorized(_) | IdError::RateLimited { .. }),
        "实际: {e}"
    );

    // 另一个号码的挑战不受影响。
    let other = lc::issue_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &lc::IssueChallengeInput {
            phone_raw: "13900000001",
            default_cc: "+86",
            purpose: "login",
            device_id: DEV,
            ip: "9.9.9.2",
            pepper: PEPPER,
            limits: lc::DEFAULT_LIMITS,
            now: 1_300,
        },
    )
    .await
    .expect("issue 2");
    let v = lc::verify_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &other.id,
        &other.code,
        PEPPER,
        1_400,
    )
    .await
    .expect("verify 2");
    assert!(!v.phone_e164.is_empty());
    // 单次使用：同一码再验一次就没了。
    assert!(matches!(
        lc::verify_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &other.id,
            &other.code,
            PEPPER,
            1_500
        )
        .await,
        Err(IdError::Unauthorized(_))
    ));
}

#[tokio::test]
async fn challenge_phone_normalization_and_resend_window() {
    // 规范化：只吃 E.164 形状，输出永远是 +CC+数字。
    for good in ["+8613800000000", "0086 138-0000-0000", "13800000000"] {
        let n = lc::normalize_phone(good, "+86").unwrap_or_else(|e| panic!("{good} 应可用: {e}"));
        assert!(n.starts_with("+86") && n.chars().all(|c| c.is_ascii_digit() || c == '+'));
    }
    for bad in [
        "",
        "abc",
        "+86",
        "1",
        "13800000000123456789",
        "+861380000000a",
    ] {
        assert!(
            matches!(
                lc::normalize_phone(bad, "+86"),
                Err(IdError::BadInput(_)) | Err(IdError::Forbidden(_))
            ),
            "{bad:?} 必须被拒"
        );
    }

    let conn = db();
    let issued = lc::issue_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &lc::IssueChallengeInput {
            phone_raw: "13700000000",
            default_cc: "+86",
            purpose: "login",
            device_id: DEV,
            ip: "8.8.8.1",
            pepper: PEPPER,
            limits: lc::DEFAULT_LIMITS,
            now: 2_000,
        },
    )
    .await
    .unwrap();
    // 重发窗口内：RateLimited，并且告诉客户端什么时候能再发。
    let e = lc::resend(
        &conn,
        &issued.id,
        PEPPER,
        lc::DEFAULT_LIMITS,
        issued.resend_after - 1,
    )
    .await
    .expect_err("窗口内不许连发");
    assert!(matches!(e, IdError::RateLimited { .. }), "实际: {e}");
    let after = lc::resend(
        &conn,
        &issued.id,
        PEPPER,
        lc::DEFAULT_LIMITS,
        issued.resend_after + 1,
    )
    .await
    .expect("窗口后可以重发");
    assert_ne!(after.code, issued.code, "重发要换新码，旧码就此作废");
    let e = lc::verify_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &issued.id,
        &issued.code,
        PEPPER,
        issued.resend_after + 2,
    )
    .await
    .expect_err("旧码在新码发出后不能继续可用");
    assert!(matches!(e, IdError::Unauthorized(_)), "实际: {e}");
    assert!(matches!(
        lc::resend(&conn, "ghost-id", PEPPER, lc::DEFAULT_LIMITS, 3_000).await,
        Err(IdError::NotFound(_))
    ));
}

/// #684 3B-2b：二维码挑战刷新轮换与单次消费在真实 PostgreSQL 上的 parity。
#[tokio::test]
async fn postgres_qr_challenge_refresh_rotates_and_single_use() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-qrlife");
            let dev = format!("{user}-dev");
            pg::seed_user(exec, &user, 1_000).await;
            let ticket = wxlike_identity::qr_login::create_with(exec, 1_000)
                .await
                .expect("create on pg");
            wxlike_identity::qr_login::bind_with(
                exec,
                &wxlike_identity::qr_login::QrBindInput {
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
            let rotated =
                wxlike_identity::qr_login::refresh_with(exec, &ticket.id, VERIFIER, 1_100)
                    .await
                    .expect("refresh on pg");
            assert_ne!(rotated.id, ticket.id, "刷新必须签发新挑战 id");
            assert!(rotated.expires_at >= 1_100);
            // 旧挑战已消费，再次刷新必须失败（单次使用）。
            assert!(
                wxlike_identity::qr_login::refresh_with(exec, &ticket.id, VERIFIER, 1_200)
                    .await
                    .is_err()
            );
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}
