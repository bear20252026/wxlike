//! 由内联 `#[cfg(test)] mod tests` 外迁的单元测试；同 crate，`super::*` 可见生产项。

use super::*;
use crate::testing::db;
use rusqlite::params;
use rusqlite::Connection;

fn session_row(conn: &Connection, sid: &str, now: i64) {
    conn.execute(
        "INSERT INTO sessions(token, user_id, created_at, expires_at, sid, device_id, \
             device_name, ip, last_seen, audience) \
             VALUES(?1, 'u1', ?2, ?3, ?4, 'dev-aaaa1111', 'Pixel', '127.0.0.1', ?2, 'user')",
        params![format!("tok-{sid}"), now, now + 1_000, sid],
    )
    .unwrap();
}

/// 测试专用：事务内跑端口版轮换并把 [`RotateOutcome`] 转成 [`Rotated`]，
/// 等价于已删除的 SQLite 薄包装 `rotate`。生产入口是 `rotate_outcome_with`
/// （调用方负责事务与提交），这里只给测试省掉样板。
async fn rotate(conn: &Connection, raw: &str, now: i64) -> Result<Rotated> {
    use crate::sqlport::SqliteExec;
    let tx = conn.unchecked_transaction().expect("rotate tx");
    let outcome = rotate_outcome_with(&SqliteExec(&tx), raw, now).await?;
    tx.commit().expect("rotate commit");
    outcome.into_result()
}

#[tokio::test]
async fn rotation_advances_generation() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let first = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    let second = rotate(&conn, &first, 1_100).await.unwrap();
    assert_eq!(second.generation, 2);
    assert_ne!(second.refresh_token, first);
    let third = rotate(&conn, &second.refresh_token, 1_200).await.unwrap();
    assert_eq!(third.generation, 3);
    assert_eq!(
        chain_of_with(&crate::sqlport::SqliteExec(&conn), "s1")
            .await
            .unwrap()
            .len(),
        3
    );
}

/// 服务端已轮换、响应死在回程：宽限窗口内重试必须拿到可用后继，链不受损。
/// 这是"用几天突然要重新登录"的根因回归用例。
#[tokio::test]
async fn grace_reissues_after_lost_response() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let first = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    let _second = rotate(&conn, &first, 1_100).await.unwrap();
    // 客户端没收到响应，120 秒内用旧令牌重试 → 补发一枚新后继。
    let recovered = rotate(&conn, &first, 1_200).await.unwrap();
    assert_eq!(recovered.generation, 3);
    // 补发的令牌本身可用，链继续往下走。
    let next = rotate(&conn, &recovered.refresh_token, 1_250)
        .await
        .unwrap();
    assert_eq!(next.generation, 4);
}

/// 宽限只给一次：同一枚旧令牌再来一次就是真重放，整链连根拔起。
#[tokio::test]
async fn second_grace_replay_kills_the_chain() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let first = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    let _second = rotate(&conn, &first, 1_100).await.unwrap();
    let recovered = rotate(&conn, &first, 1_200).await.unwrap();
    let err = rotate(&conn, &first, 1_300).await.unwrap_err();
    assert!(matches!(err, IdError::Unauthorized(m) if m.contains("replay")));
    // 攻击者重放之后，合法客户端手里的新令牌也必须失效。
    assert!(matches!(
        rotate(&conn, &recovered.refresh_token, 1_400).await,
        Err(IdError::Unauthorized(_))
    ));
}

/// 超出宽限窗口：不存在"补发"这回事，直接按重放吊销。
#[tokio::test]
async fn replay_after_grace_window_kills_the_chain() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let first = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    let second = rotate(&conn, &first, 1_100).await.unwrap();
    let late = 1_100 + REFRESH_GRACE_MS + 1;
    let err = rotate(&conn, &first, late).await.unwrap_err();
    assert!(matches!(err, IdError::Unauthorized(m) if m.contains("replay")));
    assert!(matches!(
        rotate(&conn, &second.refresh_token, late + 1).await,
        Err(IdError::Unauthorized(_))
    ));
}

/// 滑动续期：后继令牌的过期时间是 `now + REFRESH_TTL`，不是继承旧行的绝对期限。
#[tokio::test]
async fn successor_expiry_slides_forward() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let first = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    let later = 1_900;
    let rotated = rotate(&conn, &first, later).await.unwrap();
    assert_eq!(rotated.expires_at, later + REFRESH_TTL_MS);
    // 旧行是 1_000 + 30 天；滑动后必须比它更晚，否则等于没续期。
    assert!(rotated.expires_at > 1_000 + REFRESH_TTL_MS);
}

#[tokio::test]
async fn expired_and_unknown_are_rejected() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let raw = issue_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        10,
        1_000,
    )
    .await
    .unwrap();
    assert!(matches!(
        rotate(&conn, &raw, 5_000).await,
        Err(IdError::Expired)
    ));
    assert!(matches!(
        rotate(&conn, "not-a-token", 1_000).await,
        Err(IdError::Unauthorized(_))
    ));
}

#[tokio::test]
async fn signer_refuses_weak_key_and_bad_lifetime() {
    // 上游 `Init`：`len(key) < sha256.Size` 与 `ExpireIn <= 0` 都是**启动期**错误。
    assert!(matches!(
        TicketSigner::new(b"short", 1, 60),
        Err(IdError::BadInput("ticket key missing or too short"))
    ));
    let key = [7u8; MIN_TICKET_KEY_BYTES];
    assert!(matches!(
        TicketSigner::new(&key, 1, 0),
        Err(IdError::BadInput("ticket expiration value"))
    ));
    assert!(TicketSigner::new(&key, 1, 60).is_ok());
}

#[tokio::test]
async fn ticket_round_trip_carries_every_layout_field() {
    let key = [9u8; MIN_TICKET_KEY_BYTES];
    let signer = TicketSigner::new(&key, 3, 120).unwrap();
    let (token, expires) = signer
        .mint(&TicketMintInput {
            user_id: "u_alice",
            sid: "sid0123456789abcdef0123456",
            generation: 7,
            level: crate::session::AuthLevel::Auth,
            features: crate::session::Features::empty().with(crate::session::Features::VALIDATED),
            lifetime_secs: 0,
            now_secs: 1_000,
        })
        .unwrap();
    assert_eq!(expires, 1_120, "0 = 用配置缺省");
    let got = signer.verify(&token, 1_001).unwrap();
    assert_eq!(got.user_id, "u_alice");
    assert_eq!(got.generation, 7);
    assert_eq!(got.serial, 3);
    assert_eq!(got.level, crate::session::AuthLevel::Auth);
    assert!(got.features.contains(crate::session::Features::VALIDATED));
}

#[tokio::test]
async fn forged_and_rotated_tickets_are_indistinguishable() {
    let key = [11u8; MIN_TICKET_KEY_BYTES];
    let signer = TicketSigner::new(&key, 1, 60).unwrap();
    let (token, _) = signer
        .mint(&TicketMintInput {
            user_id: "u_a",
            sid: "s",
            generation: 1,
            level: crate::session::AuthLevel::Auth,
            features: crate::session::Features::empty(),
            lifetime_secs: 60,
            now_secs: 1_000,
        })
        .unwrap();
    let other = TicketSigner::new(&[12u8; MIN_TICKET_KEY_BYTES], 1, 60).unwrap();
    let by_wrong_key = other.verify(&token, 1_001).unwrap_err();
    let rotated = TicketSigner::new(&key, 2, 60).unwrap();
    let by_rotated_serial = rotated.verify(&token, 1_001).unwrap_err();
    // 上游同一条：签名不符与序列号不符都是 ErrFailed。
    assert_eq!(format!("{by_wrong_key}"), format!("{by_rotated_serial}"));
    assert!(matches!(by_wrong_key, IdError::Unauthorized(_)));
    // 结构问题才是另一类错（能区分"胡乱输入"与"别人的真令牌"）。
    assert!(matches!(
        signer.verify("deadbeef", 1_001),
        Err(IdError::BadInput(_))
    ));
    assert!(matches!(
        signer.verify(&format!("{token}.."), 1_001),
        Err(IdError::BadInput(_))
    ));
}

#[tokio::test]
async fn ticket_expiry_uses_the_one_second_skew() {
    let key = [13u8; MIN_TICKET_KEY_BYTES];
    let signer = TicketSigner::new(&key, 1, 60).unwrap();
    let (token, expires) = signer
        .mint(&TicketMintInput {
            user_id: "u_a",
            sid: "s",
            generation: 1,
            level: crate::session::AuthLevel::Auth,
            features: crate::session::Features::empty(),
            lifetime_secs: 60,
            now_secs: 1_000,
        })
        .unwrap();
    assert_eq!(expires, 1_060);
    // 还剩 1 秒 = 上游的 `expires.Before(now+1s)`：按已过期处理。
    assert!(matches!(
        signer.verify(&token, 1_059),
        Err(IdError::Expired)
    ));
    assert!(signer.verify(&token, 1_058).is_ok());
    // 负寿命：上游 `rec.Lifetime < 0 → ErrExpired`，拒签。
    assert!(matches!(
        signer.mint(&TicketMintInput {
            user_id: "u_a",
            sid: "s",
            generation: 1,
            level: crate::session::AuthLevel::Auth,
            features: crate::session::Features::empty(),
            lifetime_secs: -1,
            now_secs: 1_000,
        }),
        Err(IdError::Expired)
    ));
}

#[tokio::test]
async fn lifetime_zero_uses_default_and_negative_refuses_to_issue() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    // 0 → 缺省 30 天（上游 GenSecret 的 "rec.Lifetime == 0" 分支）。
    let raw = issue_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        0,
        1_000,
    )
    .await
    .unwrap();
    let row = find_with(&crate::sqlport::SqliteExec(&conn), &raw)
        .await
        .unwrap()
        .expect("row");
    assert_eq!(row.expires_at, 1_000 + REFRESH_TTL_MS);
    // 负数：拒签，库里不留行。
    assert!(matches!(
        issue_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "dev-aaaa1111",
            Audience::User,
            -1,
            1_000
        )
        .await,
        Err(IdError::Expired)
    ));
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM identity_refresh", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn temp_auth_chain_is_killed_instead_of_rotated() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let raw = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    // 直接落一条带 `L` 的侧车行：等价于 `session::open_temp` 的产物，
    // 但不必把 device 注册那套搬进本模块的测试里。
    conn.execute(
            "INSERT INTO identity_session_meta(sid, user_id, auth_level, features, serial, issued_at, expires_at) VALUES('s1', 'u1', 'auth', 'L', 0, 1000, 61000)",
            [],
        )
        .unwrap();
    let err = rotate(&conn, &raw, 1_100).await.unwrap_err();
    assert!(
        matches!(err, IdError::Unauthorized(m) if m.contains("temp auth")),
        "{err:?}"
    );
    // 整条链作废：再来一次也只能是失败，而不是"又试一次"。
    assert!(chain_of_with(&crate::sqlport::SqliteExec(&conn), "s1")
        .await
        .unwrap()
        .iter()
        .all(|row| row.revoked_at.is_some()));
}

#[tokio::test]
async fn device_revocation_kills_refresh() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let raw = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    assert_eq!(
        revoke_device_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "dev-aaaa1111",
            1_100
        )
        .await
        .unwrap(),
        1
    );
    assert!(matches!(
        rotate(&conn, &raw, 1_200).await,
        Err(IdError::Unauthorized(_))
    ));
}

#[tokio::test]
async fn deleting_the_session_kills_refresh() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let raw = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    conn.execute("DELETE FROM sessions WHERE sid = 's1'", [])
        .unwrap();
    assert!(matches!(
        rotate(&conn, &raw, 1_200).await,
        Err(IdError::Unauthorized("session revoked"))
    ));
}

/// P2-1：已使用的旧 refresh 落在 120s 宽限窗口内，但 access 会话已被登出/
/// 设备下线删除（refresh 链本身尚未吊销）时，宽限补发不得 mint 新后继，
/// 必须按会话消失吊销整链——登出优先于丢包宽限。
#[tokio::test]
async fn grace_replay_after_access_deleted_does_not_mint_successor() {
    let conn = db();
    session_row(&conn, "s1", 1_000);
    let raw = issue_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "s1",
        "dev-aaaa1111",
        Audience::User,
        1_000,
    )
    .await
    .unwrap();
    // 先正常轮换一次：raw 变为已使用（used_at 落值），进入宽限窗口语义。
    let _second = rotate(&conn, &raw, 1_100).await.unwrap();
    // 删掉 access 行但不吊销 refresh 链，隔离宽限分支的 access 存活检查。
    conn.execute("DELETE FROM sessions WHERE sid = 's1'", [])
        .unwrap();
    let err = rotate(&conn, &raw, 1_200).await.unwrap_err();
    assert!(matches!(err, IdError::Unauthorized(_)), "{err:?}");
    assert!(chain_of_with(&crate::sqlport::SqliteExec(&conn), "s1")
        .await
        .unwrap()
        .iter()
        .all(|row| row.revoked_at.is_some()));
}

#[tokio::test]
async fn rotated_debug_output_redacts_refresh_token() {
    let rotated = Rotated {
        sid: "s-1".into(),
        user_id: "u-1".into(),
        device_id: "d-1".into(),
        audience: Audience::User,
        generation: 2,
        refresh_token: "refresh-secret-value".into(),
        expires_at: 42,
    };
    let shown = format!("{rotated:?}");
    assert!(shown.contains("s-1"));
    assert!(!shown.contains("refresh-secret-value"), "{shown}");
    assert!(shown.contains("<redacted>"));
}
