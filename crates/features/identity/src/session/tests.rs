//! 由内联 `#[cfg(test)] mod tests` 外迁的单元测试；同 crate，`super::*` 可见生产项。

use super::*;
use crate::testing::db;
use rusqlite::params;

fn device(conn: &Connection, user: &str, id: &str, now: i64) {
    let reg = crate::device::Registration {
        platform: "android".into(),
        ..Default::default()
    };
    crate::device::register_with(&crate::sqlport::SqliteExec(conn), user, id, &reg, now).unwrap();
}

#[test]
fn open_authenticate_logout_roundtrip() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let grant = open_default(
        &conn,
        "u1",
        "dev-aaaa1111",
        Audience::User,
        "1.2.3.4",
        1_000,
    )
    .expect("grant");
    assert_eq!(grant.audience, Audience::User);
    assert!(!grant.audit_label().contains(&grant.access_token));

    let ctx = authenticate_with(
        &crate::sqlport::SqliteExec(&conn),
        &grant.access_token,
        Audience::User,
        1_100,
    )
    .unwrap();
    assert_eq!(ctx.user_id, "u1");
    assert_eq!(ctx.sid, grant.sid);
    assert_eq!(ctx.device_id, "dev-aaaa1111");

    let out = logout_with(&crate::sqlport::SqliteExec(&conn), "u1", &grant.sid, 1_200).unwrap();
    assert_eq!(out.refresh_revoked, 1);
    assert!(out.cache_events.iter().any(|e| e.scope == "session"));
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            Audience::User,
            1_300
        ),
        Err(IdError::Unauthorized(_))
    ));
}

#[test]
fn audience_is_not_interchangeable() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let user_grant = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &user_grant.access_token,
            Audience::Admin,
            1_100
        ),
        Err(IdError::Unauthorized("wrong audience"))
    ));
    let admin_grant =
        open_default(&conn, "u1", "dev-aaaa1111", Audience::Admin, "", 1_000).unwrap();
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &admin_grant.access_token,
            Audience::User,
            1_100
        ),
        Err(IdError::Unauthorized("wrong audience"))
    ));
}

#[test]
fn expired_token_is_rejected_and_purged() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let grant = open(&conn, "u1", "dev-aaaa1111", Audience::User, 10, "", 1_000).unwrap();
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            Audience::User,
            2_000
        ),
        Err(IdError::Unauthorized(_))
    ));
    assert!(list_with(&crate::sqlport::SqliteExec(&conn), "u1", 2_000)
        .unwrap()
        .is_empty());
}

#[test]
fn revoked_device_loses_api_access() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let grant = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
    let out = crate::device::revoke(&conn, "u1", "dev-aaaa1111", 1_100).unwrap();
    assert_eq!(out.sessions, 1);
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            Audience::User,
            1_200
        ),
        Err(IdError::Unauthorized(_))
    ));
}

#[test]
fn unknown_device_cannot_open() {
    let conn = db();
    assert!(matches!(
        open_default(&conn, "u1", "dev-missing0", Audience::User, "", 1_000),
        Err(IdError::NotFound(_))
    ));
}

#[test]
fn serial_rotation_invalidates_every_issued_token() {
    // 上游 `serial_num`：换一次序列号 = 作废之前签发的**全部**令牌。
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let a = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
    let b = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_001).unwrap();
    assert_eq!(
        current_serial_with(&crate::sqlport::SqliteExec(&conn)).unwrap(),
        0
    );
    assert_eq!(
        rotate_serial_with(&crate::sqlport::SqliteExec(&conn), 1_002).unwrap(),
        1
    );
    for grant in [a, b] {
        assert!(matches!(
            authenticate_with(
                &crate::sqlport::SqliteExec(&conn),
                &grant.access_token,
                Audience::User,
                1_100
            ),
            // 与"令牌不存在"完全同形：轮转状态不可被探测。
            Err(IdError::Unauthorized("invalid or expired token"))
        ));
    }
    let fresh = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_100).unwrap();
    authenticate_with(
        &crate::sqlport::SqliteExec(&conn),
        &fresh.access_token,
        Audience::User,
        1_101,
    )
    .unwrap();
    let _ = logout_with(&crate::sqlport::SqliteExec(&conn), "u1", &fresh.sid, 1_102);
}

#[test]
fn concurrent_serial_rotations_return_each_distinct_serial() {
    // M-48：文件库 + 两个真实连接，让 SQLite 写锁真正裁决顺序；
    // 旧实现会在 read-modify-write 窗口里返回重复 serial。
    let file = wxlike_core::test_support::FileDb::new("identity-serial-race");
    {
        let conn = file.connect().unwrap();
        crate::migrate(&conn).unwrap();
    }

    let mut values = Vec::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            handles.push(scope.spawn(|| {
                let conn = file.connect().unwrap();
                let mut out = Vec::new();
                for i in 0..10 {
                    out.push(
                        rotate_serial_with(&crate::sqlport::SqliteExec(&conn), 1_000 + i).unwrap(),
                    );
                }
                out
            }));
        }
        for handle in handles {
            values.extend(handle.join().unwrap());
        }
    });

    values.sort_unstable();
    assert_eq!(
        values,
        (1..=20).collect::<Vec<_>>(),
        "20 次并发轮转必须拿到 1..=20，不允许重复/丢号"
    );
    let conn = file.connect().unwrap();
    assert_eq!(
        current_serial_with(&crate::sqlport::SqliteExec(&conn)).unwrap(),
        20
    );
}

#[test]
fn admin_audience_needs_root_level_and_is_not_reachable_with_user_token() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let user = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
    let rec = token_record_with(&crate::sqlport::SqliteExec(&conn), &user.sid)
        .unwrap()
        .expect("sidecar row");
    assert_eq!(rec.auth_level, AuthLevel::Auth);
    // 手工把级别降到 anon（模拟一行被写坏/被降级签发的会话）。
    conn.execute(
        "UPDATE identity_session_meta SET auth_level = 'anon' WHERE sid = ?1",
        params![user.sid],
    )
    .unwrap();
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &user.access_token,
            Audience::Admin,
            1_100
        ),
        Err(IdError::Unauthorized("wrong audience"))
    ));
    // 用户面同样要求 Auth：anon 侧车一律挡在门外。
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &user.access_token,
            Audience::User,
            1_100
        ),
        Err(IdError::Unauthorized(_))
    ));
    let admin = open_default(&conn, "u1", "dev-aaaa1111", Audience::Admin, "", 1_100).unwrap();
    let rec = token_record_with(&crate::sqlport::SqliteExec(&conn), &admin.sid)
        .unwrap()
        .expect("sidecar row");
    assert_eq!(rec.auth_level, AuthLevel::Root);
    authenticate_with(
        &crate::sqlport::SqliteExec(&conn),
        &admin.access_token,
        Audience::Admin,
        1_101,
    )
    .unwrap();
}

#[test]
fn lifetime_zero_falls_back_and_negative_is_refused() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    // 0 = 没表态 → 用 ACCESS_TTL_MS（上游 GenSecret 的同一条）。
    let dflt = open(&conn, "u1", "dev-aaaa1111", Audience::User, 0, "", 1_000).unwrap();
    assert_eq!(dflt.expires_at, 1_000 + ACCESS_TTL_MS);
    // 负数 = 签一枚已经死的令牌 → 直接拒。
    assert!(matches!(
        open(&conn, "u1", "dev-aaaa1111", Audience::User, -1, "", 1_000),
        Err(IdError::Expired)
    ));
}

#[test]
fn temp_session_carries_no_login_flag_and_cannot_rotate() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let temp = open_temp(
        &conn,
        "u1",
        "dev-aaaa1111",
        Audience::User,
        60_000,
        "",
        1_000,
    )
    .unwrap();
    let rec = token_record_with(&crate::sqlport::SqliteExec(&conn), &temp.sid)
        .unwrap()
        .expect("sidecar row");
    assert!(rec.features.contains(Features::NO_LOGIN));
    assert_eq!(rec.features.to_flags(), "L");
    // 临时认证能过鉴权（它得撑住确认页），但换不出新会话。
    authenticate_with(
        &crate::sqlport::SqliteExec(&conn),
        &temp.access_token,
        Audience::User,
        1_100,
    )
    .unwrap();
    let rotate_outcome = crate::refresh::rotate_outcome_with(
        &crate::sqlport::SqliteExec(&conn),
        &temp.refresh_token,
        1_100,
    )
    .unwrap();
    assert!(matches!(
        rotate_outcome.into_result(),
        Err(IdError::Unauthorized(_))
    ));
}

#[test]
fn corrupt_sidecar_fields_fail_closed() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let grant = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
    conn.execute(
        "UPDATE identity_session_meta SET auth_level = 'roo' WHERE sid = ?1",
        params![grant.sid],
    )
    .unwrap();
    assert!(matches!(
        token_record_with(&crate::sqlport::SqliteExec(&conn), &grant.sid),
        Err(IdError::Corrupt("auth_level"))
    ));
    conn.execute(
        "UPDATE identity_session_meta SET auth_level = 'auth', features = 'VLX' WHERE sid = ?1",
        params![grant.sid],
    )
    .unwrap();
    assert!(matches!(
        token_record_with(&crate::sqlport::SqliteExec(&conn), &grant.sid),
        Err(IdError::Corrupt("features"))
    ));
}

#[test]
fn missing_token_sidecar_fails_closed() {
    // H-34: an access token whose sidecar row disappeared must not
    // authenticate just because the legacy table has no extra constraint.
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    let grant = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
    conn.execute(
        "DELETE FROM identity_session_meta WHERE sid = ?1",
        params![grant.sid],
    )
    .unwrap();
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            Audience::User,
            1_100
        ),
        Err(IdError::Unauthorized("invalid or expired token"))
    ));
}

#[test]
fn token_sidecar_must_belong_to_the_same_user() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    device(&conn, "u2", "dev-bbbb2222", 1_000);
    let grant = open_default(&conn, "u2", "dev-bbbb2222", Audience::User, "", 1_000).unwrap();
    conn.execute(
        "UPDATE identity_session_meta SET user_id = 'u1' WHERE sid = ?1",
        params![grant.sid],
    )
    .unwrap();
    assert!(matches!(
        authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            Audience::User,
            1_100
        ),
        Err(IdError::Unauthorized("invalid or expired token"))
    ));
}

#[test]
fn feature_flags_round_trip_and_reject_unknown_letters() {
    assert_eq!(Features::empty().to_flags(), "");
    assert_eq!(Features::parse("").unwrap(), Features::empty());
    let both = Features::empty()
        .with(Features::VALIDATED)
        .with(Features::NO_LOGIN);
    assert_eq!(both.to_flags(), "VL");
    assert_eq!(Features::parse("LV").unwrap(), both, "字母顺序不表示优先级");
    assert!(matches!(
        Features::parse("V?"),
        Err(IdError::Corrupt("features"))
    ));
    assert!(!Features::empty().contains(Features::NO_LOGIN));
}

#[test]
fn debug_output_redacts_tokens() {
    let grant = SessionGrant {
        sid: "s-1".into(),
        access_token: "access-secret-value".into(),
        refresh_token: "refresh-secret-value".into(),
        expires_at: 42,
        audience: Audience::User,
    };
    let shown = format!("{grant:?}");
    assert!(shown.contains("s-1"));
    assert!(!shown.contains("access-secret-value"), "{shown}");
    assert!(!shown.contains("refresh-secret-value"), "{shown}");
    assert!(shown.contains("<redacted>"));
}

#[test]
fn logout_all_revokes_every_session() {
    let conn = db();
    device(&conn, "u1", "dev-aaaa1111", 1_000);
    device(&conn, "u1", "dev-bbbb2222", 1_000);
    let a = open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000).unwrap();
    let b = open_default(&conn, "u1", "dev-bbbb2222", Audience::User, "", 1_000).unwrap();
    assert_eq!(
        logout_all_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_100).unwrap(),
        2
    );
    assert!(authenticate_with(
        &crate::sqlport::SqliteExec(&conn),
        &a.access_token,
        Audience::User,
        1_200
    )
    .is_err());
    assert!(authenticate_with(
        &crate::sqlport::SqliteExec(&conn),
        &b.access_token,
        Audience::User,
        1_200
    )
    .is_err());
}

#[path = "../../tests/common/pg.rs"]
mod pg;

/// #684 3B-2b：会话签发/鉴权/登出在真实 PostgreSQL 上的 parity（env-gated）。
/// 与上方 SQLite 用例走同一个 `session::*_with` 端口，仅后端换成 PG。
#[test]
fn postgres_session_open_authenticate_logout() {
    let Some(()) = pg::with_pg(|exec| {
        let user = pg::unique_tag("pg-sess");
        let dev = format!("{user}-dev");
        pg::seed_user(exec, &user, 1_000);
        crate::device::register_with(
            exec,
            &user,
            &dev,
            &crate::device::Registration {
                platform: "desktop".into(),
                label: "pg".into(),
                ..Default::default()
            },
            1_000,
        )
        .expect("register device on pg");
        let grant = open_default_with(exec, &user, &dev, Audience::User, "127.0.0.1", 1_000)
            .expect("open session on pg");
        assert_eq!(grant.audience, Audience::User);
        let ctx = authenticate_with(exec, &grant.access_token, Audience::User, 1_100)
            .expect("authenticate on pg");
        assert_eq!(ctx.user_id, user);
        assert_eq!(ctx.sid, grant.sid);
        let out = logout_with(exec, &user, &grant.sid, 1_200).expect("logout on pg");
        assert_eq!(out.refresh_revoked, 1);
        assert!(matches!(
            authenticate_with(exec, &grant.access_token, Audience::User, 1_300),
            Err(IdError::Unauthorized(_))
        ));
        pg::cleanup_user(exec, &user);
    }) else {
        return;
    };
}
