//! 由内联 `#[cfg(test)] mod tests` 外迁的单元测试；同 crate，`super::*` 可见生产项。

use super::*;
use crate::testing::db;
use rusqlite::params;

const PEPPER: &[u8] = b"test-pepper-not-in-repo";

fn issue_one(conn: &Connection, now: i64) -> ChallengeIssued {
    issue_with(
        &crate::sqlport::SqliteExec(conn),
        &IssueChallengeInput {
            phone_raw: "138 0000 0000",
            default_cc: "+86",
            purpose: "login",
            device_id: "dev-aaaa1111",
            ip: "10.0.0.1",
            pepper: PEPPER,
            limits: DEFAULT_LIMITS,
            now,
        },
    )
    .unwrap()
}

#[test]
fn normalizes_e164() {
    assert_eq!(
        normalize_phone("13800000000", "+86").unwrap(),
        "+8613800000000"
    );
    assert_eq!(
        normalize_phone("+86 138-0000-0000", "+1").unwrap(),
        "+8613800000000"
    );
    assert_eq!(
        normalize_phone("008613800000000", "+1").unwrap(),
        "+8613800000000"
    );
    assert_eq!(
        normalize_phone("(415) 555-0100", "+1").unwrap(),
        "+14155550100"
    );
    assert!(matches!(
        normalize_phone("12345", "+86"),
        Err(IdError::BadInput(_))
    ));
    assert!(matches!(
        normalize_phone("+86abc", "+86"),
        Err(IdError::BadInput(_))
    ));
    assert!(matches!(
        normalize_phone("13800000000", "86"),
        Err(IdError::BadInput(_))
    ));
}

#[test]
fn happy_path_consumes_once() {
    let conn = db();
    let c = issue_one(&conn, 1_000);
    assert!(!format!("{c:?}").contains(&c.code), "Debug 不得打印验证码");
    let v = verify_with(
        &crate::sqlport::SqliteExec(&conn),
        &c.id,
        &c.code,
        PEPPER,
        1_100,
    )
    .unwrap();
    assert_eq!(v.phone_e164, "+8613800000000");
    assert!(
        matches!(
            verify_with(
                &crate::sqlport::SqliteExec(&conn),
                &c.id,
                &c.code,
                PEPPER,
                1_200
            ),
            Err(IdError::Unauthorized(_))
        ),
        "重放必须失败"
    );
}

#[test]
fn wrong_code_expiry_and_attempt_cap() {
    let conn = db();
    let c = issue_one(&conn, 1_000);
    assert!(matches!(
        verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &c.id,
            "000000",
            PEPPER,
            1_100
        ),
        Err(IdError::Unauthorized(_))
    ));
    // 用另一枚挑战测过期，避免被尝试次数影响。
    let stale = issue_with(
        &crate::sqlport::SqliteExec(&conn),
        &IssueChallengeInput {
            phone_raw: "+14155550100",
            default_cc: "+1",
            purpose: "login",
            device_id: "dev-aaaa1111",
            ip: "10.0.0.2",
            pepper: PEPPER,
            limits: DEFAULT_LIMITS,
            now: 2_000,
        },
    )
    .unwrap();
    assert!(matches!(
        verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &stale.id,
            &stale.code,
            PEPPER,
            2_000 + DEFAULT_TTL_MS + 1
        ),
        Err(IdError::Expired)
    ));
    let capped = issue_with(
        &crate::sqlport::SqliteExec(&conn),
        &IssueChallengeInput {
            phone_raw: "+14155550101",
            default_cc: "+1",
            purpose: "login",
            device_id: "dev-aaaa1111",
            ip: "10.0.0.3",
            pepper: PEPPER,
            limits: DEFAULT_LIMITS,
            now: 3_000,
        },
    )
    .unwrap();
    for _ in 0..DEFAULT_MAX_ATTEMPTS {
        let _ = verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &capped.id,
            "999999",
            PEPPER,
            3_100,
        );
    }
    assert!(matches!(
        verify_with(&crate::sqlport::SqliteExec(&conn),  &capped.id, &capped.code, PEPPER, 3_200),
        Err(IdError::Unauthorized(m)) if m.contains("too many")
    ));
}

#[test]
fn attempts_are_counted_only_on_failure() {
    // 上游只在比对失配时 `count+1`。原实现是"进门先加"，输对了也扣一格。
    let conn = db();
    let c = issue_one(&conn, 1_000);
    for _ in 0..2 {
        assert!(verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &c.id,
            "000000",
            PEPPER,
            1_100
        )
        .is_err());
    }
    let attempts: i64 = conn
        .query_row(
            "SELECT attempts FROM identity_challenge WHERE id = ?1",
            params![c.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(attempts, 2, "两次错 = 2，不是 3");
    // 正确那次不该再吃掉配额（这枚码本身仍是单次可用的）。
    verify_with(
        &crate::sqlport::SqliteExec(&conn),
        &c.id,
        &c.code,
        PEPPER,
        1_200,
    )
    .unwrap();
}

#[test]
fn budget_locks_the_credential_across_codes() {
    // 单枚挑战 5 次就到顶；预算拦的是"换一枚码继续试"。
    // 3 枚 × 5 次 = 15 次正好撞到 CODE_BUDGET.max_retries（SMS 每号每小时 5 条
    // 的下发上限在 3 枚这一档还没到，测试因此不会被另一层限速提前挡下）。
    let conn = db();
    let budget = crate::throttle::key_credential("phone", "+8613800000000");
    for round in 0..3 {
        let c = issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "138 0000 0000",
                default_cc: "+86",
                purpose: "login",
                device_id: "dev-aaaa1111",
                ip: "10.0.0.1",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: 1_000 + round,
            },
        )
        .unwrap();
        for _ in 0..5 {
            assert!(verify_with(
                &crate::sqlport::SqliteExec(&conn),
                &c.id,
                "000000",
                PEPPER,
                1_000 + round
            )
            .is_err());
        }
    }
    assert_eq!(
        crate::throttle::budget_attempts_with(&crate::sqlport::SqliteExec(&conn), &budget).unwrap(),
        15,
        "重发不得清零预算（与上游 :0: 的分歧点）"
    );
    let last = issue_with(
        &crate::sqlport::SqliteExec(&conn),
        &IssueChallengeInput {
            phone_raw: "138 0000 0000",
            default_cc: "+86",
            purpose: "login",
            device_id: "dev-aaaa1111",
            ip: "10.0.0.1",
            pepper: PEPPER,
            limits: DEFAULT_LIMITS,
            now: 2_000,
        },
    )
    .unwrap();
    // 预算见底之后：**连码都不比**（顺序与上游一致），且正确的码也一样失败。
    assert!(matches!(
        verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &last.id,
            &last.code,
            PEPPER,
            2_001
        ),
        Err(IdError::RateLimited { .. })
    ));
}

#[test]
fn success_retires_sibling_codes_of_the_same_credential() {
    let conn = db();
    let a = issue_one(&conn, 1_000);
    let b = issue_with(
        &crate::sqlport::SqliteExec(&conn),
        &IssueChallengeInput {
            phone_raw: "138 0000 0000",
            default_cc: "+86",
            purpose: "login",
            device_id: "dev-aaaa1111",
            ip: "10.0.0.2",
            pepper: PEPPER,
            limits: DEFAULT_LIMITS,
            now: 1_001,
        },
    )
    .unwrap();
    verify_with(
        &crate::sqlport::SqliteExec(&conn),
        &a.id,
        &a.code,
        PEPPER,
        1_100,
    )
    .unwrap();
    // 同一手机号+用途下的另一枚码即便自己没被用过，也不能再换会话。
    assert!(matches!(
        verify_with(
            &crate::sqlport::SqliteExec(&conn),
            &b.id,
            &b.code,
            PEPPER,
            1_101
        ),
        Err(IdError::Unauthorized(_))
    ));
}

#[test]
fn issuing_sweeps_expired_rows() {
    let conn = db();
    let stale = issue_one(&conn, 1_000);
    let horizon = 1_000 + DEFAULT_TTL_MS + 1;
    let before: i64 = conn
        .query_row("SELECT COUNT(*) FROM identity_challenge", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before, 1);
    issue_with(
        &crate::sqlport::SqliteExec(&conn),
        &IssueChallengeInput {
            phone_raw: "139 0000 0001",
            default_cc: "+86",
            purpose: "login",
            device_id: "dev-bbbb2222",
            ip: "10.0.0.5",
            pepper: PEPPER,
            limits: DEFAULT_LIMITS,
            now: horizon,
        },
    )
    .unwrap();
    let left: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM identity_challenge WHERE id = ?1",
            params![stale.id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0, "过期未消费的旧挑战必须在下发时被扫掉");
}

#[test]
fn code_is_bound_to_device_and_purpose() {
    let conn = db();
    let c = issue_one(&conn, 1_000);
    // 同一个码换设备：摘要输入不同，必须对不上。
    let other = issue_with(
        &crate::sqlport::SqliteExec(&conn),
        &IssueChallengeInput {
            phone_raw: "+8613900000000",
            default_cc: "+86",
            purpose: "reset",
            device_id: "dev-bbbb2222",
            ip: "10.0.0.9",
            pepper: PEPPER,
            limits: DEFAULT_LIMITS,
            now: 1_000,
        },
    )
    .unwrap();
    assert!(verify_with(
        &crate::sqlport::SqliteExec(&conn),
        &other.id,
        &c.code,
        PEPPER,
        1_100
    )
    .is_err());
}

#[test]
fn resend_invalidates_old_code() {
    let conn = db();
    let c = issue_one(&conn, 1_000);
    assert!(matches!(
        resend(&conn, &c.id, PEPPER, DEFAULT_LIMITS, 1_100),
        Err(IdError::RateLimited { .. })
    ));
    let c2 = resend(
        &conn,
        &c.id,
        PEPPER,
        DEFAULT_LIMITS,
        1_000 + DEFAULT_RESEND_MS,
    )
    .unwrap();
    assert_ne!(c2.id, c.id);
    assert!(verify_with(
        &crate::sqlport::SqliteExec(&conn),
        &c.id,
        &c.code,
        PEPPER,
        1_000 + DEFAULT_RESEND_MS + 1
    )
    .is_err());
    verify_with(
        &crate::sqlport::SqliteExec(&conn),
        &c2.id,
        &c2.code,
        PEPPER,
        1_000 + DEFAULT_RESEND_MS + 2,
    )
    .unwrap();
}

#[test]
fn per_phone_rate_limit_blocks_sixth_sms() {
    let conn = db();
    for i in 0..crate::throttle::SMS_PHONE.max_attempts {
        issue_one(&conn, 1_000 + i);
    }
    assert!(matches!(
        issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "138 0000 0000",
                default_cc: "+86",
                purpose: "login",
                device_id: "dev-aaaa1111",
                ip: "10.0.0.1",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: 2_000,
            },
        ),
        Err(IdError::RateLimited { .. })
    ));
}

#[test]
fn unknown_challenge_is_generic() {
    let conn = db();
    let err = verify_with(
        &crate::sqlport::SqliteExec(&conn),
        "nope",
        "123456",
        PEPPER,
        1_000,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        IdError::Unauthorized("invalid or expired code")
    ));
}

#[test]
fn bad_purpose_rejected() {
    let conn = db();
    assert!(matches!(
        issue_with(
            &crate::sqlport::SqliteExec(&conn),
            &IssueChallengeInput {
                phone_raw: "13800000000",
                default_cc: "+86",
                purpose: "admin_override",
                device_id: "",
                ip: "10.0.0.1",
                pepper: PEPPER,
                limits: DEFAULT_LIMITS,
                now: 1_000,
            },
        ),
        Err(IdError::BadInput("purpose"))
    ));
}

#[path = "../../tests/common/pg.rs"]
mod pg;

/// #684 3B-2b：短信登录挑战签发/验证/单次消费在真实 PostgreSQL 上的 parity。
#[test]
fn postgres_login_challenge_issue_verify_and_replay() {
    let Some(()) = pg::with_pg(|exec| {
        let user = pg::unique_tag("pg-lc");
        pg::seed_user(exec, &user, 1_000);
        // 每次运行用唯一手机号，避免持久 PG 上的重发节流/过期挑战互相干扰。
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let phone = format!("139{:08}", nanos % 100_000_000);
        let issued = issue_with(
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
        .expect("issue challenge on pg");
        let verified = verify_with(exec, &issued.id, &issued.code, PEPPER, 1_100)
            .expect("verify challenge on pg");
        assert_eq!(verified.phone_e164, "+86139".to_string() + &phone[3..]);
        // 同一枚码第二次验证必须失败（单次消费）。
        assert!(matches!(
            verify_with(exec, &issued.id, &issued.code, PEPPER, 1_200),
            Err(IdError::Unauthorized(_))
        ));
        pg::cleanup_user(exec, &user);
    }) else {
        return;
    };
}
