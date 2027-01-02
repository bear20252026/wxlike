//! 端口一致性 parity 测试（G00-04 S2「新旧并存」收口）。
//!
//! 同一段域逻辑（五条链的 `*_with` 入口）分别跑在两个 `SqlExec` 实现上：
//!
//! 1. 真实内存 SQLite：[`SqliteExec`] + `wxlike_identity::migrate`（真实 DDL/SQL）；
//! 2. 测试内脚本化内存假实现 [`ScriptedExec`]：按调用顺序弹出预置回复。
//!
//! 两边对同一成功场景 / 错误场景给出一致的稳定结果或错误 variant。
//!
//! **重要边界**：[`ScriptedExec`] 只是测试替身，不实现真实 SQL 语义，更不是
//! PostgreSQL 驱动；本文件**不构成 PG 验收**。真实 PG 的 S5（restore drill）、
//! S6（真实 PG 版本裁决）仍未完成。

mod common;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;

use wxlike_identity::sqlport::{ColKind, SqlExec, SqlParam, SqlValue, SqliteExec};
use wxlike_identity::{governance, preferences, qr_login, refresh, session, Audience, IdError};

/// 与 `qr_login` 既有集成测试一致的 64 位 hex verifier。
const VERIFIER: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789ab";

/// 脚本化回复：每个 `SqlExec` 方法按调用顺序消费一条。
#[derive(Debug)]
enum Reply {
    Query(Option<Vec<SqlValue>>),
    QueryMany(Vec<Vec<SqlValue>>),
    Exec(usize),
    Err(IdError),
}

/// 测试专用内存假实现。**非 PG 驱动**，仅用于端口一致性比对。
struct ScriptedExec {
    queue: RefCell<VecDeque<Reply>>,
}

impl ScriptedExec {
    fn new(script: Vec<Reply>) -> Self {
        Self {
            queue: RefCell::new(script.into_iter().collect()),
        }
    }

    fn remaining(&self) -> usize {
        self.queue.borrow().len()
    }

    fn pop(&self, want: &str) -> Reply {
        let mut q = self.queue.borrow_mut();
        q.pop_front()
            .unwrap_or_else(|| panic!("ScriptedExec: 脚本已耗尽，缺少 {want} 回复"))
    }
}

impl SqlExec for ScriptedExec {
    fn exec<'a>(
        &'a self,
        _sql: &'a str,
        _params: &'a [SqlParam],
    ) -> Pin<Box<dyn Future<Output = wxlike_identity::Result<usize>> + Send + 'a>> {
        let res = match self.pop("exec") {
            Reply::Exec(n) => Ok(n),
            Reply::Err(e) => Err(e),
            other => panic!("期望 Exec 回复，实际 {other:?}"),
        };
        Box::pin(std::future::ready(res))
    }

    fn query<'a>(
        &'a self,
        _sql: &'a str,
        _params: &'a [SqlParam],
        _kinds: &'a [ColKind],
    ) -> Pin<Box<dyn Future<Output = wxlike_identity::Result<Option<Vec<SqlValue>>>> + Send + 'a>>
    {
        let res = match self.pop("query") {
            Reply::Query(v) => Ok(v),
            Reply::Err(e) => Err(e),
            other => panic!("期望 Query 回复，实际 {other:?}"),
        };
        Box::pin(std::future::ready(res))
    }

    fn query_many<'a>(
        &'a self,
        _sql: &'a str,
        _params: &'a [SqlParam],
        _kinds: &'a [ColKind],
    ) -> Pin<Box<dyn Future<Output = wxlike_identity::Result<Vec<Vec<SqlValue>>>> + Send + 'a>>
    {
        let res = match self.pop("query_many") {
            Reply::QueryMany(v) => Ok(v),
            Reply::Err(e) => Err(e),
            other => panic!("期望 QueryMany 回复，实际 {other:?}"),
        };
        Box::pin(std::future::ready(res))
    }

    fn insert_returning<'a>(
        &'a self,
        _sql: &'a str,
        _params: &'a [SqlParam],
        _returning_col: &'a str,
    ) -> Pin<Box<dyn Future<Output = wxlike_identity::Result<i64>> + Send + 'a>> {
        // 五条链的 parity 场景都走 `query`/`exec`，不使用 insert_returning；
        // 若某条链意外调用，直接让测试失败而不是静默返回假值。
        panic!("ScriptedExec: insert_returning 未在五条链 parity 场景中使用");
    }

    fn table_exists<'a>(
        &'a self,
        _name: &'a str,
    ) -> Pin<Box<dyn Future<Output = wxlike_identity::Result<bool>> + Send + 'a>> {
        panic!("ScriptedExec: table_exists 未在五条链 parity 场景中使用");
    }
}

/// 错误只比 variant tag（消息文本不参与跨实现一致性）。
fn err_tag(e: &IdError) -> &'static str {
    match e {
        IdError::BadInput(_) => "BadInput",
        IdError::Unauthorized(_) => "Unauthorized",
        IdError::Forbidden(_) => "Forbidden",
        IdError::NotFound(_) => "NotFound",
        IdError::Conflict(_) => "Conflict",
        IdError::Expired => "Expired",
        IdError::RateLimited { .. } => "RateLimited",
        IdError::Corrupt(_) => "Corrupt",
        IdError::Db(_) => "Db",
        IdError::Storage(_) => "Storage",
        IdError::Json(_) => "Json",
    }
}

/// 造一个真实的 rusqlite 存储错误（缺表），用于脚本假实现的 `Db` 回复。
fn db_error() -> IdError {
    let conn = rusqlite::Connection::open_in_memory().expect("open probe db");
    let e = conn
        .execute("SELECT 1 FROM missing_table", [])
        .expect_err("missing table must error");
    IdError::Db(e)
}

fn text(v: &str) -> SqlValue {
    SqlValue::Text(v.to_string())
}

fn int(v: i64) -> SqlValue {
    SqlValue::Int(v)
}

/// 链一：preferences claim / cancel / list（成功 + 错误路径）。
#[tokio::test]
async fn preferences_claim_cancel_list_parity() {
    // claim 成功：空队列 -> Ok(None)。
    let conn = common::db();
    assert!(preferences::claim_with(&SqliteExec(&conn), 1000)
        .await
        .unwrap()
        .is_none());
    let fake = ScriptedExec::new(vec![Reply::QueryMany(vec![])]);
    assert!(preferences::claim_with(&fake, 1000)
        .await
        .unwrap()
        .is_none());
    assert_eq!(fake.remaining(), 0);

    // claim 错误：存储层 Db（缺表），两边同 tag。
    let raw = rusqlite::Connection::open_in_memory().expect("open raw db");
    let e_sql = preferences::claim_with(&SqliteExec(&raw), 1000)
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_sql), "Db");
    let fake = ScriptedExec::new(vec![Reply::Err(db_error())]);
    let e_fake = preferences::claim_with(&fake, 1000).await.unwrap_err();
    assert_eq!(err_tag(&e_fake), "Db");
    assert_eq!(fake.remaining(), 0);

    // cancel 成功：queued export 作业 -> cancelled。
    let conn = common::db();
    let job = preferences::request_export_with(&SqliteExec(&conn), "u1", 1000)
        .await
        .unwrap();
    let cancelled = preferences::cancel_with(&SqliteExec(&conn), &job.id, "u1", 1100)
        .await
        .unwrap();
    assert_eq!(format!("{:?}", cancelled.status), "Cancelled");
    assert_eq!(cancelled.user_id, "u1");

    let queued_row = vec![
        text("j1"),
        text("u1"),
        text("export"),
        text("queued"),
        int(1000),
        text(""),
        int(0),
        text(""),
    ];
    let cancelled_row = vec![
        text("j1"),
        text("u1"),
        text("export"),
        text("cancelled"),
        int(1000),
        text(""),
        int(0),
        text(""),
    ];
    let fake = ScriptedExec::new(vec![
        Reply::Query(Some(queued_row)),
        Reply::Exec(1),
        Reply::Query(Some(cancelled_row)),
    ]);
    let fc = preferences::cancel_with(&fake, "j1", "u1", 1100)
        .await
        .unwrap();
    assert_eq!(format!("{:?}", fc.status), "Cancelled");
    assert_eq!(fc.user_id, "u1");
    assert_eq!(fake.remaining(), 0);

    // cancel 错误：作业不存在 -> NotFound。
    let conn = common::db();
    let e_sql = preferences::cancel_with(&SqliteExec(&conn), "nope", "u1", 1000)
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_sql), "NotFound");
    let fake = ScriptedExec::new(vec![Reply::Query(None)]);
    let e_fake = preferences::cancel_with(&fake, "nope", "u1", 1000)
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_fake), "NotFound");
    assert_eq!(fake.remaining(), 0);

    // list 成功：两条作业。
    let conn = common::db();
    conn.execute(
        "INSERT INTO identity_job(id,user_id,kind,status,requested_at,artifact,bytes,error) \
         VALUES('j1','u1','export','queued',1000,'',0,'')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO identity_job(id,user_id,kind,status,requested_at,artifact,bytes,error) \
         VALUES('j2','u1','delete','queued',1001,'',0,'')",
        [],
    )
    .unwrap();
    assert_eq!(
        preferences::list_with(&SqliteExec(&conn), "u1")
            .await
            .unwrap()
            .len(),
        2
    );
    let fake_rows = vec![
        vec![
            text("j1"),
            text("u1"),
            text("export"),
            text("queued"),
            int(1000),
            text(""),
            int(0),
            text(""),
        ],
        vec![
            text("j2"),
            text("u1"),
            text("delete"),
            text("queued"),
            int(1001),
            text(""),
            int(0),
            text(""),
        ],
    ];
    let fake = ScriptedExec::new(vec![Reply::QueryMany(fake_rows)]);
    assert_eq!(preferences::list_with(&fake, "u1").await.unwrap().len(), 2);
    assert_eq!(fake.remaining(), 0);

    // list 错误：坏 kind -> Corrupt。
    let conn = common::db();
    conn.execute(
        "INSERT INTO identity_job(id,user_id,kind,status,requested_at,artifact,bytes,error) \
         VALUES('jbad','u1','??bad','queued',1000,'',0,'')",
        [],
    )
    .unwrap();
    let e_sql = preferences::list_with(&SqliteExec(&conn), "u1")
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_sql), "Corrupt");
    let bad_row = vec![
        text("jbad"),
        text("u1"),
        text("??bad"),
        text("queued"),
        int(1000),
        text(""),
        int(0),
        text(""),
    ];
    let fake = ScriptedExec::new(vec![Reply::QueryMany(vec![bad_row])]);
    let e_fake = preferences::list_with(&fake, "u1").await.unwrap_err();
    assert_eq!(err_tag(&e_fake), "Corrupt");
    assert_eq!(fake.remaining(), 0);
}

/// 链二：refresh rotate（成功 Rotated + 未知 token 拒绝路径）。
#[tokio::test]
async fn refresh_rotate_parity() {
    // 成功：有效未用链 -> Rotated；随机 refresh_token 不比明文，只比稳定字段。
    let conn = common::db();
    let raw = refresh::issue_default_with(
        &SqliteExec(&conn),
        "u1",
        "sid1",
        "dev1",
        Audience::User,
        1000,
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO sessions(token,user_id,created_at,expires_at,sid,device_id,device_name,ip,\
         last_seen,audience) VALUES('t','u1',1,99999,'sid1','dev1','','127.0.0.1',1,'user')",
        [],
    )
    .unwrap();
    // 把刷新链过期时间固定到与脚本假实现一致的 99999。
    conn.execute(
        "UPDATE identity_refresh SET expires_at = 99999 WHERE sid = 'sid1'",
        [],
    )
    .unwrap();
    let tx = conn.unchecked_transaction().unwrap();
    let out = refresh::rotate_outcome_with(&SqliteExec(&tx), &raw, 2000)
        .await
        .unwrap();
    tx.commit().unwrap();
    let rotated = match out {
        refresh::RotateOutcome::Rotated(r) => r,
        other => panic!("expected Rotated, got {other:?}"),
    };
    assert_eq!(
        (
            rotated.sid.as_str(),
            rotated.user_id.as_str(),
            rotated.device_id.as_str(),
            rotated.audience.as_str(),
            rotated.generation,
            rotated.expires_at
        ),
        (
            "sid1",
            "u1",
            "dev1",
            "user",
            2,
            2000 + wxlike_identity::REFRESH_TTL_MS
        )
    );
    assert!(!rotated.refresh_token.is_empty());

    // 假实现按调用顺序：find 行 -> access_alive -> is_temp(无侧车) -> 旧令牌置 used -> 插新链。
    let chain = vec![
        text("h"),
        text("sid1"),
        text("u1"),
        text("dev1"),
        text("user"),
        int(1),
        int(1000),
        int(99999),
        SqlValue::Null,
        SqlValue::Null,
        SqlValue::Null,
    ];
    let fake = ScriptedExec::new(vec![
        Reply::Query(Some(chain)),
        Reply::Query(Some(vec![int(99999)])),
        Reply::Query(None),
        Reply::Exec(1),
        // 后继代数取 MAX(generation)+1（宽限补发会与已发后继撞号，不能用 +1）。
        Reply::Query(Some(vec![int(1)])),
        Reply::Exec(1),
    ]);
    let out = refresh::rotate_outcome_with(&fake, "raw", 2000)
        .await
        .unwrap();
    let fr = match out {
        refresh::RotateOutcome::Rotated(r) => r,
        other => panic!("expected Rotated, got {other:?}"),
    };
    assert_eq!(
        (
            fr.sid.as_str(),
            fr.user_id.as_str(),
            fr.device_id.as_str(),
            fr.audience.as_str(),
            fr.generation,
            fr.expires_at
        ),
        (
            "sid1",
            "u1",
            "dev1",
            "user",
            2,
            2000 + wxlike_identity::REFRESH_TTL_MS
        )
    );
    assert!(!fr.refresh_token.is_empty());
    assert_eq!(fake.remaining(), 0);

    // 错误路径：未知 token -> Rejected(Unknown)（域内拒绝，非存储错误）。
    let conn = common::db();
    let out = refresh::rotate_outcome_with(&SqliteExec(&conn), "unknown", 1000)
        .await
        .unwrap();
    assert!(matches!(
        out,
        refresh::RotateOutcome::Rejected(refresh::RotateReject::Unknown)
    ));
    let fake = ScriptedExec::new(vec![Reply::Query(None)]);
    let out = refresh::rotate_outcome_with(&fake, "unknown", 1000)
        .await
        .unwrap();
    assert!(matches!(
        out,
        refresh::RotateOutcome::Rejected(refresh::RotateReject::Unknown)
    ));
    assert_eq!(fake.remaining(), 0);
}

/// 链三：governance ensure_user_active（成功放行 + 封禁 Forbidden）。
#[tokio::test]
async fn ensure_user_active_parity() {
    // 成功：无治理行 = active -> Ok(())。
    let conn = common::db();
    governance::ensure_user_active_with(&SqliteExec(&conn), "u1", 1000)
        .await
        .unwrap();
    let fake = ScriptedExec::new(vec![Reply::Query(None)]);
    governance::ensure_user_active_with(&fake, "u1", 1000)
        .await
        .unwrap();
    assert_eq!(fake.remaining(), 0);

    // 错误：未到期封禁 -> Forbidden。
    let conn = common::db();
    conn.execute(
        "INSERT INTO identity_user_governance(user_id,suspended,disabled,suspended_until_ms,\
         reason,actor,updated_at) VALUES('u1',1,0,99999,'','',1)",
        [],
    )
    .unwrap();
    let e_sql = governance::ensure_user_active_with(&SqliteExec(&conn), "u1", 1000)
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_sql), "Forbidden");
    let fake = ScriptedExec::new(vec![Reply::Query(Some(vec![int(1), int(0), int(99999)]))]);
    let e_fake = governance::ensure_user_active_with(&fake, "u1", 1000)
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_fake), "Forbidden");
    assert_eq!(fake.remaining(), 0);
}

/// 链四：qr_login refresh（成功换票 + 未知 challenge NotFound）。
#[tokio::test]
async fn qr_login_refresh_parity() {
    // 成功：pending + 正确 verifier -> 新 Ticket；稳定字段（过期时间/轮询间隔）一致。
    let conn = common::db();
    let ticket = qr_login::create_with(&SqliteExec(&conn), 1000)
        .await
        .unwrap();
    qr_login::bind_with(
        &SqliteExec(&conn),
        &qr_login::QrBindInput {
            id: &ticket.id,
            secret: "",
            verifier: VERIFIER,
            device_id: "dev1",
            platform: "desktop",
            label: "MacBook Pro",
            ip_hint: "127.0.0.1",
            now: 1000,
        },
    )
    .await
    .unwrap();
    let refreshed = qr_login::refresh_with(&SqliteExec(&conn), &ticket.id, VERIFIER, 2000)
        .await
        .unwrap();
    assert_eq!(refreshed.poll_interval_ms, qr_login::POLL_INTERVAL_MS);
    assert_eq!(refreshed.expires_at, 2000 + qr_login::QR_TTL_MS);

    let pkce = wxlike_identity::digest(VERIFIER);
    let row = vec![
        text("q1"),
        text("pending"),
        text(&pkce),
        text("dev1"),
        text("desktop"),
        text("MacBook Pro"),
        text("127.0.0.1"),
        int(99999),
        text(""),
    ];
    let fake = ScriptedExec::new(vec![
        Reply::Query(Some(row)),
        Reply::Exec(1), // 旧 challenge 置 expired
        Reply::Exec(1), // 插入新 challenge
    ]);
    let fr = qr_login::refresh_with(&fake, "q1", VERIFIER, 2000)
        .await
        .unwrap();
    assert_eq!(fr.poll_interval_ms, qr_login::POLL_INTERVAL_MS);
    assert_eq!(fr.expires_at, 2000 + qr_login::QR_TTL_MS);
    assert!(!fr.id.is_empty() && !fr.secret.is_empty());
    assert_eq!(fake.remaining(), 0);

    // 错误：未知 challenge -> NotFound。
    let conn = common::db();
    let e_sql = qr_login::refresh_with(&SqliteExec(&conn), "missing", VERIFIER, 1000)
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_sql), "NotFound");
    let fake = ScriptedExec::new(vec![Reply::Query(None)]);
    let e_fake = qr_login::refresh_with(&fake, "missing", VERIFIER, 1000)
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_fake), "NotFound");
    assert_eq!(fake.remaining(), 0);
}

/// 链五：session rotate_serial（成功 5->6 + 存储层 Db 错误）。
#[tokio::test]
async fn session_rotate_serial_parity() {
    // 成功：serial 5 轮转成 6。
    let conn = common::db();
    conn.execute(
        "INSERT INTO identity_token_serial(id,serial,rotated_at) VALUES(1,5,1000)",
        [],
    )
    .unwrap();
    assert_eq!(
        session::rotate_serial_with(&SqliteExec(&conn), 2000)
            .await
            .unwrap(),
        6
    );
    let fake = ScriptedExec::new(vec![Reply::Query(Some(vec![int(6)]))]);
    assert_eq!(session::rotate_serial_with(&fake, 2000).await.unwrap(), 6);
    assert_eq!(fake.remaining(), 0);

    // 错误：缺表 -> Db，两边同 tag。
    let raw = rusqlite::Connection::open_in_memory().expect("open raw db");
    let e_sql = session::rotate_serial_with(&SqliteExec(&raw), 2000)
        .await
        .unwrap_err();
    assert_eq!(err_tag(&e_sql), "Db");
    let fake = ScriptedExec::new(vec![Reply::Err(db_error())]);
    let e_fake = session::rotate_serial_with(&fake, 2000).await.unwrap_err();
    assert_eq!(err_tag(&e_fake), "Db");
    assert_eq!(fake.remaining(), 0);
}
