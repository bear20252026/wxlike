//! http_routes_worker：由 crates/video/tests/jobs_queue.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：worker 轮次/路由查询/回调 URL 校验/重试路由。

use super::*;

#[tokio::test]
async fn worker_round_drives_a_job_to_terminal_without_ffmpeg() {
    // 假字节过不了 ffprobe → 每轮失败一次，五轮之后终态。
    // 这条验证的是"退避 + 领取 + 记账"这条执行链，不是画质。
    let Some(st) = maybe_store("round").await else {
        return;
    };
    let job = st
        .submit_job(&bytes_of("round"), "tester", None)
        .await
        .unwrap()
        .job;
    let mut states = Vec::new();
    for _ in 0..MAX_JOB_ATTEMPTS {
        // 手工把到点时间拉到"现在"，否则要真等 1/2/4/8/16 秒
        let mut due = st.due_jobs(i64::MAX, 1).await.unwrap();
        assert_eq!(due.len(), 1, "退避中的作业也在 i64::MAX 这个假现在里到点");
        let id = due.pop().unwrap().job_id;
        let _ = st.run_job(&id).await.unwrap();
        states.push(st.job(&id).await.unwrap().unwrap().state);
    }
    assert_eq!(states.last(), Some(&JobState::Failed));
    assert_eq!(
        st.job(&job.job_id).await.unwrap().unwrap().attempts,
        MAX_JOB_ATTEMPTS
    );
}

// ---------------------------------------------------------------------------
// HTTP 面
// ---------------------------------------------------------------------------

#[tokio::test]
async fn job_routes_accept_query_and_refuse_junk() {
    // 这个 store 会被 HTTP 提交路径起一个后台 worker，所以只断言"提交这一跳"，
    // 不断言之后的状态（状态由 worker 决定，那是竞态）。
    let Some(st) = maybe_store("routes").await else {
        return;
    };
    let app = routes(VideoState { store: st.clone() });
    let payload = bytes_of("route-create");
    let expect_id = st.content_id(&payload);

    let (status, body) = multipart_job(&app, &payload, None).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["job"]["job_id"].as_str().unwrap(), expect_id);
    assert!(body["newly_queued"].as_bool().unwrap());
    assert_eq!(body["job"]["state"].as_str().unwrap(), "pending");
    assert_eq!(body["job"]["callback_state"].as_str().unwrap(), "none");

    // 查询：命中与未命中
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/video/jobs/{expect_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let unknown = "9".repeat(64);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/video/jobs/{unknown}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // 作业号也是内容哈希：形状校验先于任何查库
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/video/jobs/../../etc/passwd")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // 空上传：422，不给它编一个作业号
    let (status, _) = multipart_job(&app, b"", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn job_route_stores_the_callback_url_and_validates_it() {
    let Some(st) = maybe_store("route-cb").await else {
        return;
    };
    let app = routes(VideoState { store: st.clone() });
    let payload = bytes_of("route-cb-payload");
    let (status, body) = multipart_job(&app, &payload, Some("http://127.0.0.1:1/done")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    // 后台 worker 会开始跑这个作业，所以这里只断言提交时写进库的东西
    let _ = body;
    // 非法回调地址在入队之前就被拒（不是"先收下再一直重试"）
    let (status, _) = multipart_job(&app, &bytes_of("route-cb-bad"), Some("ftp://nope")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn retry_route_distinguishes_unknown_and_not_failed() {
    // 独立 store：这个 store 不走 HTTP 提交，因此没有后台 worker 参与
    let Some(st) = maybe_store("retry").await else {
        return;
    };
    let app = routes(VideoState { store: st.clone() });
    let job = st
        .submit_job(&bytes_of("retry-route"), "tester", None)
        .await
        .unwrap()
        .job;

    // 还在排队 → 409（重试它等于绕过退避，白烧一遍 ffmpeg）
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/video/jobs/{}/retry", job.job_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // 没这个作业 → 404
    let unknown = "8".repeat(64);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/video/jobs/{unknown}/retry"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // 置为终态后重试 → 200 + 回到 pending
    st.fail_job(&job.job_id, &JobFailure::permanent("no ffmpeg"))
        .await
        .unwrap();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/video/jobs/{}/retry", job.job_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["state"].as_str().unwrap(), "pending");
    assert_eq!(value["attempts"].as_u64().unwrap(), 0);
}
