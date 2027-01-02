//! queue_scheduling：由 crates/video/tests/jobs_queue.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：退避/幂等/时钟回收/失败计数/重排队/成功落盘。

use super::*;

#[test]
fn backoff_ladder_matches_the_outbox() {
    // 与 client-core outbox_kernel 同一个 1/2/4/8/16/30s：两套退避会让用户在
    // 一处等 30 秒、另一处等 5 分钟
    assert_eq!(backoff_ms(0), BASE_DELAY_MS);
    assert_eq!(backoff_ms(1), 1_000);
    assert_eq!(backoff_ms(2), 2_000);
    assert_eq!(backoff_ms(3), 4_000);
    assert_eq!(backoff_ms(4), 8_000);
    assert_eq!(backoff_ms(5), 16_000);
    assert_eq!(backoff_ms(6), 30_000);
    // 上限与"绝不溢出"
    assert_eq!(backoff_ms(7), MAX_DELAY_MS);
    assert_eq!(backoff_ms(u32::MAX), MAX_DELAY_MS);
}

#[tokio::test]
async fn submit_same_bytes_does_not_expose_the_other_owners_job() {
    let Some(store) = maybe_store("cross-owner").await else {
        return;
    };
    let bytes = bytes_of("same-content");
    let alice = store
        .submit_job(&bytes, "alice", Some("http://127.0.0.1:9/cb"))
        .await
        .unwrap();
    assert_eq!(alice.job.owner, "alice");
    assert_eq!(
        alice.job.callback_url.as_deref(),
        Some("http://127.0.0.1:9/cb")
    );

    // 让作业带上 owner 才看得到的错误字段
    let failed = store.run_job(&alice.job.job_id).await.unwrap();
    assert!(failed.last_error.is_some(), "假字节应留下可读错误");

    let bob = store.submit_job(&bytes, "bob", None).await.unwrap();
    assert!(!bob.newly_queued, "内容哈希命中已有作业");
    assert_eq!(bob.job.owner, "bob", "不能把 alice 的 owner 回给 bob");
    assert!(bob.job.callback_url.is_none(), "不能泄露 alice 的回调地址");
    assert!(bob.job.callback_error.is_none());
    assert!(bob.job.last_error.is_none(), "不能泄露 alice 的转码错误");
    assert_eq!(bob.job.callback_state, CallbackState::None);

    let stored = store.job(&alice.job.job_id).await.unwrap().unwrap();
    assert_eq!(stored.owner, "alice", "原作业归属不能被 bob 改写");
    assert_eq!(
        stored.callback_url.as_deref(),
        Some("http://127.0.0.1:9/cb")
    );
}

#[tokio::test]
async fn submit_is_idempotent_by_content_hash() {
    let Some(store) = maybe_store("idempotent").await else {
        return;
    };
    let bytes = bytes_of("same-bytes");
    let expect_id = store.content_id(&bytes);

    let first = store.submit_job(&bytes, "tester", None).await.unwrap();
    assert!(first.newly_queued);
    assert_eq!(first.job.job_id, expect_id);
    assert_eq!(first.job.job_id.len(), 64, "job_id 就是内容哈希");
    assert_eq!(first.job.state, JobState::Pending);
    assert_eq!(first.job.attempts, 0);
    assert_eq!(first.job.source_size, bytes.len() as u64);
    assert_eq!(first.job.callback_state, CallbackState::None);
    assert!(first.job.callback_url.is_none());
    assert!(
        store.pending_dir(&expect_id).join("source").is_file(),
        "源字节先落盘"
    );

    // 同一份字节再提交：不新增、不重排、id 不变
    let again = store.submit_job(&bytes, "tester", None).await.unwrap();
    assert!(!again.newly_queued, "重复提交不该产生第二个作业");
    assert_eq!(again.job.job_id, expect_id);
    assert_eq!(again.job.state, JobState::Pending);

    // 不同字节 = 不同作业
    let other = store
        .submit_job(&bytes_of("other"), "tester", None)
        .await
        .unwrap();
    assert_ne!(other.job.job_id, expect_id);

    // 空字节直接拒绝：空文件转不出任何东西，也不该占一个作业号
    assert!(store.submit_job(b"", "tester", None).await.is_err());
}

#[tokio::test]
async fn due_respects_the_clock_and_reclaims_stale_running() {
    let Some(store) = maybe_store("due").await else {
        return;
    };
    let job = store
        .submit_job(&bytes_of("due"), "tester", None)
        .await
        .unwrap()
        .job;

    // 现在到点
    assert_eq!(store.due_jobs(now() + 1, 4).await.unwrap().len(), 1);
    // 未来不到点
    assert!(store
        .due_jobs(now() - 10_000, 4)
        .await
        .unwrap()
        .iter()
        .all(|j| j.job_id != job.job_id));

    // 领取后不再到点
    assert!(store.claim_job(&job.job_id).await.unwrap());
    assert!(store
        .due_jobs(now() + 1, 4)
        .await
        .unwrap()
        .iter()
        .all(|j| j.job_id != job.job_id));
    // 重复领取被 CAS 挡住（两个 worker 不会转同一份）
    assert!(!store.claim_job(&job.job_id).await.unwrap());

    // running 卡超过 STALE_RUNNING_MS = worker 死了，重新可领
    let stale_now = now() + STALE_RUNNING_MS + 60_000;
    let reclaimed = store.due_jobs(stale_now, 4).await.unwrap();
    assert_eq!(reclaimed.len(), 1, "卡死的 running 必须能被重新领取");
    assert_eq!(reclaimed[0].job_id, job.job_id);
    assert_eq!(reclaimed[0].state, JobState::Running);
}

#[tokio::test]
async fn stale_running_job_is_reclaimed_and_run() {
    let Some(store) = maybe_store("stale-run").await else {
        return;
    };
    let job = store
        .submit_job(&bytes_of("stale-run"), "tester", None)
        .await
        .unwrap()
        .job;
    // 模拟 worker 在很久以前领了作业后崩溃：state=running, updated_at 已过期。
    let old = now() - STALE_RUNNING_MS - 1_000;
    assert!(store.claim_job_at(&job.job_id, old).await.unwrap());
    assert!(store
        .due_jobs(now(), 4)
        .await
        .unwrap()
        .iter()
        .any(|j| j.job_id == job.job_id));

    // run_job 的 CAS 必须能重新领到这条 stale running；旧实现只认 pending，
    // 会直接报 "not claimable" 并让整轮 worker 退出。
    let updated = store.run_job(&job.job_id).await.unwrap();
    assert_ne!(
        updated.state,
        JobState::Running,
        "stale running 必须被重新执行: {updated:?}"
    );
    assert_eq!(updated.attempts, 1, "重新领取后要真的跑一轮: {updated:?}");
}

#[tokio::test]
async fn failures_burn_attempts_then_go_terminal() {
    let Some(store) = maybe_store("fail").await else {
        return;
    };
    let job = store
        .submit_job(&bytes_of("fail"), "tester", None)
        .await
        .unwrap()
        .job;

    for attempt in 1..MAX_JOB_ATTEMPTS {
        let updated = store
            .fail_job(
                &job.job_id,
                &JobFailure::retryable("ffmpeg exited non-zero"),
            )
            .await
            .unwrap();
        assert_eq!(updated.attempts, attempt);
        assert_eq!(updated.state, JobState::Pending, "还没到上限就继续排");
        assert!(updated
            .last_error
            .as_deref()
            .unwrap()
            .contains("ffmpeg exited"));
        // 到点时间按退避往后推
        let delay = updated.next_retry_at - now();
        assert!(delay >= backoff_ms(attempt) as i64 - 2_000, "delay {delay}");
    }

    // 最后一次：次数用尽 → failed，不再自动重试
    let terminal = store
        .fail_job(&job.job_id, &JobFailure::retryable("still broken"))
        .await
        .unwrap();
    assert_eq!(terminal.state, JobState::Failed);
    assert_eq!(terminal.attempts, MAX_JOB_ATTEMPTS);
    assert!(store
        .due_jobs(now() + 60_000, 4)
        .await
        .unwrap()
        .iter()
        .all(|j| j.job_id != job.job_id));

    // 人工重试才让它回到队列，并把次数清零
    let requeued = store.requeue_job(&job.job_id).await.unwrap().unwrap();
    assert_eq!(requeued.state, JobState::Pending);
    assert_eq!(requeued.attempts, 0);
    assert!(requeued.last_error.is_none());
}

#[tokio::test]
async fn throttled_does_not_burn_attempts_and_permanent_fails_at_once() {
    let Some(store) = maybe_store("throttle").await else {
        return;
    };
    let throttled = store
        .submit_job(&bytes_of("throttle-a"), "tester", None)
        .await
        .unwrap()
        .job;
    for _ in 0..8 {
        let updated = store
            .fail_job(&throttled.job_id, &JobFailure::throttled("cpu busy"))
            .await
            .unwrap();
        assert_eq!(updated.attempts, 0, "限流不是失败，不能烧额度");
        assert_eq!(updated.state, JobState::Pending);
    }

    let permanent = store
        .submit_job(&bytes_of("throttle-b"), "tester", None)
        .await
        .unwrap()
        .job;
    let done = store
        .fail_job(
            &permanent.job_id,
            &JobFailure::permanent("staged size mismatch"),
        )
        .await
        .unwrap();
    assert_eq!(done.state, JobState::Failed, "不可重试的错误立刻终态");
    assert_eq!(done.attempts, 1, "记一次真实尝试，但不再排重试");
}

#[tokio::test]
async fn requeue_only_touches_failed_jobs() {
    let Some(store) = maybe_store("requeue").await else {
        return;
    };
    let pending = store
        .submit_job(&bytes_of("requeue-p"), "tester", None)
        .await
        .unwrap()
        .job;
    assert!(
        store.requeue_job(&pending.job_id).await.unwrap().is_none(),
        "还在排队的作业不能'重试'——那会绕过退避"
    );
    let missing = "f".repeat(64);
    assert!(store.requeue_job(&missing).await.unwrap().is_none());

    let running = store
        .submit_job(&bytes_of("requeue-r"), "tester", None)
        .await
        .unwrap()
        .job;
    store.claim_job(&running.job_id).await.unwrap();
    assert!(store.requeue_job(&running.job_id).await.unwrap().is_none());
}

#[tokio::test]
async fn success_stores_the_result_and_clears_staged_bytes() {
    let Some(store) = maybe_store("success").await else {
        return;
    };
    let job = store
        .submit_job(&bytes_of("success"), "tester", None)
        .await
        .unwrap()
        .job;
    assert!(store.pending_dir(&job.job_id).join("source").is_file());

    let result = ingested(&job.job_id);
    let done = store.succeed_job(&job.job_id, &result).await.unwrap();
    assert_eq!(done.state, JobState::Succeeded);
    assert_eq!(done.result.as_ref(), Some(&result), "结果要能原样读回来");
    assert!(done.last_error.is_none());
    assert_eq!(done.callback_state, CallbackState::NotConfigured);
    assert!(
        !store.pending_dir(&job.job_id).exists(),
        "成功的作业不该再占着源字节"
    );

    // 重复 succeed（幂等）不会把已送达的回调退回待发
    store
        .record_callback(&job.job_id, &Delivery::Delivered)
        .await
        .unwrap();
    let again = store.succeed_job(&job.job_id, &result).await.unwrap();
    assert_eq!(again.callback_state, CallbackState::Delivered);
}
