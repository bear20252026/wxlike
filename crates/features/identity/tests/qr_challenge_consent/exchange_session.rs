//! exchange_session：由 crates/features/identity/tests/qr_challenge_consent.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：扫码换绑/设备归属/快乐路径/中间态。

use super::*;

/// 批准之后设备必须以批准者的名义存在，并且会话挂在这台设备上。
#[test]
fn exchange_adopts_the_device_for_the_account_that_approved_it() {
    let conn = db();
    let (id, _) = to_approved(&conn, "phone-1");
    assert!(
        device::get_with(&wxlike_identity::sqlport::SqliteExec(&conn), DEV)
            .unwrap()
            .is_none(),
        "批准之前不该有设备行"
    );

    let grant = qr_login::exchange_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &id,
        VERIFIER,
        Audience::User,
        "1.2.3.4",
        1_400,
    )
    .expect("exchange");
    let row = device::get_with(&wxlike_identity::sqlport::SqliteExec(&conn), DEV)
        .unwrap()
        .expect("兑换要登记设备");
    assert_eq!(row.user_id, "phone-1", "设备归属必须是批准这次登录的账号");
    assert_eq!(row.platform, "desktop", "bind 上报的平台要如实带过去");
    let ctx = session::authenticate_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &grant.access_token,
        Audience::User,
        1_500,
    )
    .unwrap();
    assert_eq!(
        (ctx.user_id.as_str(), ctx.device_id.as_str()),
        ("phone-1", DEV)
    );
}

/// 攻击路径：攻击者先拿同一个 device_id 注册成自己的设备，等受害者扫码批准。
/// 绝不能因此把受害者的会话挂到攻击者的设备行上。
#[test]
fn another_accounts_device_id_is_not_hijacked() {
    let conn = db();
    device::register_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "attacker",
        DEV,
        &device::Registration {
            platform: "desktop".to_string(),
            ..Default::default()
        },
        1_000,
    )
    .expect("attacker registers the id first");

    let (id, _) = to_approved(&conn, "victim");
    let err = qr_login::exchange_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &id,
        VERIFIER,
        Audience::User,
        "ip",
        1_400,
    )
    .expect_err("已属于别人的 device_id 不能被抢用");
    assert!(matches!(err, IdError::NotFound(_)), "实际: {err}");

    // 归属没有被动过，也没有产生任何会话。
    assert_eq!(
        device::get_with(&wxlike_identity::sqlport::SqliteExec(&conn), DEV)
            .unwrap()
            .unwrap()
            .user_id,
        "attacker"
    );
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    // 挑战已被消费：这条路不能重试到成功。
    assert!(matches!(
        qr_login::exchange_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &id,
            VERIFIER,
            Audience::User,
            "ip",
            1_500
        ),
        Err(IdError::Conflict(_))
    ));
}

#[test]
fn qr_happy_path_issues_exactly_one_session() {
    let conn = db();
    let (id, _) = to_approved(&conn, "phone-1");
    assert_eq!(
        qr_login::poll_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &id,
            VERIFIER,
            1_300
        )
        .unwrap(),
        qr_login::PollState::Approved
    );

    let grant = qr_login::exchange_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &id,
        VERIFIER,
        Audience::User,
        "1.2.3.4",
        1_400,
    )
    .expect("exchange");
    let ctx = session::authenticate_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &grant.access_token,
        Audience::User,
        1_500,
    )
    .unwrap();
    assert_eq!(
        ctx.user_id, "phone-1",
        "会话属于批准它的那个账号，不是扫码提示里的人"
    );

    // 兑换之后码就死了。
    assert!(matches!(
        qr_login::exchange_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &id,
            VERIFIER,
            Audience::User,
            "ip",
            1_600
        ),
        Err(IdError::Conflict(_))
    ));
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1,
        "一次批准只许产生一条会话"
    );
}

#[test]
fn qr_intermediate_states_are_not_a_session() {
    let conn = db();
    let t = qr_login::create_with(&wxlike_identity::sqlport::SqliteExec(&conn), 1_000).unwrap();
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
    .unwrap();

    // 没绑定设备的码：扫不了。
    assert!(matches!(
        qr_login::scan_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &t.secret,
            "phone-1",
            1_100
        ),
        Err(IdError::Conflict(_))
    ));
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
    .unwrap();

    // 已绑定：仍然扫不了批准、换不了会话。
    assert!(matches!(
        qr_login::approve_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &t.id,
            "phone-1",
            1_100
        ),
        Err(IdError::Conflict(_))
    ));
    assert!(matches!(
        qr_login::exchange_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &t.id,
            VERIFIER,
            Audience::User,
            "ip",
            1_100
        ),
        Err(IdError::Conflict(_))
    ));

    // 已扫码、未批准：这是最关键的一格——"手机看了一眼"不等于用户同意。
    qr_login::scan_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &t.secret,
        "phone-1",
        1_200,
    )
    .unwrap();
    let err = qr_login::exchange_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &t.id,
        VERIFIER,
        Audience::User,
        "ip",
        1_300,
    )
    .expect_err("scanned 不等于 approved");
    assert!(matches!(err, IdError::Conflict(_)), "实际: {err}");
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[path = "../common/pg.rs"]
mod pg;

/// #684 3B-2b：扫码兑换在真实 PostgreSQL 上采用批准者设备并只开一条会话的 parity。
#[test]
fn postgres_qr_exchange_adopts_device_and_single_use() {
    let Some(()) = pg::with_pg(|exec| {
        let user = pg::unique_tag("pg-exch");
        let dev = format!("{user}-dev");
        pg::seed_user(exec, &user, 1_000);
        let ticket = wxlike_identity::qr_login::create_with(exec, 1_000).expect("create on pg");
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
        .expect("bind on pg");
        wxlike_identity::qr_login::scan_with(exec, &ticket.secret, &user, 1_100)
            .expect("scan on pg");
        wxlike_identity::qr_login::approve_with(exec, &ticket.id, &user, 1_200)
            .expect("approve on pg");
        let grant = wxlike_identity::qr_login::exchange_with(
            exec,
            &ticket.id,
            VERIFIER,
            wxlike_identity::Audience::User,
            "127.0.0.1",
            1_300,
        )
        .expect("exchange on pg");
        assert!(!grant.access_token.is_empty());
        let device = wxlike_identity::device::get_with(exec, &dev)
            .expect("device query")
            .expect("device adopted on pg");
        assert_eq!(device.user_id, user);
        // 同一挑战只能兑换一次。
        assert!(wxlike_identity::qr_login::exchange_with(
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
