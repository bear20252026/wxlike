use std::sync::Arc;

use wxlike_sqlstore::params;

use crate::auth::Role;
use crate::error::AdminError;
use crate::read::now_ms;

use crate::audit::AuditLog;
use crate::auth::StepUp;
use crate::store::Store;

use super::model::{fingerprint, fingerprint_with_state, project};
use super::*;

async fn service() -> (IdentityService, Arc<FixturePort>, Store) {
    let store = Store::open_memory().await.unwrap();
    let audit = AuditLog::new(store.clone());
    let port = Arc::new(FixturePort::new());
    let svc = IdentityService::new(
        store.clone(),
        audit,
        port.clone(),
        StepUp::new(store.clone()),
    );
    (svc, port, store)
}

/// 直接写库打开步进窗口：单元测试不该依赖真实 TOTP（那条路径由集成用例覆盖）。
async fn open_step_up(store: &Store, actor: &str) {
    store
        .conn()
        .execute(
            "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES (?1, ?2) \
                 ON CONFLICT(account_id) DO UPDATE SET verified_at_ms = excluded.verified_at_ms",
            params![actor, now_ms()],
        )
        .await
        .unwrap();
}

fn req(actor: &str, role: Role) -> DangerRequest {
    DangerRequest {
        actor: actor.into(),
        role,
        trace: "trace-x".into(),
        target: "u_1001".into(),
        reason: "举报成立：冒充客服".into(),
        until_ms: None,
        confirm: None,
    }
}

fn preview_of(d: Dangerous) -> Preview {
    match d {
        Dangerous::Preview(p) => p,
        Dangerous::Done(e) => panic!("期望预览，实际执行了: {e:?}"),
    }
}

fn effect_of(d: Dangerous) -> Effect {
    match d {
        Dangerous::Done(e) => e,
        Dangerous::Preview(p) => panic!("期望执行，实际只给了预览: {p:?}"),
    }
}

#[tokio::test]
async fn case_machine_forbids_skipping_triage() {
    assert!(CaseState::Open.can_transition_to(CaseState::Triaged));
    assert!(!CaseState::Open.can_transition_to(CaseState::Actioned));
    assert!(!CaseState::Open.can_transition_to(CaseState::Closed));
    assert!(CaseState::Triaged.can_transition_to(CaseState::Actioned));
    assert!(CaseState::Actioned.can_transition_to(CaseState::Closed));
    assert!(!CaseState::Closed.can_transition_to(CaseState::Triaged));
    assert!(CaseState::Closed.is_terminal());
    assert_eq!(CaseState::parse("actioned"), Some(CaseState::Actioned));
    assert_eq!(CaseState::parse("Actioned"), None);
}

#[tokio::test]
async fn projection_drops_every_content_field() {
    let raw = serde_json::json!({
        "user_id": "u1",
        "state": "active",
        "message": "私聊正文",
        "ciphertext": "AAAA",
        "session_key": "0011",
        "last_message": "你好",
    });
    let view = project(&raw);
    let text = serde_json::to_string(&view).unwrap();
    for leak in ["私聊正文", "AAAA", "0011", "你好"] {
        assert!(!text.contains(leak), "投影里出现了 {leak}: {text}");
    }
    assert_eq!(view["user_id"], "u1");
    assert_eq!(view["dropped_fields"], 4);
}

#[tokio::test]
async fn danger_action_needs_role_then_step_up_then_confirmation() {
    let (svc, port, store) = service().await;

    // 1) 角色不够：直接拒，且不发命令
    let err = svc.suspend(req("ops", Role::Viewer)).await.unwrap_err();
    assert!(
        err.to_string().contains("superadmin") || err.to_string().contains("moderator"),
        "{err}"
    );
    assert!(port.calls().is_empty());

    // 2) 角色够但没步进验证：拒
    let err = svc.suspend(req("ops", Role::Moderator)).await.unwrap_err();
    assert!(matches!(err, AdminError::MfaRequired(_)), "{err:?}");
    assert!(port.calls().is_empty());

    // 3) 步进验证后：第一次只发预览
    open_step_up(&store, "ops").await;
    let preview = preview_of(svc.suspend(req("ops", Role::Moderator)).await.unwrap());
    assert_eq!(preview.action, "suspend");
    assert!(port.calls().is_empty(), "预览不能动域侧");
    assert!(
        !serde_json::to_string(&preview.current)
            .unwrap()
            .contains("正文"),
        "预览里的对象摘要也不能带正文"
    );

    // 4) 带令牌执行
    let mut confirmed = req("ops", Role::Moderator);
    confirmed.confirm = Some(preview.confirmation.token.clone());
    let effect = effect_of(svc.suspend(confirmed).await.unwrap());
    assert_eq!(effect.reference, "fixture:suspend:u_1001");
    assert_eq!(port.calls().len(), 1);

    // 5) 令牌重放：拒
    let mut replay = req("ops", Role::Moderator);
    replay.confirm = Some(preview.confirmation.token);
    let err = svc.suspend(replay).await.unwrap_err();
    assert!(err.to_string().contains("无效或已使用"), "{err}");
    assert_eq!(port.calls().len(), 1);
}

#[tokio::test]
async fn confirmation_is_bound_to_the_exact_request() {
    let confirmer = Confirmer::new();
    let c = confirmer.prepare("suspend", "u1", "理由A", None);
    let same = fingerprint("suspend", "u1", "理由A", None);
    assert!(confirmer.consume(&c.token, &same).is_ok());
    assert!(confirmer.consume(&c.token, &same).is_err(), "用过即废");

    let c = confirmer.prepare("suspend", "u1", "理由A", None);
    let other_target = fingerprint("suspend", "u2", "理由A", None);
    let err = confirmer.consume(&c.token, &other_target).unwrap_err();
    assert!(err.to_string().contains("不匹配"), "{err}");

    let c = confirmer.prepare("suspend", "u1", "理由A", None);
    let other_reason = fingerprint("suspend", "u1", "理由B", None);
    assert!(confirmer.consume(&c.token, &other_reason).is_err());
}

#[tokio::test]
async fn confirmation_is_bound_to_the_server_state() {
    let confirmer = Confirmer::new();
    let active = serde_json::json!({"user_id": "u1", "state": "active"});
    let suspended = serde_json::json!({"user_id": "u1", "state": "suspended"});
    let c = confirmer.prepare_with_state("suspend", "u1", "理由", None, Some(&active));
    let same = fingerprint_with_state("suspend", "u1", "理由", None, Some(&active));
    assert!(confirmer.consume(&c.token, &same).is_ok());

    let c = confirmer.prepare_with_state("suspend", "u1", "理由", None, Some(&active));
    let changed = fingerprint_with_state("suspend", "u1", "理由", None, Some(&suspended));
    let err = confirmer.consume(&c.token, &changed).unwrap_err();
    assert!(err.to_string().contains("不匹配"), "{err}");
}

#[tokio::test]
async fn a_state_change_between_preview_and_confirm_aborts_the_danger_action() {
    let (svc, port, store) = service().await;
    open_step_up(&store, "ops").await;
    port.set_current(
        "user",
        "u_1001",
        serde_json::json!({"user_id": "u_1001", "state": "active"}),
    );
    let preview = preview_of(svc.suspend(req("ops", Role::Moderator)).await.unwrap());
    assert_eq!(preview.current["state"], "active");

    // 预览后对象被别的人/别的事改了：确认时必须复读到同一状态才放行。
    port.set_current(
        "user",
        "u_1001",
        serde_json::json!({"user_id": "u_1001", "state": "suspended"}),
    );
    let mut confirmed = req("ops", Role::Moderator);
    confirmed.confirm = Some(preview.confirmation.token);
    let err = svc.suspend(confirmed).await.unwrap_err();
    assert!(err.to_string().contains("不匹配"), "{err}");
    assert!(port.calls().is_empty(), "状态变了不能真的发命令");
}

#[tokio::test]
async fn expired_confirmation_is_refused() {
    let confirmer = Confirmer::with_ttl(1);
    let c = confirmer.prepare("suspend", "u1", "理由", None);
    std::thread::sleep(std::time::Duration::from_millis(5));
    let err = confirmer
        .consume(&c.token, &fingerprint("suspend", "u1", "理由", None))
        .unwrap_err();
    assert!(err.to_string().contains("过期"), "{err}");
}

#[tokio::test]
async fn upstream_failure_is_audited_as_failed() {
    let (svc, port, store) = service().await;
    open_step_up(&store, "ops").await;
    port.fail_next(AdminError::upstream(503, "identity down"));
    let preview = preview_of(svc.suspend(req("ops", Role::Moderator)).await.unwrap());
    let mut confirmed = req("ops", Role::Moderator);
    confirmed.confirm = Some(preview.confirmation.token);
    let err = svc.suspend(confirmed).await.unwrap_err();
    assert!(
        matches!(err, AdminError::Upstream { status: 503, .. }),
        "{err:?}"
    );
    let log = svc
        .audit()
        .query(&crate::audit::Filter::default())
        .await
        .unwrap();
    assert!(
        log.rows
            .iter()
            .any(|e| e.outcome == "failed" && e.action == "suspend"),
        "上游失败必须留痕: {log:?}"
    );
}

#[tokio::test]
async fn ban_revokes_sessions_and_unban_is_reversible_with_trail() {
    let (svc, port, store) = service().await;
    open_step_up(&store, "ops").await;
    port.set_sessions_revoked(3);

    let preview = preview_of(svc.suspend(req("ops", Role::Moderator)).await.unwrap());
    let mut confirmed = req("ops", Role::Moderator);
    confirmed.confirm = Some(preview.confirmation.token);
    let effect = effect_of(svc.suspend(confirmed).await.unwrap());
    assert_eq!(effect.sessions_revoked, 3, "封禁必须连带踢会话");

    let mut undo = req("ops", Role::Moderator);
    undo.reason = "误封：证据不足".into();
    let preview = preview_of(svc.unsuspend(undo).await.unwrap());
    let mut confirmed = req("ops", Role::Moderator);
    confirmed.reason = "误封：证据不足".into();
    confirmed.confirm = Some(preview.confirmation.token);
    assert!(svc.unsuspend(confirmed).await.is_ok());

    let log = svc
        .audit()
        .query(&crate::audit::Filter::default())
        .await
        .unwrap();
    let actions: Vec<_> = log.rows.iter().map(|e| e.action.as_str()).collect();
    assert!(
        actions.contains(&"suspend") && actions.contains(&"unsuspend"),
        "{actions:?}"
    );
    assert!(log.rows.iter().all(|e| !e.reason.is_empty()));
    let suspend = log
        .rows
        .iter()
        .find(|e| e.action == "suspend")
        .expect("suspend audit row");
    assert_eq!(
        suspend.detail["confirmed_current"]["state"], "active",
        "执行审计必须留下确认时的服务端状态: {:?}",
        suspend.detail
    );
}

#[tokio::test]
async fn empty_reason_and_bad_target_are_rejected_before_the_port() {
    let (svc, port, store) = service().await;
    open_step_up(&store, "ops").await;
    let mut blank = req("ops", Role::Moderator);
    blank.reason = "   ".into();
    assert!(svc
        .suspend(blank)
        .await
        .unwrap_err()
        .to_string()
        .contains("理由"));

    let mut traversal = req("ops", Role::Moderator);
    traversal.target = "../../etc/passwd".into();
    assert!(svc.suspend(traversal).await.is_err());
    assert!(port.calls().is_empty());
}

#[tokio::test]
async fn case_lifecycle_requires_reason_at_every_step() {
    let (svc, _port, _store) = service().await;
    let case = svc
        .create_case(
            "ops",
            Role::Moderator,
            "t1",
            NewCase {
                kind: "report".into(),
                subject_kind: "user".into(),
                subject_id: "u_1".into(),
                reporter: "u_2".into(),
                reason: "骚扰".into(),
                appeal_of: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(case.state, "open");

    assert!(svc
        .transition(
            "ops",
            Role::Moderator,
            "t2",
            &case.id,
            CaseState::Rejected,
            "  ",
            None
        )
        .await
        .is_err());
    let err = svc
        .transition(
            "ops",
            Role::Moderator,
            "t3",
            &case.id,
            CaseState::Actioned,
            "成立",
            None,
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("不能从 open"), "{err}");
    let triaged = svc
        .transition(
            "ops",
            Role::Moderator,
            "t4",
            &case.id,
            CaseState::Triaged,
            "已认领",
            Some("ops"),
        )
        .await
        .unwrap();
    assert_eq!(triaged.assignee, "ops");
    let err = svc
        .transition(
            "ops",
            Role::Moderator,
            "t5",
            &case.id,
            CaseState::Actioned,
            "成立",
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AdminError::MfaRequired(_)), "{err:?}");
}

#[tokio::test]
async fn empty_case_list_is_not_an_error() {
    let (svc, _p, _s) = service().await;
    let page = svc.cases(&CaseFilter::default()).await.unwrap();
    assert_eq!(page.total, 0);
    assert!(page.rows.is_empty());
}
