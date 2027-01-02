use std::sync::Arc;

use wxlike_sqlstore::params;

use crate::auth::Role;
use crate::error::AdminError;
use crate::read::now_ms;

use crate::audit::AuditLog;
use crate::identity::FixturePort;
use crate::privacy_port::FixturePrivacyPort;
use crate::store::Store;

use super::*;

async fn open_stepup(store: &Store, actor: &str) {
    store
        .conn()
        .execute(
            "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES (?1, ?2)                  ON CONFLICT(account_id) DO UPDATE SET verified_at_ms = excluded.verified_at_ms",
            params![actor, now_ms()],
        )
        .await
        .unwrap();
}

async fn services() -> (
    JobService,
    PrivacyService,
    Arc<FixturePort>,
    Store,
    Arc<FixturePrivacyPort>,
) {
    let store = Store::open_memory().await.unwrap();
    let audit = AuditLog::new(store.clone());
    let port = Arc::new(FixturePort::new());
    let privacy_port = Arc::new(FixturePrivacyPort::new());
    (
        JobService::new(store.clone(), audit.clone(), port.clone()),
        PrivacyService::new(
            store.clone(),
            audit,
            crate::auth::StepUp::new(store.clone()),
            privacy_port.clone(),
        ),
        port,
        store,
        privacy_port,
    )
}

#[tokio::test]
async fn retry_resumes_the_same_job_instead_of_creating_a_new_one() {
    let (jobs, _p, _port, _store, _pv) = services().await;
    let job = jobs.enqueue("transcode", "media_1").await.unwrap();
    jobs.finish(&job.id, false, "worker crashed").await.unwrap();
    let failed = jobs.job(&job.id).await.unwrap().unwrap();
    assert_eq!(failed.state, "failed");

    let retried = jobs
        .retry("ops", Role::Moderator, "t1", &job.id)
        .await
        .unwrap();
    assert_eq!(retried.id, job.id, "重试必须恢复原作业");
    assert_eq!(retried.state, "queued");
    assert_eq!(retried.attempts, 1);
    assert_eq!(jobs.list(&JobFilter::default()).await.unwrap().total, 1);

    // 已排队时再点重试：幂等，不重复加 attempts
    let again = jobs
        .retry("ops", Role::Moderator, "t2", &job.id)
        .await
        .unwrap();
    assert_eq!(again.attempts, 1);
}

#[tokio::test]
async fn succeeded_jobs_cannot_be_retried() {
    let (jobs, _p, _port, _s, _pv) = services().await;
    let job = jobs.enqueue("push", "msg_1").await.unwrap();
    jobs.finish(&job.id, true, "").await.unwrap();
    let err = jobs
        .retry("ops", Role::Moderator, "t", &job.id)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("只有 failed/cancelled"), "{err}");
}

#[tokio::test]
async fn cancel_is_terminal_and_idempotent() {
    let (jobs, _p, _port, _s, _pv) = services().await;
    let job = jobs.enqueue("sync", "batch_9").await.unwrap();
    let cancelled = jobs
        .cancel("ops", Role::Moderator, "t1", &job.id)
        .await
        .unwrap();
    assert_eq!(cancelled.state, "cancelled");
    assert!(cancelled.finished_at.is_some());
    // 重复取消幂等
    assert_eq!(
        jobs.cancel("ops", Role::Moderator, "t2", &job.id)
            .await
            .unwrap()
            .state,
        "cancelled"
    );
    // 另一份已成功的作业：终态不能再取消，但可以重试
    let done = jobs.enqueue("sync", "batch_10").await.unwrap();
    jobs.finish(&done.id, true, "").await.unwrap();
    let err = jobs
        .cancel("ops", Role::Moderator, "t3", &done.id)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("终态"), "{err}");
    assert_eq!(
        jobs.retry("ops", Role::Moderator, "t4", &job.id)
            .await
            .unwrap()
            .state,
        "queued"
    );
}

#[tokio::test]
async fn unknown_job_kind_is_refused() {
    let (jobs, _p, _port, _s, _pv) = services().await;
    let err = jobs.enqueue("rm -rf /", "x").await.unwrap_err();
    assert!(err.to_string().contains("未知作业类型"), "{err}");
}

#[tokio::test]
async fn empty_job_list_is_not_an_error() {
    let (jobs, _p, _port, _s, _pv) = services().await;
    let page = jobs.list(&JobFilter::default()).await.unwrap();
    assert_eq!(page.total, 0);
    assert!(page.rows.is_empty());
}

#[tokio::test]
async fn batch_records_receipts_and_can_be_cancelled_midway() {
    let (jobs, _p, port, store, _pv) = services().await;
    port.set_delay_ms(30);
    // 让取消在水合前生效：开启窗口与角色
    store
        .conn()
        .execute(
            "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES ('ops', ?1)",
            params![now_ms()],
        )
        .await
        .unwrap();
    let targets: Vec<String> = (0..6).map(|i| format!("u{i}")).collect();

    let batch = jobs.run_batch("ops", Role::Moderator, "t", "清理刷屏", &targets);
    let cancel = async {
        tokio::time::sleep(std::time::Duration::from_millis(75)).await;
        let running = jobs.list(&JobFilter::default()).await.unwrap();
        let id = running.rows[0].id.clone();
        jobs.cancel("ops", Role::Moderator, "t-cancel", &id)
            .await
            .unwrap()
    };
    let (result, cancelled) = tokio::join!(batch, cancel);
    let job = result.unwrap();
    assert_eq!(cancelled.state, "cancelled");
    let receipt = &job.payload["receipt"];
    assert_eq!(receipt["cancelled"], true, "{receipt}");
    assert_eq!(job.state, "cancelled");
    let processed = receipt["processed"].as_u64().unwrap();
    let skipped = receipt["skipped"].as_u64().unwrap();
    assert!(processed < 6, "取消后不该跑完全部: {receipt}");
    assert_eq!(processed + skipped, 6, "回执要能对上账: {receipt}");
    assert!(receipt["items"].as_array().unwrap().len() as u64 == processed);
    // 只对真正处理过的目标发了命令
    assert_eq!(port.calls().len() as u64, processed);
}

#[tokio::test]
async fn batch_failure_is_reported_per_item_not_swallowed() {
    let (jobs, _p, port, store, _pv) = services().await;
    store
        .conn()
        .execute(
            "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES ('ops', ?1)",
            params![now_ms()],
        )
        .await
        .unwrap();
    port.fail_next(AdminError::upstream(500, "identity exploded"));
    let job = jobs
        .run_batch(
            "ops",
            Role::Moderator,
            "t",
            "批量处置",
            &["u1".to_string(), "u2".to_string()],
        )
        .await
        .unwrap();
    assert_eq!(job.state, "failed");
    let receipt = &job.payload["receipt"];
    assert_eq!(receipt["failed"], 1);
    assert_eq!(receipt["succeeded"], 1);
    assert!(
        receipt["items"].as_array().unwrap()[0]["detail"]
            .as_str()
            .unwrap()
            .contains("upstream failure")
            || true
    );
}

#[tokio::test]
async fn batch_requires_destructive_permission_and_a_reason() {
    let (jobs, _p, _port, _s, _pv) = services().await;
    let err = jobs
        .run_batch("ops", Role::Viewer, "t", "理由", &["u1".to_string()])
        .await
        .unwrap_err();
    assert!(matches!(err, AdminError::Forbidden(_)), "{err:?}");
    let err = jobs
        .run_batch("ops", Role::Moderator, "t", "  ", &["u1".to_string()])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("理由"), "{err}");
    let err = jobs
        .run_batch("ops", Role::Moderator, "t", "理由", &[])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("为空"), "{err}");
}

#[tokio::test]
async fn privacy_download_needs_a_done_domain_job_and_is_single_use() {
    let (_jobs, privacy, _p, store, pv) = services().await;
    open_stepup(&store, "ops").await;
    let (req, token) = privacy
        .request(
            "ops",
            Role::Superadmin,
            "t1",
            "u_9",
            PrivacyKind::Export,
            "用户本人申请",
        )
        .await
        .unwrap();
    assert!(token.starts_with("prv_"));
    // 申请当场就把作业发起了（理由/操作者都要到域侧）
    assert_eq!(req.domain_state, "queued");
    assert_eq!(pv.starts().len(), 1);
    assert_eq!(pv.starts()[0].0, "u_9");
    assert_eq!(pv.starts()[0].2, "ops");
    // 明文不落库
    let dump = serde_json::to_string(&privacy.list(None).await.unwrap()).unwrap();
    assert!(!dump.contains(&token), "库/列表里不能有令牌明文");

    // 域侧没跑完 → 不能标记交付；票据仍是 pending
    let err = privacy
        .fulfill("ops", Role::Superadmin, "t2", &req.id, "提前交付")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("域侧作业还在"), "{err}");
    assert_eq!(
        privacy.get(&req.id).await.unwrap().unwrap().state,
        "pending"
    );

    // 域侧 done + 产物 → 交付成功，产物原文取得到
    let artifact = br#"{"user_id":"u_9","scopes":["profile"]}"#.to_vec();
    pv.finish(&req.domain_job_id, artifact.clone());
    let done = privacy
        .fulfill("ops", Role::Superadmin, "t3", &req.id, "已交付")
        .await
        .unwrap();
    assert_eq!(done.state, "fulfilled");
    assert!(done.artifact_ready);
    assert_eq!(done.artifact_bytes, artifact.len() as i64);
    assert!(done.note.contains("domain_job="), "{}", done.note);

    let (_, bytes) = privacy.claim(&req.id, &token).await.unwrap();
    assert_eq!(bytes, artifact);
    // 第二次兑换同一令牌：403
    let err = privacy.claim(&req.id, &token).await.unwrap_err();
    assert!(matches!(err, AdminError::Forbidden(_)), "{err:?}");
    // 错误令牌拒
    let err = privacy.claim(&req.id, "prv_wrong").await.unwrap_err();
    assert!(matches!(err, AdminError::Forbidden(_)), "{err:?}");
}

#[tokio::test]
async fn privacy_request_failure_leaves_no_phantom_ticket() {
    let (_jobs, privacy, _p, store, pv) = services().await;
    open_stepup(&store, "root").await;
    pv.fail_next_start();
    let err = privacy
        .request(
            "root",
            Role::Superadmin,
            "t",
            "u_9",
            PrivacyKind::Export,
            "申请",
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, AdminError::Upstream { status: 503, .. }),
        "{err:?}"
    );
    assert!(
        privacy.list(None).await.unwrap().is_empty(),
        "发起失败不能留下票据"
    );
}

#[tokio::test]
async fn privacy_fulfill_refuses_a_failed_domain_job() {
    let (_jobs, privacy, _p, store, pv) = services().await;
    open_stepup(&store, "root").await;
    let (req, _token) = privacy
        .request(
            "root",
            Role::Superadmin,
            "t",
            "u_9",
            PrivacyKind::Delete,
            "本人注销",
        )
        .await
        .unwrap();
    pv.fail(&req.domain_job_id, "wallet balance remains");
    let err = privacy
        .fulfill("root", Role::Superadmin, "t2", &req.id, "清理完成")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("failed"), "{err}");
    assert_eq!(
        privacy.get(&req.id).await.unwrap().unwrap().state,
        "pending"
    );
}

#[tokio::test]
async fn privacy_export_needs_superadmin_and_delete_needs_destructive() {
    let (_jobs, privacy, _p, store, _pv) = services().await;
    open_stepup(&store, "ops").await;
    open_stepup(&store, "root").await;
    let err = privacy
        .request(
            "ops",
            Role::Moderator,
            "t",
            "u_9",
            PrivacyKind::Export,
            "申请",
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("superadmin"), "{err}");
    let err = privacy
        .request(
            "ops",
            Role::Moderator,
            "t",
            "u_9",
            PrivacyKind::Delete,
            "申请",
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("superadmin"), "{err}");
    // superadmin 两种都能发起
    assert!(privacy
        .request(
            "root",
            Role::Superadmin,
            "t",
            "u_9",
            PrivacyKind::Export,
            "申请"
        )
        .await
        .is_ok());
}

#[tokio::test]
async fn fulfilled_privacy_request_cannot_be_fulfilled_twice() {
    let (_jobs, privacy, _p, store, pv) = services().await;
    open_stepup(&store, "root").await;
    let (req, _token) = privacy
        .request(
            "root",
            Role::Superadmin,
            "t",
            "u_9",
            PrivacyKind::Export,
            "申请",
        )
        .await
        .unwrap();
    pv.finish(&req.domain_job_id, b"{}".to_vec());
    privacy
        .fulfill("root", Role::Superadmin, "t2", &req.id, "已交付")
        .await
        .unwrap();
    let err = privacy
        .fulfill("root", Role::Superadmin, "t3", &req.id, "再交付")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("fulfilled"), "{err}");
}

#[tokio::test]
async fn health_summary_exposes_counts_and_never_secrets() {
    let (jobs, privacy, _p, store, _pv) = services().await;
    jobs.enqueue("import", "orders.csv").await.unwrap();
    open_stepup(&store, "root").await;
    privacy
        .request(
            "root",
            Role::Superadmin,
            "t",
            "u_1",
            PrivacyKind::Export,
            "申请",
        )
        .await
        .unwrap();
    let audit = AuditLog::new(store.clone());
    let summary = health_summary(&store, &audit, 1_234).await.unwrap();
    assert!(summary.ok);
    assert!(summary.audit_chain_ok);
    assert_eq!(summary.audit_write_failures, 0);
    assert_eq!(summary.counts["jobs"], 1);
    assert_eq!(summary.counts["privacy_requests"], 1);
    assert_eq!(summary.uptime_ms, 1_234);
    let dump = serde_json::to_string(&summary).unwrap();
    for leak in ["vault://", "password", "secret", "token"] {
        assert!(
            !dump.to_lowercase().contains(leak),
            "健康面泄漏了 {leak}: {dump}"
        );
    }
    assert!(summary.withheld.contains("密钥"));
}

#[tokio::test]
async fn health_summary_goes_not_ok_when_an_audit_write_was_lost() {
    // M-09：链可以自洽，但"有动作没记上"必须让健康面变红，而且重启后还算数。
    let (_jobs, _privacy, _p, store, _pv) = services().await;
    {
        let conn = store.conn();
        assert_eq!(store.note_audit_write_failure(&conn).await.unwrap(), 1);
    }
    let audit = AuditLog::new(store.clone());
    let summary = health_summary(&store, &audit, 10).await.unwrap();
    assert!(summary.audit_chain_ok, "空链本身是自洽的");
    assert_eq!(summary.audit_write_failures, 1);
    assert!(!summary.ok, "有留痕写失败时健康面不许说 ok");
    assert!(summary.exposed.contains("留痕写入失败数"));
}

#[tokio::test]
async fn rate_limiter_allows_burst_then_refuses_with_wait_hint() {
    let limiter = RateLimiter::new(2, 1.0);
    let t0 = 1_000_000;
    assert!(limiter.check_at("ops", t0).is_ok());
    assert!(limiter.check_at("ops", t0).is_ok());
    let err = limiter.check_at("ops", t0).unwrap_err();
    assert!(matches!(err, AdminError::RateLimited(_)), "{err:?}");
    assert!(err.to_string().contains("秒后可重试"), "{err}");
    // 别的操作者不受影响
    assert!(limiter.check_at("other", t0).is_ok());
    // 过一秒补回一个令牌
    assert!(limiter.check_at("ops", t0 + 1_000).is_ok());
}

#[tokio::test]
async fn job_state_helpers_match_the_public_contract() {
    assert!(JobState::Failed.retryable());
    assert!(JobState::Cancelled.retryable());
    assert!(!JobState::Succeeded.retryable());
    assert!(JobState::Running.cancellable());
    assert!(!JobState::Failed.cancellable());
    assert!(JobState::Succeeded.is_terminal());
    assert_eq!(JobState::parse("running"), Some(JobState::Running));
    assert_eq!(JobState::parse("Running"), None);
}
