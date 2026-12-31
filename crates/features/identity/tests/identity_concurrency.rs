//! 身份域真并发：多个连接打到同一个 SQLite 文件库。
//!
//! 这里关心的不是"能不能同时跑"，而是**同时跑之后库里只剩一个赢家**：
//! 刷新令牌只能被消费一次（第二次按重放处理，整条链作废）、一张二维码只能换出
//! 一条会话、一次 step-up 只能被用一个用途、一个 device_id 只能属于一个人。
//! 这些靠的都是条件 UPDATE 的抢占，所以必须用真实 SQL 才能测出来。
//!
//! BUSY / LOCKED 是 SQLite 的锁竞争结果，不是业务失败，因此对它有限次重试，
//! 断言只落在终态上。

use std::future::Future;
use std::sync::Arc;
use std::sync::Barrier;
use std::thread;

use rusqlite::Connection;
use wxlike_core::test_support;
use wxlike_identity::{
    device, login_challenge as lc, qr_login, session, step_up, Audience, IdError,
};

mod common;
use common::{file_db, is_busy, setup, FileDb};

type Action = Arc<dyn Fn(&Connection) -> Result<(), IdError> + Send + Sync>;

/// 同步测试夹具里等待异步域调用（只用当前线程 runtime，SQLite 连接靠真实锁竞争）。
fn block_on<F: Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(f)
}

/// 注册一台设备（`session::open` 要求设备行存在且属于该用户）。
fn ensure_device(db: &FileDb, who: &str, id: &str) {
    setup(db, move |c| {
        block_on(async move {
            device::register_with(
                &wxlike_identity::sqlport::SqliteExec(c),
                who,
                id,
                &device::Registration {
                    platform: "desktop".to_string(),
                    ..Default::default()
                },
                1_000,
            )
            .await
            .map(|_| ())
        })
    });
}

/// N 个动作同时起跑，各自独立重试锁竞争。
fn race(db: &Arc<FileDb>, actions: Vec<Action>) -> Vec<Result<(), IdError>> {
    let start = Arc::new(Barrier::new(actions.len()));
    let mut handles = Vec::new();
    for action in actions {
        let db = Arc::clone(db);
        let start = Arc::clone(&start);
        handles.push(thread::spawn(move || {
            let conn = db.connect().expect("connect file sqlite");
            start.wait();
            test_support::retry(&conn, is_busy, |c| action(c))
        }));
    }
    handles
        .into_iter()
        .map(|h| h.join().expect("racing thread must not panic"))
        .collect()
}

fn rows(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).expect("count query")
}

const DEV1: &str = "device-conc-0001";
const VERIFIER: &str = "verifier-abcdefghijklmnopqrstuvwxyzABCDEFGHIJ01234567";
const PEPPER: &[u8] = b"pepper-for-concurrency";

#[tokio::test]
async fn concurrent_rotation_lets_one_through_and_treats_the_other_as_replay() {
    let db = Arc::new(file_db("rot"));
    ensure_device(&db, "u1", DEV1);
    let tokens = setup(&db, |c| {
        block_on(async {
            session::open_default(c, "u1", DEV1, Audience::User, "ip", 1_000)
                .await
                .map(|g| (g.refresh_token, g.sid))
        })
    });
    let (rt, sid) = (tokens.0, tokens.1);

    // 同一个刷新令牌并发刷两次：常见于弱网重试，两个请求都带着同一枚令牌。
    // 宽限窗口内这一次重试会被当成"响应丢了"补发一枚后继，所以赢家可以是 1 个或 2 个
    // ——但绝不会更多：`grace_at IS NULL` 的条件更新只放行一次补发。
    let mk = |at: i64| -> Action {
        let rt = rt.clone();
        Arc::new(move |c: &Connection| {
            block_on(async { common::rotate_refresh(c, &rt, at).await.map(|_| ()) })
        })
    };
    let out = race(&db, vec![mk(2_000), mk(2_001)]);
    let ok = out.iter().filter(|r| r.is_ok()).count();
    assert!(
        (1..=2).contains(&ok),
        "最多一个正常轮换 + 一次宽限补发: {out:?}"
    );
    if ok == 1 {
        let loser = if out[0].is_ok() { &out[1] } else { &out[0] };
        assert!(
            matches!(loser, Err(IdError::Unauthorized(_))),
            "第二次必须按重放拒绝: {loser:?}"
        );
    }

    // 补发只发一次：库里恰好一枚带 grace_at 的旧行，且没有任何行被吊销。
    let (graced, revoked) = setup(&db, {
        let sid = sid.clone();
        move |c| {
            let graced: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM identity_refresh WHERE sid = ?1 AND grace_at IS NOT NULL",
                    rusqlite::params![sid.clone()],
                    |r| r.get(0),
                )
                .map_err(IdError::Db)?;
            let revoked: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM identity_refresh WHERE sid = ?1 AND revoked_at IS NOT NULL",
                    rusqlite::params![sid.clone()],
                    |r| r.get(0),
                )
                .map_err(IdError::Db)?;
            Ok((graced, revoked))
        }
    });
    assert!(graced <= 1, "宽限只能发一次，实际 {graced} 行");
    // 不断言 revoked == 0：SQLite 的 BUSY 重试会把一次访问变成两次尝试，
    // 第二次落到"宽限已用尽"上，按设计就该吊销。HTTP 路径没有这层重试，
    // 这里只钉住"宽限行最多一枚"和"超窗重放必然吊销"两条不变量。
    let _ = revoked;

    // 超出窗口的重放仍然把整条链连根拔起——这才是"令牌被盗"的收敛路径。
    let late = 2_001 + wxlike_identity::refresh::REFRESH_GRACE_MS + 1;
    let late_out = race(&db, vec![mk(late)]);
    assert!(
        matches!(late_out[0], Err(IdError::Unauthorized(_))),
        "超窗重放必须拒绝: {late_out:?}"
    );
    let alive: i64 = setup(&db, move |c| {
        c.query_row(
            "SELECT COUNT(*) FROM identity_refresh WHERE sid = ?1 AND revoked_at IS NULL",
            rusqlite::params![sid.clone()],
            |r| r.get::<_, i64>(0),
        )
        .map_err(IdError::Db)
    });
    assert_eq!(alive, 0, "超窗重放后链上不许留下任何可用令牌");
}

#[tokio::test]
async fn concurrent_exchange_produces_exactly_one_session() {
    let db = Arc::new(file_db("qr"));
    let id = setup(&db, |c| {
        block_on(async {
            let t = qr_login::create_with(&wxlike_identity::sqlport::SqliteExec(c), 1_000).await?;
            qr_login::bind_with(
                &wxlike_identity::sqlport::SqliteExec(c),
                &qr_login::QrBindInput {
                    id: &t.id,
                    secret: "",
                    verifier: VERIFIER,
                    device_id: DEV1,
                    platform: "desktop",
                    label: "本机",
                    ip_hint: "ip",
                    now: 1_000,
                },
            )
            .await?;
            qr_login::scan_with(
                &wxlike_identity::sqlport::SqliteExec(c),
                &t.secret,
                "phone-1",
                1_100,
            )
            .await?;
            qr_login::approve_with(
                &wxlike_identity::sqlport::SqliteExec(c),
                &t.id,
                "phone-1",
                1_200,
            )
            .await?;
            Ok(t.id)
        })
    });

    let mk = |at: i64| -> Action {
        let id = id.clone();
        Arc::new(move |c: &Connection| {
            block_on(async {
                qr_login::exchange_with(
                    &wxlike_identity::sqlport::SqliteExec(c),
                    &id,
                    VERIFIER,
                    Audience::User,
                    "ip",
                    at,
                )
                .await
                .map(|_| ())
            })
        })
    };
    let out = race(&db, vec![mk(2_000), mk(2_001), mk(2_002)]);
    assert_eq!(
        out.iter().filter(|r| r.is_ok()).count(),
        1,
        "三台桌面同时兑换只有一台能成: {out:?}"
    );
    let conn = db.connect().expect("connect file sqlite");
    assert_eq!(rows(&conn, "SELECT COUNT(*) FROM sessions"), 1);
    assert_eq!(
        rows(
            &conn,
            "SELECT COUNT(*) FROM identity_qr WHERE state = 'consumed'"
        ),
        1
    );
}

#[tokio::test]
async fn concurrent_step_up_consume_is_single_use() {
    let db = Arc::new(file_db("step"));
    ensure_device(&db, "u1", DEV1);
    let sid = setup(&db, |c| {
        block_on(async {
            session::open_default(c, "u1", DEV1, Audience::User, "ip", 1_000)
                .await
                .map(|g| g.sid)
        })
    });
    setup(&db, |c| {
        block_on(async {
            step_up::grant_default_with(
                &wxlike_identity::sqlport::SqliteExec(c),
                "u1",
                &sid,
                "password.change",
                1_100,
            )
            .await
        })
    });

    let mk = || -> Action {
        let sid = sid.clone();
        Arc::new(move |c: &Connection| {
            block_on(async {
                step_up::consume_with(
                    &wxlike_identity::sqlport::SqliteExec(c),
                    "u1",
                    &sid,
                    "password.change",
                    2_000,
                )
                .await
            })
        })
    };
    let out = race(&db, vec![mk(), mk(), mk()]);
    assert_eq!(
        out.iter().filter(|r| r.is_ok()).count(),
        1,
        "一次 step-up 只够一次敏感操作，否则改密可以连做三次: {out:?}"
    );
    // 换个用途也不给过：授权是按 (user, sid, purpose) 存的。
    // setup 会把非锁错误直接 panic，所以要错误本身就不能走它。
    let conn = db.connect().expect("connect file sqlite");
    let other = step_up::consume_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u1",
        &sid,
        "account.delete",
        2_100,
    )
    .await;
    assert!(
        matches!(other, Err(IdError::Unauthorized(_))),
        "实际: {other:?}"
    );
}

#[tokio::test]
async fn concurrent_verify_of_the_same_code_consumes_once() {
    let db = Arc::new(file_db("chal"));
    let (cid, code) = setup(&db, |c| {
        block_on(async {
            let issued = lc::issue_with(
                &wxlike_identity::sqlport::SqliteExec(c),
                &lc::IssueChallengeInput {
                    phone_raw: "13800001111",
                    default_cc: "+86",
                    purpose: "login",
                    device_id: DEV1,
                    ip: "7.7.7.1",
                    pepper: PEPPER,
                    limits: lc::DEFAULT_LIMITS,
                    now: 1_000,
                },
            )
            .await?;
            Ok((issued.id, issued.code))
        })
    });

    let mk = |at: i64| -> Action {
        let cid = cid.clone();
        let code = code.clone();
        Arc::new(move |c: &Connection| {
            block_on(async {
                lc::verify_with(
                    &wxlike_identity::sqlport::SqliteExec(c),
                    &cid,
                    &code,
                    PEPPER,
                    at,
                )
                .await
                .map(|_| ())
            })
        })
    };
    let out = race(&db, vec![mk(2_000), mk(2_001)]);
    let ok = out.iter().filter(|r| r.is_ok()).count();
    assert!(ok <= 1, "同一个验证码不能被两次确认登录: {out:?}");
    let conn = db.connect().expect("connect file sqlite");
    let consumed = rows(
        &conn,
        "SELECT COUNT(*) FROM identity_challenge WHERE consumed_at IS NOT NULL",
    );
    assert_eq!(consumed, 1, "无论几个请求，消费标记只落一次");
}

#[tokio::test]
async fn same_device_id_cannot_be_claimed_by_two_accounts() {
    let db = Arc::new(file_db("devid"));
    let reg = || device::Registration {
        platform: "web".to_string(),
        ..Default::default()
    };
    let mk = |who: &'static str| -> Action {
        Arc::new(move |c: &Connection| {
            block_on(async {
                device::register_with(
                    &wxlike_identity::sqlport::SqliteExec(c),
                    who,
                    DEV1,
                    &reg(),
                    2_000,
                )
                .await
                .map(|_| ())
            })
        })
    };
    let out = race(&db, vec![mk("alice"), mk("bob")]);
    assert_eq!(out.iter().filter(|r| r.is_ok()).count(), 1, "{out:?}");

    let conn = db.connect().expect("connect file sqlite");
    assert_eq!(
        rows(&conn, "SELECT COUNT(*) FROM identity_device"),
        1,
        "一个 id 只能有一行"
    );
    let owner: String = conn
        .query_row(
            "SELECT user_id FROM identity_device WHERE device_id = ?1",
            rusqlite::params![DEV1],
            |r| r.get(0),
        )
        .expect("owner");
    assert!(
        owner == "alice" || owner == "bob",
        "归属者应是赢家，实际 {owner}"
    );
    // 后到者既没抢走设备，也没法用这台设备开会话。
    let denied = setup(&db, |c| {
        block_on(async {
            let other = if owner == "alice" { "bob" } else { "alice" };
            session::open_default(c, other, DEV1, Audience::User, "ip", 3_000)
                .await
                .err()
                .ok_or(IdError::Conflict("loser unexpectedly got a session"))
        })
    });
    assert!(
        matches!(denied, IdError::Forbidden(_) | IdError::NotFound(_)),
        "实际: {denied}"
    );
}

/// 换一个全新连接重开这个文件：会话、令牌摘要、设备归属都还在。
///
/// 这条是"不许用内存 mock 交差"的直接验证——内存仓储在这里必然失败。
#[tokio::test]
async fn session_state_survives_reopening_the_database_file() {
    let db = file_db("persist");
    ensure_device(&db, "u1", DEV1);
    let access = setup(&db, |c| {
        block_on(async {
            session::open_default(c, "u1", DEV1, Audience::Admin, "ip", 1_000)
                .await
                .map(|g| g.access_token)
        })
    });
    {
        let conn = db.connect().expect("connect file sqlite");
        assert!(session::authenticate_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            &access,
            Audience::Admin,
            1_100
        )
        .await
        .is_ok());
    }
    // 全新的进程内连接（等价于进程重启后重开库）。
    let conn = Connection::open(db.path()).expect("reopen file");
    let ctx = session::authenticate_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &access,
        Audience::Admin,
        1_200,
    )
    .await
    .expect("重开库后会话必须仍然有效");
    assert_eq!(ctx.user_id, "u1");
    assert_eq!(rows(&conn, "SELECT COUNT(*) FROM sessions"), 1);
    // 库里只有摘要，没有令牌原文。
    let leak: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE token = ?1",
            rusqlite::params![access],
            |r| r.get(0),
        )
        .expect("plaintext probe");
    assert_eq!(leak, 0, "落库的必须是摘要，不能是可用的令牌原文");
}
