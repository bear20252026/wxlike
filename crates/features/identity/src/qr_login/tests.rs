//! 由内联 `#[cfg(test)] mod tests` 外迁的单元测试；同 crate，`super::*` 可见生产项。

use super::*;
use crate::testing::db;
use rusqlite::Connection;

const VERIFIER: &str = "0123456789abcdef0123456789abcdef0123456789ab";

fn desktop(conn: &Connection, now: i64) -> (Ticket, String) {
    let reg = crate::device::Registration {
        platform: "desktop".into(),
        label: "MacBook Pro".into(),
        ..Default::default()
    };
    crate::device::register_with(
        &crate::sqlport::SqliteExec(conn),
        "u1",
        "dev-desk0001",
        &reg,
        now,
    )
    .unwrap();
    let ticket = create_with(&crate::sqlport::SqliteExec(conn), now).unwrap();
    bind_with(
        &crate::sqlport::SqliteExec(conn),
        &QrBindInput {
            id: &ticket.id,
            secret: "",
            verifier: VERIFIER,
            device_id: "dev-desk0001",
            platform: "desktop",
            label: "MacBook Pro",
            ip_hint: "192.0.2.10",
            now,
        },
    )
    .unwrap();
    (ticket, VERIFIER.to_string())
}

#[test]
fn happy_path_grants_a_session() {
    let conn = db();
    let (ticket, verifier) = desktop(&conn, 1_000);
    assert_eq!(
        poll_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            &verifier,
            1_100
        )
        .unwrap(),
        PollState::Pending
    );
    let view = scan_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.secret,
        "u1",
        1_200,
    )
    .unwrap();
    assert_eq!(view.label, "MacBook Pro");
    assert_eq!(
        poll_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            &verifier,
            1_300
        )
        .unwrap(),
        PollState::Scanned
    );
    approve_with(&crate::sqlport::SqliteExec(&conn), &ticket.id, "u1", 1_400).unwrap();
    let grant = exchange_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.id,
        &verifier,
        Audience::User,
        "192.0.2.10",
        1_500,
    )
    .unwrap();
    let ctx = crate::session::authenticate_with(
        &crate::sqlport::SqliteExec(&conn),
        &grant.access_token,
        Audience::User,
        1_600,
    )
    .unwrap();
    assert_eq!(ctx.user_id, "u1");
    assert_eq!(ctx.device_id, "dev-desk0001");
}

#[test]
fn qr_copier_cannot_steal_the_session() {
    let conn = db();
    let (ticket, _verifier) = desktop(&conn, 1_000);
    // 第三方拿到二维码内容（secret），能扫，但没有 verifier。
    scan_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.secret,
        "u1",
        1_100,
    )
    .unwrap();
    approve_with(&crate::sqlport::SqliteExec(&conn), &ticket.id, "u1", 1_200).unwrap();
    assert!(matches!(
        poll_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            "attacker-verifier-012345678901234567890123456789",
            1_300
        ),
        Err(IdError::Unauthorized(_))
    ));
    assert!(matches!(
        exchange_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            "attacker-verifier-012345678901234567890123456789",
            Audience::User,
            "",
            1_300
        ),
        Err(IdError::Unauthorized(_))
    ));
}

#[test]
fn scan_alone_is_not_approval() {
    let conn = db();
    let (ticket, verifier) = desktop(&conn, 1_000);
    scan_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.secret,
        "u1",
        1_100,
    )
    .unwrap();
    assert!(
        matches!(
            exchange_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.id,
                &verifier,
                Audience::User,
                "",
                1_200
            ),
            Err(IdError::Conflict(_))
        ),
        "已扫码 ≠ 已授权"
    );
}

#[test]
fn reject_and_expiry_are_terminal() {
    let conn = db();
    let (ticket, verifier) = desktop(&conn, 1_000);
    scan_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.secret,
        "u1",
        1_100,
    )
    .unwrap();
    reject_with(&crate::sqlport::SqliteExec(&conn), &ticket.id, "u1", 1_200).unwrap();
    assert_eq!(
        poll_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            &verifier,
            1_300
        )
        .unwrap(),
        PollState::Rejected
    );
    assert!(exchange_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.id,
        &verifier,
        Audience::User,
        "",
        1_400
    )
    .is_err());

    let (stale, v2) = desktop(&conn, 2_000);
    assert_eq!(
        poll_with(
            &crate::sqlport::SqliteExec(&conn),
            &stale.id,
            &v2,
            2_000 + QR_TTL_MS + 1
        )
        .unwrap(),
        PollState::Expired
    );
}

#[test]
fn two_desktops_race_only_one_wins() {
    let conn = db();
    let (ticket, verifier) = desktop(&conn, 1_000);
    scan_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.secret,
        "u1",
        1_100,
    )
    .unwrap();
    approve_with(&crate::sqlport::SqliteExec(&conn), &ticket.id, "u1", 1_200).unwrap();
    exchange_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.id,
        &verifier,
        Audience::User,
        "",
        1_300,
    )
    .unwrap();
    assert!(matches!(
        exchange_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            &verifier,
            Audience::User,
            "",
            1_400
        ),
        Err(IdError::Conflict(_))
    ));
}

#[test]
fn refresh_kills_the_old_code() {
    let conn = db();
    let (ticket, verifier) = desktop(&conn, 1_000);
    let fresh = refresh_with(
        &crate::sqlport::SqliteExec(&conn),
        &ticket.id,
        &verifier,
        1_100,
    )
    .unwrap();
    assert_ne!(fresh.id, ticket.id);
    assert!(matches!(
        scan_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.secret,
            "u1",
            1_200
        ),
        Err(IdError::Expired) | Err(IdError::NotFound(_))
    ));
    scan_with(
        &crate::sqlport::SqliteExec(&conn),
        &fresh.secret,
        "u1",
        1_300,
    )
    .unwrap();
}

#[test]
fn unbound_and_wrong_scanner_are_rejected() {
    let conn = db();
    let ticket = create_with(&crate::sqlport::SqliteExec(&conn), 1_000).unwrap();
    assert!(
        matches!(
            scan_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.secret,
                "u1",
                1_100
            ),
            Err(IdError::Conflict(_))
        ),
        "没绑设备的码不能扫"
    );
    let (bound, _v) = desktop(&conn, 2_000);
    scan_with(
        &crate::sqlport::SqliteExec(&conn),
        &bound.secret,
        "u1",
        2_100,
    )
    .unwrap();
    assert!(matches!(
        approve_with(&crate::sqlport::SqliteExec(&conn), &bound.id, "u2", 2_200),
        Err(IdError::Forbidden(_))
    ));
}

#[test]
fn bad_verifier_shape() {
    assert!(matches!(
        check_verifier("short"),
        Err(IdError::BadInput("pkce verifier"))
    ));
    assert!(check_verifier(VERIFIER).is_ok());
}

#[test]
fn public_bind_requires_secret_and_is_idempotent() {
    let conn = db();
    let exec = SqliteExec(&conn);
    let ticket = create_with(&exec, 1_000).unwrap();
    // 错误 secret → 401 分类，且不写任何绑定。
    assert!(matches!(
        bind_with_secret_with(
            &exec,
            &QrBindInput {
                id: &ticket.id,
                secret: "wrong-secret",
                verifier: VERIFIER,
                device_id: "dev-desk0001",
                platform: "desktop",
                label: "MBP",
                ip_hint: "",
                now: 1_000,
            },
        ),
        Err(QrBindError::BadSecret)
    ));
    // 正确 secret + verifier → 首次绑定。
    let first = bind_with_secret_with(
        &exec,
        &QrBindInput {
            id: &ticket.id,
            secret: &ticket.secret,
            verifier: VERIFIER,
            device_id: "dev-desk0001",
            platform: "desktop",
            label: "MBP",
            ip_hint: "1.2.3.4",
            now: 1_000,
        },
    )
    .unwrap();
    assert!(first.newly_bound);
    // 同 secret+verifier 重复 → 幂等成功（不覆盖、不报错）。
    let again = bind_with_secret_with(
        &exec,
        &QrBindInput {
            id: &ticket.id,
            secret: &ticket.secret,
            verifier: VERIFIER,
            device_id: "dev-desk0001",
            platform: "desktop",
            label: "MBP",
            ip_hint: "1.2.3.4",
            now: 1_001,
        },
    )
    .unwrap();
    assert!(!again.newly_bound);
    // 不同 verifier → 409 冲突，不覆盖既有 pkce_hash。
    let other_v = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    assert!(matches!(
        bind_with_secret_with(
            &exec,
            &QrBindInput {
                id: &ticket.id,
                secret: &ticket.secret,
                verifier: other_v,
                device_id: "dev-desk0001",
                platform: "desktop",
                label: "MBP",
                ip_hint: "",
                now: 1_002,
            },
        ),
        Err(QrBindError::AlreadyBound)
    ));
    // 不存在 → NotFound。
    assert!(matches!(
        bind_with_secret_with(
            &exec,
            &QrBindInput {
                id: "no-such-id",
                secret: &ticket.secret,
                verifier: VERIFIER,
                device_id: "d",
                platform: "desktop",
                label: "",
                ip_hint: "",
                now: 1_000,
            },
        ),
        Err(QrBindError::NotFound)
    ));
}

#[test]
fn public_bind_rejects_expired_and_consumed() {
    let conn = db();
    let exec = SqliteExec(&conn);
    // 100ms TTL：过期后 bind → Expired。
    let stale = create_with_ttl(&exec, 1_000, 100).unwrap();
    assert!(matches!(
        bind_with_secret_with(
            &exec,
            &QrBindInput {
                id: &stale.id,
                secret: &stale.secret,
                verifier: VERIFIER,
                device_id: "d",
                platform: "desktop",
                label: "",
                ip_hint: "",
                now: 1_200,
            },
        ),
        Err(QrBindError::Expired)
    ));
    // 已兑换（consumed）的票再 bind → AlreadyConsumed。
    let (ticket, verifier) = desktop(&conn, 5_000);
    scan_with(&exec, &ticket.secret, "u1", 5_100).unwrap();
    approve_with(&exec, &ticket.id, "u1", 5_200).unwrap();
    exchange_with(&exec, &ticket.id, &verifier, Audience::User, "", 5_300).unwrap();
    assert!(matches!(
        bind_with_secret_with(
            &exec,
            &QrBindInput {
                id: &ticket.id,
                secret: &ticket.secret,
                verifier: &verifier,
                device_id: "d",
                platform: "desktop",
                label: "",
                ip_hint: "",
                now: 5_400,
            },
        ),
        Err(QrBindError::AlreadyConsumed)
    ));
}

#[test]
fn qr_content_is_the_single_unified_wire() {
    let content = login_qr_content("abc123", "secretXYZ");
    assert_eq!(content, "wxlike://login?qr_id=abc123&secret=secretXYZ");
    let ticket = Ticket {
        id: "q".to_string(),
        secret: "s".to_string(),
        expires_at: 1,
        poll_interval_ms: 2,
    };
    assert_eq!(ticket.qr_content(), "wxlike://login?qr_id=q&secret=s");
    // secret 在串里只出现一次（query 参数），不附带 verifier 等其它凭据。
    assert_eq!(content.matches("secretXYZ").count(), 1);
    assert!(!content.contains("verifier"));
}

/// 服务端 HTTP exchange 走的是 [`consume_exchange_with_device`]（不是
/// identity 会话版 [`exchange_with`]）。这里把冻结契约的不可兑换状态逐一钉死：
/// scanned / rejected 一律 `NotConfirmed`，expired `Expired`，已消费 `AlreadyConsumed`。
#[test]
fn consume_exchange_rejects_non_approved_states() {
    let conn = db();
    let exec = SqliteExec(&conn);

    // scanned：手机只扫了一眼，尚未批准 → 绝不能兑换。
    let (scanned, v_scanned) = desktop(&conn, 1_000);
    scan_with(&exec, &scanned.secret, "u1", 1_100).unwrap();
    assert!(
        matches!(
            consume_exchange_with_device(&exec, &scanned.id, &v_scanned, 1_200, None),
            Err(QrExchangeConsumeError::NotConfirmed)
        ),
        "scanned 不等于 approved，必须 NotConfirmed"
    );

    // rejected：用户明确拒绝 → NotConfirmed（409 QR_NOT_CONFIRMED）。
    let (rejected, v_rejected) = desktop(&conn, 2_000);
    scan_with(&exec, &rejected.secret, "u1", 2_100).unwrap();
    reject_with(&exec, &rejected.id, "u1", 2_200).unwrap();
    assert!(matches!(
        consume_exchange_with_device(&exec, &rejected.id, &v_rejected, 2_300, None),
        Err(QrExchangeConsumeError::NotConfirmed)
    ));

    // expired：超过 TTL → Expired（410 QR_EXPIRED），不进入批准判定。
    let stale = create_with_ttl(&exec, 3_000, 100).unwrap();
    bind_with(
        &exec,
        &QrBindInput {
            id: &stale.id,
            secret: "",
            verifier: VERIFIER,
            device_id: "dev-desk0001",
            platform: "desktop",
            label: "MBP",
            ip_hint: "",
            now: 3_000,
        },
    )
    .unwrap();
    scan_with(&exec, &stale.secret, "u1", 3_050).unwrap();
    approve_with(&exec, &stale.id, "u1", 3_080).unwrap();
    assert!(matches!(
        consume_exchange_with_device(&exec, &stale.id, VERIFIER, 3_200, None),
        Err(QrExchangeConsumeError::Expired)
    ));

    // consumed：一次性票据第二次兑换 → AlreadyConsumed（409 QR_ALREADY_CONSUMED）。
    let (consumed, v_consumed) = desktop(&conn, 4_000);
    scan_with(&exec, &consumed.secret, "u1", 4_100).unwrap();
    approve_with(&exec, &consumed.id, "u1", 4_200).unwrap();
    consume_exchange_with_device(&exec, &consumed.id, &v_consumed, 4_300, None).unwrap();
    assert!(matches!(
        consume_exchange_with_device(&exec, &consumed.id, &v_consumed, 4_400, None),
        Err(QrExchangeConsumeError::AlreadyConsumed)
    ));
}

/// 重复 scan / approve / reject 必须是明确错误（409 语义），不能静默成功或
/// 把状态回退；客户端可据此做幂等重试或提示。
#[test]
fn duplicate_scan_and_decide_are_explicit_conflicts() {
    let conn = db();
    let exec = SqliteExec(&conn);

    let (ticket, _v) = desktop(&conn, 5_000);
    scan_with(&exec, &ticket.secret, "u1", 5_100).unwrap();
    assert!(
        matches!(
            scan_with(&exec, &ticket.secret, "u1", 5_150),
            Err(IdError::Conflict(_))
        ),
        "重复 scan 必须明确冲突"
    );
    approve_with(&exec, &ticket.id, "u1", 5_200).unwrap();
    assert!(
        matches!(
            approve_with(&exec, &ticket.id, "u1", 5_250),
            Err(IdError::Conflict(_))
        ),
        "重复 approve 必须明确冲突"
    );

    let (other, _v2) = desktop(&conn, 6_000);
    scan_with(&exec, &other.secret, "u1", 6_100).unwrap();
    reject_with(&exec, &other.id, "u1", 6_200).unwrap();
    assert!(
        matches!(
            reject_with(&exec, &other.id, "u1", 6_250),
            Err(IdError::Conflict(_))
        ),
        "重复 reject 必须明确冲突"
    );
}

#[path = "../../tests/common/pg.rs"]
mod pg;

/// #684 3B-2b：扫码登录 建码→绑定→扫码→批准→兑换 在真实 PostgreSQL 上的 parity。
#[test]
fn postgres_qr_login_full_flow_and_single_exchange() {
    let Some(()) = pg::with_pg(|exec| {
        let user = pg::unique_tag("pg-qr");
        let dev = format!("{user}-dev");
        pg::seed_user(exec, &user, 1_000);
        let ticket = create_with(exec, 1_000).expect("create ticket on pg");
        bind_with(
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
        .expect("bind on pg");
        scan_with(exec, &ticket.secret, &user, 1_100).expect("scan on pg");
        approve_with(exec, &ticket.id, &user, 1_200).expect("approve on pg");
        let grant = exchange_with(
            exec,
            &ticket.id,
            VERIFIER,
            wxlike_identity::Audience::User,
            "127.0.0.1",
            1_300,
        )
        .expect("exchange on pg");
        assert!(!grant.access_token.is_empty());
        let device = crate::device::get_with(exec, &dev)
            .expect("device query")
            .expect("device adopted on pg");
        assert_eq!(device.user_id, user);
        // 同一挑战只能兑换一次。
        assert!(exchange_with(
            exec,
            &ticket.id,
            VERIFIER,
            wxlike_identity::Audience::User,
            "127.0.0.1",
            1_400
        )
        .is_err());
        pg::cleanup_user(exec, &user);
    }) else {
        return;
    };
}
