//! callbacks：由 crates/video/tests/jobs_queue.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：回调状态机/预终态/手动重排/固定地址/状态分类。

use super::*;

#[tokio::test]
async fn callback_state_transitions() {
    let Some(store) = maybe_store("callback").await else {
        return;
    };
    let job = store
        .submit_job(&bytes_of("cb"), "tester", Some("http://127.0.0.1:1/cb"))
        .await
        .unwrap()
        .job;
    assert_eq!(job.callback_state, CallbackState::Pending);
    assert_eq!(job.callback_url.as_deref(), Some("http://127.0.0.1:1/cb"));
    // 转码成功才武装回调
    store
        .succeed_job(&job.job_id, &ingested(&job.job_id))
        .await
        .unwrap();

    // 限流：不烧次数，只推后时间
    let before = store.job(&job.job_id).await.unwrap().unwrap();
    store
        .record_callback(&job.job_id, &Delivery::Throttled)
        .await
        .unwrap();
    let after = store.job(&job.job_id).await.unwrap().unwrap();
    assert_eq!(after.callback_state, CallbackState::Pending);
    assert_eq!(after.callback_attempts, before.callback_attempts);
    assert!(after.callback_next_retry_at > now());

    // 可重试：烧次数，5 次后终态
    for attempt in 1..=MAX_JOB_ATTEMPTS {
        store
            .record_callback(
                &job.job_id,
                &Delivery::Retryable("callback returned 500".to_string()),
            )
            .await
            .unwrap();
        let row = store.job(&job.job_id).await.unwrap().unwrap();
        assert_eq!(row.callback_attempts, attempt);
        let expected = if attempt >= MAX_JOB_ATTEMPTS {
            CallbackState::Failed
        } else {
            CallbackState::Pending
        };
        assert_eq!(row.callback_state, expected, "第 {attempt} 次");
    }

    // 4xx：对端明确拒绝，一次就停
    let other = store
        .submit_job(&bytes_of("cb2"), "tester", Some("http://127.0.0.1:1/cb"))
        .await
        .unwrap()
        .job;
    store
        .succeed_job(&other.job_id, &ingested(&other.job_id))
        .await
        .unwrap();
    store
        .record_callback(
            &other.job_id,
            &Delivery::Permanent("callback rejected with 403".to_string()),
        )
        .await
        .unwrap();
    let row = store.job(&other.job_id).await.unwrap().unwrap();
    assert_eq!(row.callback_state, CallbackState::Failed);
    assert_eq!(row.callback_attempts, 0);
    assert!(row
        .callback_error
        .as_deref()
        .unwrap()
        .contains("rejected with 403"));

    // 到点筛选：两个都进终态了 → 一条都不该再发
    let due = store.due_callbacks(now() + 10_000_000, 8).await.unwrap();
    assert!(
        due.iter().all(|j| j.job_id != job.job_id),
        "回调次数用尽后不能再发"
    );
    assert!(
        due.iter().all(|j| j.job_id != other.job_id),
        "4xx 拒绝后不能再发"
    );

    // 第三个作业：刚成功、没重试过 → 立刻到点
    let fresh = store
        .submit_job(&bytes_of("cb3"), "tester", Some("http://127.0.0.1:1/cb"))
        .await
        .unwrap()
        .job;
    store
        .succeed_job(&fresh.job_id, &ingested(&fresh.job_id))
        .await
        .unwrap();
    let due = store.due_callbacks(now(), 8).await.unwrap();
    assert!(due.iter().any(|j| j.job_id == fresh.job_id));
    assert_eq!(due[0].callback_state, CallbackState::Pending);
}

#[tokio::test]
async fn retryable_failure_does_not_fire_a_preterminal_callback() {
    let Some(store) = maybe_store("preterminal-callback").await else {
        return;
    };
    let job = store
        .submit_job(
            &bytes_of("preterminal"),
            "tester",
            Some("http://127.0.0.1:1/cb"),
        )
        .await
        .unwrap()
        .job;
    assert_eq!(job.callback_state, CallbackState::Pending);

    // 可重试失败：作业回到 pending 等下一轮，不是终态
    let retrying = store
        .fail_job(
            &job.job_id,
            &JobFailure::retryable("ffmpeg crashed".to_string()),
        )
        .await
        .unwrap();
    assert_eq!(retrying.state, JobState::Pending);
    let due = store.due_callbacks(now() + 10_000_000, 8).await.unwrap();
    assert!(
        due.iter().all(|j| j.job_id != job.job_id),
        "重试中的作业不能发终态回调"
    );

    // 永久失败才是终态，回调这时才该 due
    let failed = store
        .fail_job(
            &job.job_id,
            &JobFailure::permanent("unsupported codec".to_string()),
        )
        .await
        .unwrap();
    assert_eq!(failed.state, JobState::Failed);
    let due = store.due_callbacks(now() + 10_000_000, 8).await.unwrap();
    assert!(due.iter().any(|j| j.job_id == job.job_id));
}

#[tokio::test]
async fn manual_requeue_rearms_the_callback() {
    let Some(store) = maybe_store("rearm").await else {
        return;
    };
    let job = store
        .submit_job(&bytes_of("rearm"), "tester", Some("http://127.0.0.1:1/cb"))
        .await
        .unwrap()
        .job;
    store
        .succeed_job(&job.job_id, &ingested(&job.job_id))
        .await
        .unwrap();
    store
        .record_callback(
            &job.job_id,
            &Delivery::Permanent("callback rejected with 500".to_string()),
        )
        .await
        .unwrap();
    // 回调终态但作业成功 → requeue 只认 failed 作业，这里应当拒绝（作业本身是好的）
    assert!(store.requeue_job(&job.job_id).await.unwrap().is_none());
    let row = store.job(&job.job_id).await.unwrap().unwrap();
    assert_eq!(row.state, JobState::Succeeded, "回调坏不影响'可播'这件事");
}

#[tokio::test]
async fn callback_connector_uses_only_the_pinned_address() {
    let (url, _) = spawn_sink(204, "No Content");
    // sink 的真实地址是 127.0.0.1:<port>；请求里的 host 故意用不可解析的
    // 名字，只有 PinnedResolver 返回预解析 IP 才可能成功。
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.split('/').next())
        .expect("sink url");
    let pinned_url = format!("http://pinned.invalid:{port}/cb");
    let delivery = deliver_callback_signed_to(
        &pinned_url,
        &body_of(&"p".repeat(64)),
        None,
        &[std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)],
    )
    .await;
    assert_eq!(
        delivery,
        Delivery::Delivered,
        "必须直连 pinned IP，不能再查 DNS"
    );
}

#[tokio::test]
async fn deliver_callback_classifies_by_status_code() {
    let job_id = "a".repeat(64);

    let (url, sink) = spawn_sink(204, "No Content");
    assert_eq!(
        deliver_callback(&url, &body_of(&job_id)).await,
        Delivery::Delivered
    );
    let logged = sink.lock().unwrap().join("\n");
    assert!(logged.starts_with("POST /cb"), "{logged}");
    assert!(
        logged
            .to_lowercase()
            .contains("content-type: application/json"),
        "{logged}"
    );
    assert!(
        logged.contains(&format!("\"job_id\":\"{job_id}\"")),
        "{logged}"
    );
    assert!(logged.contains("\"state\":\"succeeded\""), "{logged}");
    assert!(logged.contains("\"playlist_url\""), "结果要一起送过去");

    let (url, _) = spawn_sink(429, "Too Many Requests");
    assert_eq!(
        deliver_callback(&url, &body_of(&job_id)).await,
        Delivery::Throttled,
        "限流不能算失败次数"
    );

    let (url, _) = spawn_sink(500, "Internal Server Error");
    assert!(matches!(
        deliver_callback(&url, &body_of(&job_id)).await,
        Delivery::Retryable(_)
    ));

    let (url, _) = spawn_sink(403, "Forbidden");
    assert!(matches!(
        deliver_callback(&url, &body_of(&job_id)).await,
        Delivery::Permanent(_)
    ));

    let (url, _) = spawn_sink(302, "Found");
    assert!(matches!(
        deliver_callback(&url, &body_of(&job_id)).await,
        Delivery::Permanent(_)
    ));

    // 对端根本连不上：传输错误 = 可重试，不是"永久失败"
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        drop(l);
        format!("http://{a}/cb")
    };
    assert!(matches!(
        deliver_callback(&dead, &body_of(&job_id)).await,
        Delivery::Retryable(_)
    ));

    // 不是 URL 的东西：不发，直接判永久失败（配置错误重试一万次也没用）
    assert!(matches!(
        deliver_callback("not-a-url", &body_of(&job_id)).await,
        Delivery::Permanent(_)
    ));
}
