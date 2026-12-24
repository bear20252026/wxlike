use std::sync::Arc;

use wxlike_sqlstore::params;

use crate::auth::Role;
use crate::error::AdminError;
use crate::read::now_ms;

use crate::audit::AuditLog;
use crate::auth::StepUp;
use crate::store::Store;

use super::model::rule_version_for;
use super::*;

fn service() -> (
    PublishingService,
    Arc<wxlike_publishing::PublishingDomain>,
    Store,
) {
    let store = Store::open_memory().unwrap();
    let audit = AuditLog::new(store.clone());
    let domain = Arc::new(wxlike_publishing::PublishingDomain::in_memory().unwrap());
    let port = Arc::new(DomainContentPort::new(domain.clone()));
    let svc = PublishingService::new(domain.clone(), audit, port, StepUp::new(store.clone()));
    (svc, domain, store)
}

fn open_step_up(store: &Store, actor: &str) {
    store
        .lock()
        .execute(
            "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES (?1, ?2) \
                 ON CONFLICT(account_id) DO UPDATE SET verified_at_ms = excluded.verified_at_ms",
            params![actor, now_ms()],
        )
        .unwrap();
}

fn sub(idem: &str) -> Submission {
    Submission {
        kind: "content".into(),
        subject_id: "post_1".into(),
        version: "v1".into(),
        idem: idem.into(),
    }
}

#[test]
fn submitted_by_is_always_the_authenticated_actor() {
    // M-11：归因只来自 AuthContext；Submission 上已没有可覆盖它的字段。
    let (svc, _p, _s) = service();
    let item = svc
        .submit("ops", Role::Moderator, "t1", sub("idem-actor"))
        .unwrap();
    assert_eq!(item.submitted_by, "ops");
}

#[test]
fn duplicate_submission_does_not_create_a_second_version() {
    let (svc, _p, _s) = service();
    let a = svc
        .submit("ops", Role::Moderator, "t1", sub("idem-1"))
        .unwrap();
    let b = svc
        .submit("ops", Role::Moderator, "t2", sub("idem-1"))
        .unwrap();
    assert_eq!(a.id, b.id);
    assert_eq!(svc.queue(&QueueFilter::default()).unwrap().total, 1);
    // 不同 idem 才是新条目
    let c = svc
        .submit("ops", Role::Moderator, "t3", sub("idem-2"))
        .unwrap();
    assert_ne!(a.id, c.id);
}

#[test]
fn unknown_kind_is_rejected_with_the_allowed_list() {
    let (svc, _p, _s) = service();
    let mut bad = sub("x");
    bad.kind = "podcast".into();
    let err = svc.submit("ops", Role::Moderator, "t", bad).unwrap_err();
    assert!(err.to_string().contains("content/mini/service"), "{err}");
}

#[tokio::test]
async fn reviewer_cannot_sign_and_signer_can() {
    let (svc, domain, store) = service();
    open_step_up(&store, "ops");
    let rel = svc
        .create_release("ops", Role::Publisher, "t1", "app_1", "1.0.0", "idem-a")
        .unwrap();
    // 审核岗（moderator）签不了
    let err = svc
        .sign("ops", Role::Moderator, "t2", &rel.id)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("publisher"), "{err}");
    // 发布岗可以，但要 step-up
    store.lock().execute("DELETE FROM g14_stepup", []).unwrap();
    let err = svc
        .sign("ops", Role::Publisher, "t3", &rel.id)
        .await
        .unwrap_err();
    assert!(matches!(err, AdminError::MfaRequired(_)), "{err:?}");
    open_step_up(&store, "ops");
    let signed = svc
        .sign("ops", Role::Publisher, "t4", &rel.id)
        .await
        .unwrap();
    assert_eq!(signed.state, "signed");
    let cmds = domain.release_commands().unwrap();
    assert!(
        cmds.iter().any(|(kind, _, app, ver, idem)| kind == "sign"
            && app == "app_1"
            && ver == "1.0.0"
            && idem == "mini:app_1:1.0.0:sign"),
        "{cmds:?}"
    );
}

#[tokio::test]
async fn publish_is_idempotent_and_records_domain_command() {
    let (svc, domain, store) = service();
    open_step_up(&store, "ops");
    let rel = svc
        .create_release("ops", Role::Publisher, "t1", "app_1", "1.0.0", "idem-a")
        .unwrap();
    let rel = svc
        .sign("ops", Role::Publisher, "t2", &rel.id)
        .await
        .unwrap();
    let published = svc
        .publish("ops", Role::Publisher, "t3", &rel.id)
        .await
        .unwrap();
    assert_eq!(published.state, "published");
    let before = domain.release_commands().unwrap().len();
    let again = svc
        .publish("ops", Role::Publisher, "t4", &rel.id)
        .await
        .unwrap();
    assert_eq!(again.state, "published");
    assert_eq!(domain.release_commands().unwrap().len(), before);
    assert!(domain
        .release_commands()
        .unwrap()
        .iter()
        .any(|(kind, _, app, ver, idem)| kind == "publish"
            && app == "app_1"
            && ver == "1.0.0"
            && idem == "mini:app_1:1.0.0:publish"));
    assert_eq!(svc.releases(Some("app_1")).unwrap().len(), 1);
}

#[tokio::test]
async fn release_transitions_are_cas_guarded_and_reconcile_returns_to_retryable() {
    let (svc, domain, store) = service();
    open_step_up(&store, "ops");
    let rel = svc
        .create_release("ops", Role::Publisher, "t1", "app_1", "1.0.0", "idem-cas")
        .unwrap();
    // 第一个签名预占成功，第二个并发预占看到状态已变，必须失败。
    assert!(svc.transition_release(&rel.id, "draft", "signing").unwrap());
    assert!(!svc.transition_release(&rel.id, "draft", "signing").unwrap());
    // 模拟进程在调签名服务前中断：reconcile 把 signing 退回 draft。
    let reconciled = svc
        .reconcile_release("ops", Role::Publisher, "t2", &rel.id)
        .unwrap();
    assert_eq!(reconciled.state, "draft");

    let signed = svc
        .sign("ops", Role::Publisher, "t3", &rel.id)
        .await
        .unwrap();
    assert_eq!(signed.state, "signed");
    assert!(domain
        .release_commands()
        .unwrap()
        .iter()
        .any(|(kind, _, app, ver, idem)| kind == "sign"
            && app == "app_1"
            && ver == "1.0.0"
            && idem == "mini:app_1:1.0.0:sign"));

    // publishing 预占中断后 reconcile 回 signed，重试发布仍用同一幂等键。
    assert!(svc
        .transition_release(&rel.id, "signed", "publishing")
        .unwrap());
    let reconciled = svc
        .reconcile_release("ops", Role::Publisher, "t4", &rel.id)
        .unwrap();
    assert_eq!(reconciled.state, "signed");
    let published = svc
        .publish("ops", Role::Publisher, "t5", &rel.id)
        .await
        .unwrap();
    assert_eq!(published.state, "published");
    assert!(domain
        .release_commands()
        .unwrap()
        .iter()
        .any(|(kind, _, app, ver, idem)| kind == "publish"
            && app == "app_1"
            && ver == "1.0.0"
            && idem == "mini:app_1:1.0.0:publish"));
}

#[tokio::test]
async fn takedown_changes_visibility_and_restore_reverts_it() {
    let (svc, domain, store) = service();
    open_step_up(&store, "ops");
    let item = svc
        .submit("ops", Role::Moderator, "t1", sub("idem-t"))
        .unwrap();
    let approved = svc
        .decide(
            "ops",
            Role::Moderator,
            "t2",
            &item.id,
            Decision::Approve,
            "无问题",
        )
        .await
        .unwrap();
    assert_eq!(approved.state, "approved");

    // 下架要 step-up
    store.lock().execute("DELETE FROM g14_stepup", []).unwrap();
    let err = svc
        .decide(
            "ops",
            Role::Moderator,
            "t3",
            &item.id,
            Decision::TakeDown,
            "违规",
        )
        .await
        .unwrap_err();
    assert!(matches!(err, AdminError::MfaRequired(_)), "{err:?}");
    open_step_up(&store, "ops");

    let down = svc
        .decide(
            "ops",
            Role::Moderator,
            "t4",
            &item.id,
            Decision::TakeDown,
            "违规",
        )
        .await
        .unwrap();
    assert_eq!(down.state, "taken_down");
    assert!(domain
        .visibility_commands()
        .unwrap()
        .iter()
        .any(|(_, _, state, _, _)| state == "taken_down"));

    let up = svc
        .decide(
            "ops",
            Role::Moderator,
            "t5",
            &item.id,
            Decision::Restore,
            "申诉通过",
        )
        .await
        .unwrap();
    assert_eq!(up.state, "approved");
    assert!(domain
        .visibility_commands()
        .unwrap()
        .iter()
        .any(|(_, _, state, _, _)| state == "approved"));
}

#[tokio::test]
async fn illegal_transitions_are_refused() {
    let (svc, _p, _s) = service();
    let item = svc
        .submit("ops", Role::Moderator, "t", sub("idem-i"))
        .unwrap();
    // pending 不能下架
    let err = svc
        .decide(
            "ops",
            Role::Moderator,
            "t",
            &item.id,
            Decision::TakeDown,
            "违规",
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("pending"), "{err}");
    // 驳回后不能再批准
    svc.decide(
        "ops",
        Role::Moderator,
        "t",
        &item.id,
        Decision::Reject,
        "违规",
    )
    .await
    .unwrap();
    let err = svc
        .decide(
            "ops",
            Role::Moderator,
            "t",
            &item.id,
            Decision::Approve,
            "改判",
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("rejected"), "{err}");
}

#[test]
fn service_config_never_accepts_or_returns_plaintext_secrets() {
    let (svc, _p, _s) = service();
    let mut patch = ServicePatch {
        title: "翻译".into(),
        category: "ai".into(),
        regions: vec!["CN".into()],
        enabled: true,
        key_ref: "vault://wxlike/translation#api_key".into(),
    };
    let cfg = svc
        .upsert_service("ops", Role::Publisher, "t1", "svc_translate", patch.clone())
        .unwrap();
    assert!(cfg.secret_configured);
    let json = serde_json::to_string(&cfg).unwrap();
    assert!(!json.contains("sk_live"), "{json}");
    assert!(json.contains("vault://"), "回执里要有引用");

    // 明文密钥直接拒
    patch.key_ref = "sk_live_abcdef123456".into();
    let err = svc
        .upsert_service("ops", Role::Publisher, "t2", "svc_translate", patch)
        .unwrap_err();
    assert!(err.to_string().contains("vault://"), "{err}");
    // 拒绝的写入不改版本
    assert_eq!(svc.service("svc_translate").unwrap().unwrap().version, 1);
}

#[test]
fn service_config_updates_are_versioned() {
    let (svc, _p, _s) = service();
    let base = ServicePatch {
        title: "地图".into(),
        category: "tools".into(),
        regions: vec!["CN".into(), "SG".into()],
        enabled: false,
        key_ref: "vault://wxlike/map".into(),
    };
    let v1 = svc
        .upsert_service("ops", Role::Publisher, "t1", "svc_map", base.clone())
        .unwrap();
    let v2 = svc
        .upsert_service(
            "ops",
            Role::Publisher,
            "t2",
            "svc_map",
            ServicePatch {
                enabled: true,
                ..base
            },
        )
        .unwrap();
    assert_eq!((v1.version, v2.version), (1, 2));
    assert_eq!(v2.regions, vec!["CN".to_string(), "SG".to_string()]);
    let log = svc.audit().query(&crate::audit::Filter::default()).unwrap();
    assert!(log
        .rows
        .iter()
        .any(|e| e.action == "service.upsert" && e.after_digest != e.before_digest));
}

#[test]
fn rule_versions_are_pinned_per_kind() {
    assert_eq!(rule_version_for("content"), Some("content-policy-2026.10"));
    assert_eq!(rule_version_for("podcast"), None);
    let (svc, _p, _s) = service();
    let item = svc
        .submit("ops", Role::Moderator, "t", sub("idem-r"))
        .unwrap();
    assert_eq!(item.rule_version, "content-policy-2026.10");
    assert_eq!(rules().len(), 3);
}
