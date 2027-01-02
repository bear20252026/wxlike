//! staged_source_failures：由 crates/video/tests/jobs_queue.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：暂存源缺失/损坏的可重试与永久失败。

use super::*;

#[tokio::test]
async fn missing_staged_source_is_a_retryable_failure_not_a_panic() {
    let Some(store) = maybe_store("missing-src").await else {
        return;
    };
    let job = store
        .submit_job(&bytes_of("missing"), "tester", None)
        .await
        .unwrap()
        .job;
    std::fs::remove_file(store.pending_dir(&job.job_id).join("source")).unwrap();

    let updated = store.run_job(&job.job_id).await.unwrap();
    assert_eq!(updated.state, JobState::Pending);
    assert_eq!(updated.attempts, 1);
    assert!(updated
        .last_error
        .as_deref()
        .unwrap()
        .contains("stat staged source"));

    // 已经 running 的作业领不到第二次（CAS），不会静默重跑一遍
    store.claim_job(&job.job_id).await.unwrap();
    assert!(!store.claim_job(&job.job_id).await.unwrap());
}

#[tokio::test]
async fn corrupted_staged_source_fails_permanently() {
    let Some(store) = maybe_store("size-mismatch").await else {
        return;
    };
    let job = store
        .submit_job(&bytes_of("size"), "tester", None)
        .await
        .unwrap()
        .job;
    // 暂存字节被动过（长度与作业记录不符）——重试也没用，直接终态
    std::fs::write(store.pending_dir(&job.job_id).join("source"), b"shorter").unwrap();
    let updated = store.run_job(&job.job_id).await.unwrap();
    assert_eq!(updated.state, JobState::Failed, "{:?}", updated.last_error);
    assert!(updated
        .last_error
        .as_deref()
        .unwrap()
        .contains("staged source is 7 bytes"));
}

// ---------------------------------------------------------------------------
// 出站回调
// ---------------------------------------------------------------------------
