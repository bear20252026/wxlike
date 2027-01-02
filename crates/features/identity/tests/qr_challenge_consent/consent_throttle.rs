//! consent_throttle：由 crates/features/identity/tests/qr_challenge_consent.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：同意版本化与用途范围/限流桶恢复。

use super::*;

#[tokio::test]
async fn consent_is_versioned_and_purpose_scoped() {
    let conn = db();
    let r = consent::record_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &consent::ConsentRecordInput {
            user_id: "u1",
            doc: "terms",
            version: "1.0.0",
            purpose: "signup",
            locale: "zh-CN",
            ip_hash: "iphash",
            now: 1_000,
        },
    )
    .await
    .expect("record");
    assert_eq!(r.version, "1.0.0");
    assert!(consent::has_accepted_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u1",
        "terms",
        "1.0.0"
    )
    .await
    .unwrap());
    assert!(
        consent::has_accepted_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            "u1",
            "terms",
            "0.9.0"
        )
        .await
        .unwrap(),
        "旧版本要求已满足"
    );
    assert!(
        !consent::has_accepted_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            "u1",
            "terms",
            "2.0.0"
        )
        .await
        .unwrap(),
        "新版本必须重新征同意"
    );
    // 另一份文件与另一个人都不算数。
    assert!(!consent::has_accepted_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u1",
        "privacy",
        "1.0.0"
    )
    .await
    .unwrap());
    assert!(!consent::has_accepted_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u2",
        "terms",
        "1.0.0"
    )
    .await
    .unwrap());

    // 重复提交同一版本不产生第二条回执（同意记录是法律凭证，要能对上）。
    let again = consent::record_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &consent::ConsentRecordInput {
            user_id: "u1",
            doc: "terms",
            version: "1.0.0",
            purpose: "signup",
            locale: "zh-CN",
            ip_hash: "iphash2",
            now: 2_000,
        },
    )
    .await
    .unwrap();
    assert_eq!(again.agreed_at, 1_000, "已存在的同意不许被改写时间");
    let n: i64 = conn
        .query_row("SELECT COUNT(*) FROM identity_consent", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);

    // 非法 doc/purpose/超长版本一律 BadInput，且不落库。
    for (doc, purpose, version) in [
        ("gdpr", "signup", "1.0.0"),
        ("terms", "sell-data", "1.0.0"),
        ("terms", "signup", &"9".repeat(33)),
        ("terms", "signup", ""),
    ] {
        assert!(
            matches!(
                consent::record_with(
                    &wxlike_identity::sqlport::SqliteExec(&conn),
                    &consent::ConsentRecordInput {
                        user_id: "u1",
                        doc,
                        version,
                        purpose,
                        locale: "zh-CN",
                        ip_hash: "h",
                        now: 3_000,
                    },
                )
                .await,
                Err(IdError::BadInput(_))
            ),
            "{doc}/{purpose}/{version} 应被拒"
        );
    }
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM identity_consent", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    // 版本号比较本身对奇怪输入要稳。
    assert!(
        consent::version_at_least("1.10.0", "1.9.0").unwrap(),
        "按段比数值，不是比字符串"
    );
    assert!(!consent::version_at_least("1.9.0", "1.10.0").unwrap());
}

#[tokio::test]
async fn throttle_locks_the_bucket_then_recovers() {
    let conn = db();
    let limit = throttle::LOGIN_IP;
    let key = throttle::key_ip("5.5.5.5");

    // 还没失败过：放行。
    throttle::check_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &key,
        limit,
        1_000,
    )
    .await
    .expect("empty bucket is open");
    assert!(
        throttle::status_with(&wxlike_identity::sqlport::SqliteExec(&conn), &key)
            .await
            .unwrap()
            .is_none(),
        "没有记录就不该有状态"
    );

    for i in 0..limit.max_attempts {
        throttle::record_failure_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &key,
            limit,
            2_000 + i * 100,
        )
        .await
        .unwrap();
    }
    let e = throttle::check_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &key,
        limit,
        2_600,
    )
    .await
    .expect_err("超阈值必须封");
    let retry_after = match e {
        IdError::RateLimited { retry_after_ms } => retry_after_ms,
        other => panic!("期望限速，实际: {other}"),
    };
    assert!(retry_after > 0 && retry_after <= limit.block_ms);

    // 成功一次即清零：不惩罚已经改正的用户。
    throttle::reset_with(&wxlike_identity::sqlport::SqliteExec(&conn), &key)
        .await
        .unwrap();
    throttle::check_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &key,
        limit,
        2_700,
    )
    .await
    .expect("清零后放行");
    assert!(
        throttle::status_with(&wxlike_identity::sqlport::SqliteExec(&conn), &key)
            .await
            .unwrap()
            .is_none()
    );

    // 窗口自然过期同样解锁，而且封一个桶不影响别的桶。
    let other = throttle::key_ip("6.6.6.6");
    throttle::record_failure_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &other,
        limit,
        2_800,
    )
    .await
    .unwrap();
    for i in 0..limit.max_attempts {
        throttle::record_failure_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &key,
            limit,
            3_000 + i * 100,
        )
        .await
        .unwrap();
    }
    assert!(throttle::check_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &key,
        limit,
        3_500
    )
    .await
    .is_err());
    throttle::check_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &other,
        limit,
        3_500,
    )
    .await
    .expect("别的 IP 不该连坐");
    let far = 3_000 + limit.window_ms + limit.block_ms + 1;
    throttle::check_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &key,
        limit,
        far,
    )
    .await
    .expect("窗口过去后要恢复");

    // step-up 的授权与限速桶彼此独立，别在这里串味。
    assert!(matches!(
        step_up::consume_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            "u1",
            "sid-x",
            "not-a-purpose",
            4_000
        )
        .await,
        Err(IdError::BadInput(_))
    ));
}

/// #684 3B-2b：同意版本化/用途范围与限流桶阻断在真实 PostgreSQL 上的 parity。
#[tokio::test]
async fn postgres_consent_versioned_and_throttle_blocks() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-consent");
            pg::seed_user(exec, &user, 1_000).await;
            let receipt = wxlike_identity::consent::record_with(
                exec,
                &wxlike_identity::consent::ConsentRecordInput {
                    user_id: &user,
                    doc: "terms",
                    version: "1.0.0",
                    purpose: "signup",
                    locale: "zh-CN",
                    ip_hash: "iphash",
                    now: 1_000,
                },
            )
            .await
            .expect("record consent on pg");
            assert_eq!(receipt.version, "1.0.0");
            assert!(
                wxlike_identity::consent::has_accepted_with(exec, &user, "terms", "1.0.0")
                    .await
                    .expect("has_accepted on pg")
            );

            // 限流桶：连续失败达到阈值后，第三次返回的状态必须带未来阻断时间。
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let bucket =
                wxlike_identity::throttle::key_phone(&format!("+86139{:08}", nanos % 100_000_000));
            let limit = wxlike_identity::throttle::Limit {
                max_attempts: 3,
                window_ms: 60_000,
                block_ms: 60_000,
            };
            let mut last = None;
            for _ in 0..3 {
                last = Some(
                    wxlike_identity::throttle::record_failure_with(exec, &bucket, limit, 1_000)
                        .await
                        .expect("record failure on pg"),
                );
            }
            let status = last.expect("three failure records");
            assert!(status.blocked_until > 1_000, "达到阈值后必须在 PG 上阻断");
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}
