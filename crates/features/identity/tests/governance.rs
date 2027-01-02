//! G02-09 账户治理的验收面（真实 SQLite，非内存仓储）。
//!
//! 逐件钉住卡面验收：
//!
//! 1. **封禁后该用户 API 立即失效、sessions_revoked 非零**；
//! 2. **解封恢复且留痕**（可逆）；
//! 3. **越权管理操作失败封闭**（普通用户令牌进不来）；
//! 4. **重复提交幂等**（already=true，不产生二次效果）；
//! 5. **临时封禁到期自动恢复**（惰性判定，不等后台清扫）；
//! 6. **管理员视图不含消息正文**（白名单投影）。
//!
//! 平台联动（users 表镜像、进程内事件）经 [`RecordingPort`] 记录断言——它是
//! 任务单允许的并行开发 fixture（上游 G00 集成面未合入），最终验收换真实端口。

use std::sync::Mutex;

use async_trait::async_trait;
use wxlike_identity::governance::{
    self, GovernCommand, GovernanceEvent, PlatformGovernancePort, UserMetadataPort,
};
use wxlike_identity::sqlport::SqlExec;
use wxlike_identity::{session, Audience, IdError};

mod common;
use common::{add_device, db, login};

const DEV1: &str = "device-aaaaaaaa";
const DEV2: &str = "device-bbbbbbbb";

/// `mirror_user_state` 的一次调用记录（user_id, suspended, disabled, until_ms）。
type MirrorRecord = (String, bool, bool, Option<i64>);

/// 记录平台联动调用的 fixture（镜像 + 事件）。
#[derive(Default)]
struct RecordingPort {
    mirrors: Mutex<Vec<MirrorRecord>>,
    events: Mutex<Vec<GovernanceEvent>>,
}

#[async_trait]
impl PlatformGovernancePort for RecordingPort {
    async fn mirror_user_state(
        &self,
        user_id: &str,
        suspended: bool,
        disabled: bool,
        until_ms: Option<i64>,
    ) -> wxlike_identity::Result<()> {
        self.mirrors
            .lock()
            .unwrap()
            .push((user_id.to_string(), suspended, disabled, until_ms));
        Ok(())
    }
    fn dispatch(&self, events: &[GovernanceEvent]) {
        self.events.lock().unwrap().extend(events.iter().cloned());
    }
}

/// 造一个 admin 操作者并返回其访问令牌。
async fn admin_token(conn: &rusqlite::Connection) -> String {
    let (access, _) = login(conn, "ops", "device-ops00001", Audience::Admin).await;
    access
}

fn cmd(target: &str) -> GovernCommand {
    GovernCommand {
        target: target.into(),
        reason: "举报成立：冒充客服".into(),
        until_ms: None,
        actor: "ops".into(),
        trace: "trace-x".into(),
        verb: None,
        new_owner: None,
    }
}

/// 给用户开两个会话（两台设备），返回两把访问令牌。
async fn two_sessions(conn: &rusqlite::Connection, user: &str) -> (String, String) {
    let (a, _) = login(conn, user, DEV1, Audience::User).await;
    add_device(conn, user, DEV2).await;
    let b = session::open_default(conn, user, DEV2, Audience::User, "", 1_000)
        .await
        .unwrap()
        .access_token;
    (a, b)
}

#[tokio::test]
async fn suspend_revokes_all_sessions_and_blocks_access() {
    let conn = db();
    let token = admin_token(&conn).await;
    let (a, b) = two_sessions(&conn, "u1").await;
    let port = RecordingPort::default();

    let effect = governance::suspend(&conn, &token, &cmd("u1"), &port, 1_100)
        .await
        .unwrap();
    assert_eq!(effect.sessions_revoked, 2, "封禁必须连带踢掉全部会话");
    assert!(!effect.already);
    assert_eq!(effect.after["state"], "suspended");
    assert_eq!(effect.before["state"], "active");

    // 两把令牌立即失效（API 面）。
    assert!(session::authenticate_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &a,
        Audience::User,
        1_200
    )
    .await
    .is_err());
    assert!(session::authenticate_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &b,
        Audience::User,
        1_200
    )
    .await
    .is_err());
    // 登录闸门也挡住（重新登录不行）。
    assert!(matches!(
        governance::ensure_user_active_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            "u1",
            1_200
        )
        .await,
        Err(IdError::Forbidden(_))
    ));

    // 平台镜像收到 suspended=true；事件含 SessionsRevoked。
    let mirrors = port.mirrors.lock().unwrap();
    assert!(mirrors.iter().any(|(u, s, _, _)| u == "u1" && *s));
    let events = port.events.lock().unwrap();
    assert!(events
        .iter()
        .any(|e| matches!(e, GovernanceEvent::SessionsRevoked { count: 2, .. })));
}

#[tokio::test]
async fn unsuspend_restores_access_and_leaves_trail() {
    let conn = db();
    let token = admin_token(&conn).await;
    let (a, _) = two_sessions(&conn, "u1").await;
    let port = RecordingPort::default();

    governance::suspend(&conn, &token, &cmd("u1"), &port, 1_100)
        .await
        .unwrap();
    let mut undo = cmd("u1");
    undo.reason = "误封：证据不足".into();
    let effect = governance::unsuspend(&conn, &token, &undo, &port, 1_200)
        .await
        .unwrap();
    assert!(!effect.already);
    assert_eq!(effect.after["state"], "active");
    assert!(governance::ensure_user_active_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u1",
        1_300
    )
    .await
    .is_ok());

    // 留痕：suspend 与 unsuspend 两条审计都在，理由可读。
    let rows: Vec<(String, String)> = {
        let mut stmt = conn
            .prepare(
                "SELECT action, reason FROM identity_governance_audit \
                 WHERE target = 'u1' ORDER BY seq",
            )
            .unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        rows.collect::<rusqlite::Result<Vec<_>>>().unwrap()
    };
    let actions: Vec<&str> = rows.iter().map(|(a, _)| a.as_str()).collect();
    assert!(actions.contains(&"suspend") && actions.contains(&"unsuspend"));
    assert!(rows.iter().any(|(_, r)| r.contains("误封")));
    // 旧令牌不会因解封复活（会话已删，需重新登录）。
    assert!(session::authenticate_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &a,
        Audience::User,
        1_300
    )
    .await
    .is_err());
}

#[tokio::test]
async fn user_token_cannot_suspend_and_effect_is_closed() {
    let conn = db();
    let (user_token, _) = login(&conn, "u1", DEV1, Audience::User).await;
    let port = RecordingPort::default();
    let err = governance::suspend(&conn, &user_token, &cmd("u1"), &port, 1_100)
        .await
        .unwrap_err();
    assert!(matches!(err, IdError::Unauthorized(_)));
    // 越权没有产生任何效果：状态仍 active，无镜像、无会话撤销。
    assert_eq!(
        governance::user_state_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1", 1_200)
            .await
            .unwrap(),
        governance::UserState::Active
    );
    assert!(port.mirrors.lock().unwrap().is_empty());
}

#[tokio::test]
async fn repeated_suspend_is_idempotent() {
    let conn = db();
    let token = admin_token(&conn).await;
    two_sessions(&conn, "u1").await;
    let port = RecordingPort::default();

    let first = governance::suspend(&conn, &token, &cmd("u1"), &port, 1_100)
        .await
        .unwrap();
    assert_eq!(first.sessions_revoked, 2);
    let again = governance::suspend(&conn, &token, &cmd("u1"), &port, 1_200)
        .await
        .unwrap();
    assert!(again.already, "重复封禁必须幂等命中");
    assert_eq!(again.sessions_revoked, 0, "幂等命中不再二次撤销会话");
    // 状态没有二次变化。
    assert_eq!(
        governance::user_state_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1", 1_300)
            .await
            .unwrap(),
        governance::UserState::Suspended
    );
}

#[tokio::test]
async fn extending_suspension_is_a_new_action() {
    let conn = db();
    let token = admin_token(&conn).await;
    two_sessions(&conn, "u1").await;
    let port = RecordingPort::default();

    let mut c = cmd("u1");
    c.until_ms = Some(5_000);
    governance::suspend(&conn, &token, &c, &port, 1_100)
        .await
        .unwrap();
    // 改期（延长）= 新处置：already=false。
    let mut longer = cmd("u1");
    longer.until_ms = Some(9_000);
    let effect = governance::suspend(&conn, &token, &longer, &port, 1_200)
        .await
        .unwrap();
    assert!(!effect.already);
    assert_eq!(effect.after["suspended_until_ms"], 9_000);
}

#[tokio::test]
async fn temporary_suspension_expires_lazily() {
    let conn = db();
    let token = admin_token(&conn).await;
    let (a, _) = two_sessions(&conn, "u1").await;
    let port = RecordingPort::default();

    let mut c = cmd("u1");
    c.until_ms = Some(2_000);
    governance::suspend(&conn, &token, &c, &port, 1_100)
        .await
        .unwrap();
    // 期内：封禁生效。
    assert!(matches!(
        governance::ensure_user_active_with(
            &wxlike_identity::sqlport::SqliteExec(&conn),
            "u1",
            1_500
        )
        .await,
        Err(IdError::Forbidden(_))
    ));
    // 到期：惰性判定立即放行（不等后台清扫）。
    assert!(governance::ensure_user_active_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u1",
        2_000
    )
    .await
    .is_ok());
    assert_eq!(
        governance::user_state_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1", 2_000)
            .await
            .unwrap(),
        governance::UserState::Expired
    );
    // 旧会话不会因到期复活（已删，需重新登录）。
    assert!(session::authenticate_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &a,
        Audience::User,
        2_100
    )
    .await
    .is_err());

    // 物理结算：落 suspend.expire 审计并镜像平台。
    let n = governance::settle_expired(&conn, &port, 2_500)
        .await
        .unwrap();
    assert_eq!(n, 1);
    assert_eq!(
        governance::user_state_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1", 2_600)
            .await
            .unwrap(),
        governance::UserState::Active
    );
    let expired_audits: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM identity_governance_audit WHERE action = 'suspend.expire'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(expired_audits, 1);
}

#[tokio::test]
async fn suspend_requires_future_until_and_reason() {
    let conn = db();
    let token = admin_token(&conn).await;
    let port = RecordingPort::default();
    let mut past = cmd("u1");
    past.until_ms = Some(500); // 早于 now=1_100
    assert!(matches!(
        governance::suspend(&conn, &token, &past, &port, 1_100).await,
        Err(IdError::BadInput(_))
    ));
    let mut blank = cmd("u1");
    blank.reason = "   ".into();
    assert!(matches!(
        governance::suspend(&conn, &token, &blank, &port, 1_100).await,
        Err(IdError::BadInput(_))
    ));
}

#[tokio::test]
async fn disable_is_independent_of_suspension() {
    let conn = db();
    let token = admin_token(&conn).await;
    two_sessions(&conn, "u1").await;
    let port = RecordingPort::default();

    let effect = governance::set_disabled(&conn, &token, &cmd("u1"), true, &port, 1_100)
        .await
        .unwrap();
    assert_eq!(effect.sessions_revoked, 2);
    assert_eq!(effect.after["state"], "disabled");
    // 解封不清停用（独立处置）。
    governance::unsuspend(&conn, &token, &cmd("u1"), &port, 1_200)
        .await
        .unwrap();
    assert_eq!(
        governance::user_state_with(&wxlike_identity::sqlport::SqliteExec(&conn), "u1", 1_300)
            .await
            .unwrap(),
        governance::UserState::Disabled
    );
    // 启用恢复。
    governance::set_disabled(&conn, &token, &cmd("u1"), false, &port, 1_400)
        .await
        .unwrap();
    assert!(governance::ensure_user_active_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        "u1",
        1_500
    )
    .await
    .is_ok());
}

/// 跨域计数端口 fixture（群数/举报数由平台装配注入）。
struct FixedCounts;
#[async_trait]
impl UserMetadataPort for FixedCounts {
    async fn group_count(&self, _user_id: &str) -> wxlike_identity::Result<i64> {
        Ok(4)
    }
    async fn report_count(&self, _user_id: &str) -> wxlike_identity::Result<i64> {
        Ok(1)
    }
}

#[tokio::test]
async fn admin_view_is_metadata_only_and_reflects_state() {
    let conn = db();
    let token = admin_token(&conn).await;
    add_device(&conn, "u1", DEV1).await;
    let port = RecordingPort::default();

    let mut c = cmd("u1");
    c.until_ms = Some(9_000);
    governance::suspend(&conn, &token, &c, &port, 1_100)
        .await
        .unwrap();
    governance::add_label_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &token,
        "u1",
        "高风险",
        1_150,
    )
    .await
    .unwrap();
    governance::add_label_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &token,
        "u1",
        "高风险",
        1_160,
    )
    .await
    .unwrap(); // 幂等

    let view = governance::user_view_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &token,
        "u1",
        &FixedCounts,
        1_200,
    )
    .await
    .unwrap();
    assert_eq!(view.user_id, "u1");
    assert_eq!(view.state, "suspended");
    assert_eq!(view.suspended_until_ms, Some(9_000));
    assert_eq!(view.device_count, 1);
    assert_eq!(view.group_count, 4);
    assert_eq!(view.report_count, 1);
    assert_eq!(view.labels, vec!["高风险".to_string()]);

    // 序列化后只有白名单字段，绝无正文。
    let text = serde_json::to_string(&view).unwrap();
    for leak in ["message", "ciphertext", "session_key", "content", "body"] {
        assert!(!text.contains(leak), "视图泄漏正文相关字段 {leak}: {text}");
    }
    let value = serde_json::to_value(&view).unwrap();
    let obj = value.as_object().unwrap();
    for key in obj.keys() {
        assert!(
            governance::METADATA_FIELDS.contains(&key.as_str()),
            "白名单外字段 {key}"
        );
    }
}

#[tokio::test]
async fn device_revoke_via_governance_kills_device_sessions() {
    let conn = db();
    let token = admin_token(&conn).await;
    let (a, _) = login(&conn, "u1", DEV1, Audience::User).await;
    let port = RecordingPort::default();

    let mut c = cmd(DEV1);
    c.reason = "设备丢失".into();
    let effect = governance::revoke_device(&conn, &token, &c, &port, 1_100)
        .await
        .unwrap();
    assert_eq!(effect.sessions_revoked, 1);
    assert!(!effect.already);
    assert!(session::authenticate_with(
        &wxlike_identity::sqlport::SqliteExec(&conn),
        &a,
        Audience::User,
        1_200
    )
    .await
    .is_err());
    // 幂等。
    let again = governance::revoke_device(&conn, &token, &c, &port, 1_300)
        .await
        .unwrap();
    assert!(again.already);
    assert_eq!(again.sessions_revoked, 0);
}

#[path = "common/pg.rs"]
mod pg;

/// #684 3B-2b：账户治理封禁/解封的状态闸门在真实 PostgreSQL 上的 parity。
/// 直接经 `SqlExec` 写治理行，再走 `governance::user_state_with` /
/// `ensure_user_active_with` 端口读路径，覆盖 PG 上的 SELECT 与状态推导。
#[tokio::test]
async fn postgres_governance_suspend_blocks_and_unsuspend_restores() {
    let Some(()) = pg::with_pg(|exec| {
        Box::pin(async move {
            let user = pg::unique_tag("pg-gov");
            pg::seed_user(exec, &user, 1_000).await;
            let uid = wxlike_identity::sqlport::SqlParam::Text(user.clone());
            exec.exec(
                "INSERT INTO identity_user_governance(user_id, suspended, disabled, \
             suspended_until_ms, reason, actor, updated_at) \
             VALUES(?1, 1, 0, 9999999999999, 'pg-test', 'pg-actor', 1000) \
             ON CONFLICT (user_id) DO UPDATE SET suspended = 1, disabled = 0, \
             suspended_until_ms = 9999999999999, updated_at = 1000",
                std::slice::from_ref(&uid),
            )
            .await
            .expect("seed suspended governance row on pg");

            let state = governance::user_state_with(exec, &user, 2_000)
                .await
                .expect("state on pg");
            assert_eq!(state.as_str(), "suspended");
            assert!(matches!(
                governance::ensure_user_active_with(exec, &user, 2_000).await,
                Err(wxlike_identity::IdError::Forbidden(_))
            ));

            exec.exec(
                "UPDATE identity_user_governance SET suspended = 0, suspended_until_ms = NULL, \
             updated_at = 3000 WHERE user_id = ?1",
                &[uid],
            )
            .await
            .expect("unsuspend on pg");
            let state = governance::user_state_with(exec, &user, 3_000)
                .await
                .expect("state after unsuspend");
            assert_eq!(state.as_str(), "active");
            governance::ensure_user_active_with(exec, &user, 3_000)
                .await
                .expect("active after unsuspend");
            pg::cleanup_user(exec, &user).await;
        })
    })
    .await
    else {
        return;
    };
}
