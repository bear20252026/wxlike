//! #684 Stage 3B-3c：视频域原生 PostgreSQL 仓储集成测试。
//!
//! 仅当 `WXLIKE_TEST_PG_URL` 指向已应用 M034（`schema/proposals/G10/0001_video_pg.sql`）
//! 的真实 PostgreSQL 时执行；未设置时每个测试开头 early-return（与
//! `crates/message/tests/postgres_*.rs` 同一约定，**不使用 `#[ignore]`**）。
//! 由 `ci/jobs/build/pg_platform_tests.sh` 的 `PG-VIDEO-TESTS` 段按 `postgres_` 前缀自动发现。
//!
//! 覆盖：
//! 1. `video_jobs` 状态机（入队→认领→失败退避→终态→人工重试→成功）与并发认领无重复；
//! 2. `watch_events` 写入幂等、聚合统计与按人名册；
//! 3. `video_owners` 归属校验、个人字节配额与作业归属不泄露存在性。
//!
//! 每次运行用纳秒 tag 隔离，结束按前缀清理，可在持久 CI 库上重复运行。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_video::pg::{PgVideo, WatchEventInput};
use wxlike_video::{Ingested, JobFailure, JobState, VideoStore, WatchEvent};

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn unique_tag() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("pgvideo-{}-{nanos}", std::process::id())
}

async fn connect() -> Option<(PgVideo, String)> {
    let url = pg_url()?;
    let tag = unique_tag();
    let pg = PgVideo::connect(&url)
        .await
        .expect("connect to real PostgreSQL via WXLIKE_TEST_PG_URL");
    cleanup(pg.pool(), &tag).await;
    Some((pg, tag))
}

async fn cleanup(pool: &sqlx::PgPool, tag: &str) {
    let like = format!("{tag}-%");
    for sql in [
        "DELETE FROM watch_events WHERE video_id LIKE $1",
        "DELETE FROM video_jobs WHERE job_id LIKE $1 OR owner LIKE $1",
        "DELETE FROM video_owners WHERE video_id LIKE $1 OR owner LIKE $1",
    ] {
        let _ = sqlx::query(sql).bind(like.as_str()).execute(pool).await;
    }
}

fn minimal_ingested(job_id: &str) -> Ingested {
    Ingested {
        video_id: job_id.to_string(),
        playlist_url: format!("/api/video/{job_id}/playlist.m3u8"),
        play_url: format!("/api/video/{job_id}/play.mp4"),
        thumb_url: format!("/api/video/{job_id}/thumb.png"),
        duration_ms: 1_000,
        width: 360,
        height: 640,
        renditions: Vec::new(),
    }
}

/// 作业状态机 + 8 路并发认领：同一条作业只能被一个 worker 领到（SKIP LOCKED）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_job_state_machine_and_concurrent_claim_no_duplicate() {
    let Some((pg, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 video PG 作业测试");
        return;
    };
    let now = 1_700_000_000_000_i64;
    let owner = format!("{tag}-owner");
    let job_count = 12usize;

    // 1) 入队 12 条到点作业（job_id == video_id，内容哈希幂等）。
    for i in 0..job_count {
        let job_id = format!("{tag}-job-{i}");
        let inserted = pg
            .enqueue_job(&job_id, &owner, 1_000 + i as u64, "none", None, now)
            .await
            .expect("enqueue job");
        assert!(inserted, "首次入队应返回 inserted=true: {job_id}");
        // 重复提交同 job_id 不产生第二行。
        let again = pg
            .enqueue_job(&job_id, &owner, 1_000 + i as u64, "none", None, now)
            .await
            .expect("idempotent re-enqueue");
        assert!(!again, "重复入队应被 ON CONFLICT 吞掉: {job_id}");
    }

    // 2) 8 个 worker 并发认领，收集 job_id；不得重复、不得遗漏。
    let claimed = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let pg = pg.clone();
        let claimed = claimed.clone();
        tasks.push(tokio::spawn(async move {
            loop {
                match pg.claim_due_job(now).await {
                    Ok(Some(job)) => {
                        claimed.lock().await.push(job.job_id);
                    }
                    Ok(None) => break,
                    Err(err) => panic!("claim_due_job failed: {err}"),
                }
            }
        }));
    }
    for task in tasks {
        task.await.expect("claim worker task");
    }
    let mut claimed_ids = claimed.lock().await.clone();
    claimed_ids.sort();
    claimed_ids.dedup();
    assert_eq!(claimed_ids.len(), job_count, "12 条作业应被恰好认领一次");
    assert_eq!(claimed_ids.len(), job_count);

    // 3) 认领后状态为 running、attempts 不被认领动作自增（尝试次数在失败时累加）。
    let first_id = claimed_ids[0].clone();
    let job = pg
        .get_job(&first_id)
        .await
        .expect("get job")
        .expect("job exists");
    assert_eq!(job.state, JobState::Running);
    assert_eq!(job.attempts, 0);

    // 4) 失败退避：可重试失败 → pending 且 next_retry_at 推后、attempts+1。
    let failed = pg
        .record_job_failure(&first_id, "transcode boom", true, false, now)
        .await
        .expect("record retryable failure");
    assert_eq!(failed.state, JobState::Pending);
    assert_eq!(failed.attempts, 1);
    assert!(failed.next_retry_at > now, "退避后下次时间应在未来");

    // 到点后可再次认领。
    let later = now + 100_000;
    let reclaimed = pg
        .claim_due_job(later)
        .await
        .expect("reclaim due job")
        .expect("job due after backoff");
    assert_eq!(reclaimed.job_id, first_id);

    // 不可重试失败 → 终态 failed。
    let terminal = pg
        .record_job_failure(&first_id, "permanent", false, false, later)
        .await
        .expect("record terminal failure");
    assert_eq!(terminal.state, JobState::Failed);
    assert_eq!(terminal.attempts, 2);

    // 5) 人工重试：仅 failed 可重置回 pending、attempts 清零。
    let requeued = pg
        .requeue_job(&first_id, later + 1)
        .await
        .expect("requeue")
        .expect("failed job requeued");
    assert_eq!(requeued.state, JobState::Pending);
    assert_eq!(requeued.attempts, 0);
    assert!(
        pg.requeue_job(&first_id, later + 2)
            .await
            .expect("second requeue")
            .is_none(),
        "非 failed 状态不可重复人工重试"
    );

    // 6) 认领并成功：succeeded、结果 JSON 落库、无回调 URL → not_configured。
    let claimed = pg
        .claim_due_job(later + 3)
        .await
        .expect("claim for success")
        .expect("job claimable");
    assert_eq!(claimed.job_id, first_id);
    let succeeded = pg
        .succeed_job(&first_id, &minimal_ingested(&first_id), later + 4)
        .await
        .expect("succeed job");
    assert_eq!(succeeded.state, JobState::Succeeded);
    assert_eq!(
        succeeded.result.as_ref().map(|r| r.video_id.as_str()),
        Some(first_id.as_str())
    );
    assert_eq!(
        succeeded.callback_state,
        wxlike_video::CallbackState::NotConfigured
    );

    // 7) 回调状态机：带 URL 的作业成功后武装 pending，投递成功 → delivered。
    let cb_id = format!("{tag}-cb");
    let cb_url = "https://callback.example.invalid/video";
    pg.enqueue_job(&cb_id, &owner, 99, "pending", Some(cb_url), now)
        .await
        .expect("enqueue callback job");
    pg.claim_job_by_id(&cb_id, now).await.expect("claim cb");
    pg.succeed_job(&cb_id, &minimal_ingested(&cb_id), now + 1)
        .await
        .expect("succeed cb job");
    let due = pg.due_callbacks(now + 2, 10).await.expect("due callbacks");
    assert!(
        due.iter().any(|j| j.job_id == cb_id),
        "成功且带 URL 的作业应进入待发回调"
    );
    pg.record_callback(&cb_id, &wxlike_video::Delivery::Delivered, now + 3)
        .await
        .expect("record delivered callback");
    let after = pg.get_job(&cb_id).await.expect("get cb").expect("cb job");
    assert_eq!(after.callback_state, wxlike_video::CallbackState::Delivered);
    let due_after = pg
        .due_callbacks(now + 4, 10)
        .await
        .expect("due callbacks after");
    assert!(
        !due_after.iter().any(|j| j.job_id == cb_id),
        "已送达回调不应再被扫描"
    );

    cleanup(pg.pool(), &tag).await;
}

/// watch_events 写入幂等、聚合统计与按人名册。
#[tokio::test]
async fn postgres_watch_stats_idempotent_and_viewers() {
    let Some((pg, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 video PG 统计测试");
        return;
    };
    let now = 1_700_000_000_000_i64;
    let video_id = format!("{tag}-watch");

    let id1 = pg
        .insert_watch_event(WatchEventInput {
            video_id: &video_id,
            viewer: "alice",
            session_id: "s1",
            watched_ms: 1_000,
            position_ms: 500,
            completed: false,
            event_id: Some("e1"),
            now_ms: now,
        })
        .await
        .expect("insert e1");
    let id2 = pg
        .insert_watch_event(WatchEventInput {
            video_id: &video_id,
            viewer: "alice",
            session_id: "s1",
            watched_ms: 2_000,
            position_ms: 1_500,
            completed: true,
            event_id: Some("e2"),
            now_ms: now + 1,
        })
        .await
        .expect("insert e2");
    let _id3 = pg
        .insert_watch_event(WatchEventInput {
            video_id: &video_id,
            viewer: "bob",
            session_id: "s2",
            watched_ms: 3_000,
            position_ms: 3_000,
            completed: true,
            event_id: None,
            now_ms: now + 2,
        })
        .await
        .expect("insert e3");

    // 重复 e1（同幂等键）回执原行 id，不新增事件。
    let id1_again = pg
        .insert_watch_event(WatchEventInput {
            video_id: &video_id,
            viewer: "alice",
            session_id: "s1",
            watched_ms: 1_000,
            position_ms: 500,
            completed: false,
            event_id: Some("e1"),
            now_ms: now + 3,
        })
        .await
        .expect("idempotent e1 replay");
    assert_eq!(id1, id1_again, "幂等键命中应回执原事件 id");
    assert_ne!(id1, id2);

    let stats = pg.watch_stats(&video_id).await.expect("watch stats");
    assert_eq!(stats.events, 3, "重复幂等上报不得重复计数");
    assert_eq!(stats.unique_viewers, 2);
    assert_eq!(stats.total_watched_ms, 6_000);
    assert_eq!(stats.first_seen_ms, Some(now));
    assert_eq!(stats.last_seen_ms, Some(now + 2));

    let viewers = pg.watch_viewers(&video_id, 50).await.expect("viewers");
    assert_eq!(viewers.len(), 2);
    let alice = viewers
        .iter()
        .find(|v| v.viewer == "alice")
        .expect("alice row");
    assert_eq!(alice.events, 2);
    assert_eq!(alice.sessions, 1);
    assert_eq!(alice.watched_ms, 3_000);
    assert_eq!(alice.max_position_ms, 1_500);
    assert!(alice.completed);
    let bob = viewers.iter().find(|v| v.viewer == "bob").expect("bob row");
    assert_eq!(bob.events, 1);
    assert_eq!(bob.sessions, 1);
    assert_eq!(bob.watched_ms, 3_000);
    assert!(bob.completed);

    assert_eq!(pg.count_watch_events(&video_id).await.expect("count"), 3);

    // 保留期清理：删除早于 now+1 的事件（e1/e2 在 now/now+1，e3 在 now+2 保留）。
    let deleted = pg.prune_watch_events(now + 2).await.expect("prune");
    assert_eq!(deleted, 2, "应删除 created_at < now+2 的两条");
    assert_eq!(
        pg.count_watch_events(&video_id)
            .await
            .expect("count after prune"),
        1
    );

    cleanup(pg.pool(), &tag).await;
}

/// video_owners 归属校验、个人字节配额与作业归属不泄露存在性。
#[tokio::test]
async fn postgres_owners_permissions_and_quota() {
    let Some((pg, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 video PG 归属测试");
        return;
    };
    let now = 1_700_000_000_000_i64;
    let video_id = format!("{tag}-own");
    let owner = format!("{tag}-owner");
    let other = format!("{tag}-other");
    let job_id = format!("{tag}-job");

    pg.set_owner(&video_id, &owner, 1_234, now)
        .await
        .expect("set owner");
    // 同一人重复登记同一份字节：ON CONFLICT DO NOTHING，不重复累加。
    pg.set_owner(&video_id, &owner, 1_234, now + 1)
        .await
        .expect("set owner replay");

    assert!(pg.owns_video(&video_id, &owner).await.expect("owns owner"));
    assert!(!pg
        .owns_video(&video_id, &other)
        .await
        .expect("not owns other"));
    assert!(!pg
        .owns_video(&format!("{tag}-missing"), &owner)
        .await
        .expect("missing video"));
    assert_eq!(
        pg.user_upload_bytes(&owner).await.expect("upload bytes"),
        1_234
    );
    assert_eq!(pg.user_upload_bytes(&other).await.expect("other bytes"), 0);

    // 作业归属 + 配额原语。
    pg.enqueue_job(&job_id, &owner, 5_000, "none", None, now)
        .await
        .expect("enqueue");
    let (jobs, bytes) = pg.user_usage(&owner).await.expect("user usage");
    assert_eq!(jobs, 1);
    assert_eq!(bytes, 5_000);
    assert!(pg.total_pending_bytes().await.expect("total pending") >= 5_000);

    assert!(pg.job_owned_by(&job_id, &owner).await.expect("job owner"));
    assert!(!pg.job_owned_by(&job_id, &other).await.expect("job other"));
    assert!(!pg
        .job_owned_by("no-such-job", &owner)
        .await
        .expect("missing job"));

    // 非 owner 不能认领/操作他人作业（仓储层归属校验原语；HTTP 层另做鉴权）。
    assert!(!pg
        .job_owned_by(&job_id, &other)
        .await
        .expect("other cannot own"));

    cleanup(pg.pool(), &tag).await;
}

/// 经 `VideoStore` 的 async 分支包装走真实 PG：请求面（watch 记录/统计/名册、
/// owner/quota、job 提交/查询/归属）与 worker 状态机（认领/成功/失败/重试/回调）
/// 在 `store.pg()=Some` 时必须落到 `PgVideo`，而不是回退同步 SQLite。
///
/// 这是 #684 3B-3c 第二轮的关键回归：第一轮只注入了 `with_pg`，请求/worker 仍走
/// 同步 store；本测试直接调用 handler/worker 会用到的同一批 `*_async` 方法。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn postgres_store_async_branches_wire_request_and_worker_paths() {
    let Some((pg, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 video store async 分支测试");
        return;
    };
    let root = std::env::temp_dir().join(format!("pgvideo-store-{tag}"));
    std::fs::create_dir_all(&root).expect("create temp video root");
    let store = VideoStore::new(root.clone()).with_pg(pg.clone());

    // ── watch 记录 / 统计 / 名册（请求面 stats handler 路径）─────────────────
    let video_id = format!("{tag}-store-watch");
    let video_dir = root.join(&video_id);
    std::fs::create_dir_all(&video_dir).expect("create video dir");
    // `record_watch_async` 先校验对象存在（meta.json 落本地对象目录）。
    std::fs::write(video_dir.join("meta.json"), "{}").expect("write meta");
    let event = WatchEvent {
        viewer: "alice".to_string(),
        session_id: "sess-1".to_string(),
        watched_ms: 1_000,
        position_ms: 100,
        completed: false,
        event_id: "evt-1".to_string(),
    };
    let recorded = store
        .record_watch_async(&video_id, &event)
        .await
        .expect("record watch via async branch");
    // 同一幂等键重放：回执同一行 id，不重复写。
    let replayed = store
        .record_watch_async(&video_id, &event)
        .await
        .expect("replay watch via async branch");
    assert_eq!(recorded.event_id, replayed.event_id);

    let stats = store
        .watch_stats_async(&video_id)
        .await
        .expect("watch stats via async branch");
    assert_eq!(stats.events, 1);
    assert_eq!(stats.unique_viewers, 1);
    assert_eq!(stats.total_watched_ms, 1_000);
    let viewers = store
        .watch_viewers_async(&video_id, 10)
        .await
        .expect("watch viewers via async branch");
    assert_eq!(viewers.len(), 1);
    assert_eq!(viewers[0].viewer, "alice");
    assert_eq!(viewers[0].watched_ms, 1_000);

    // ── owner / quota（上传 handler 路径）────────────────────────────────────
    let owner = format!("{tag}-store-owner");
    store
        .set_owner_async(&video_id, &owner, 1_234)
        .await
        .expect("set owner via async branch");
    assert!(store
        .owns_video_async(&video_id, &owner)
        .await
        .expect("owns via async branch"));
    assert!(!store
        .owns_video_async(&video_id, "stranger")
        .await
        .expect("not owns via async branch"));
    store
        .check_upload_quota_async(&owner, 100)
        .await
        .expect("small upload within quota");
    let over_quota = store
        .check_upload_quota_async(&owner, 2 * 1024 * 1024 * 1024)
        .await;
    assert!(over_quota.is_err(), "超出个人额度必须被 PG 配额闸门拒绝");

    // ── job 提交 / 查询 / 归属（jobs/http handler 路径）────────────────────
    let source1 = root.join(format!("src-{tag}-1.bin"));
    std::fs::write(&source1, b"hello-video-bytes-one").expect("write source 1");
    let submit1 = store
        .submit_job_file_pg(&source1, &owner, None)
        .await
        .expect("submit job via PG async branch");
    assert!(submit1.newly_queued, "首次提交应新入队");
    let job1 = submit1.job.job_id.clone();
    let got = store
        .job_async(&job1)
        .await
        .expect("job lookup")
        .expect("job exists");
    assert_eq!(got.state, JobState::Pending);
    assert!(store
        .job_owned_by_async(&job1, &owner)
        .await
        .expect("job owner"));
    assert!(!store
        .job_owned_by_async(&job1, "stranger")
        .await
        .expect("job not owned by stranger"));

    // ── worker 状态机：认领 → 成功 → 回调记账（run_worker_round 内部包装）─────
    assert!(store.claim_job_async(&job1).await.expect("claim job1"));
    let claimed = store
        .job_async(&job1)
        .await
        .expect("claimed job")
        .expect("job exists");
    assert_eq!(claimed.state, JobState::Running);
    let succeeded = store
        .succeed_job_async(&job1, &minimal_ingested(&job1))
        .await
        .expect("succeed via async branch");
    assert_eq!(succeeded.state, JobState::Succeeded);
    // PG 仓储不删本地文件，成功后由本层清理暂存目录（与 SQLite 一致）。
    assert!(
        !store.pending_dir(&job1).exists(),
        "成功后暂存源目录应被清理"
    );
    store
        .record_callback_async(&job1, &wxlike_video::Delivery::Delivered)
        .await
        .expect("record callback via async branch");
    let after_cb = store
        .job_async(&job1)
        .await
        .expect("job after callback")
        .expect("job exists");
    assert_eq!(
        after_cb.callback_state,
        wxlike_video::CallbackState::Delivered
    );

    // ── 失败 → 终态 → 人工重试 → 再认领成功（fail/requeue 包装）──────────────
    let source2 = root.join(format!("src-{tag}-2.bin"));
    std::fs::write(&source2, b"hello-video-bytes-two-different").expect("write source 2");
    let submit2 = store
        .submit_job_file_pg(&source2, &owner, None)
        .await
        .expect("submit job2 via PG async branch");
    let job2 = submit2.job.job_id.clone();
    assert!(store.claim_job_async(&job2).await.expect("claim job2"));
    let failed = store
        .fail_job_async(&job2, &JobFailure::permanent("transcode boom"))
        .await
        .expect("fail via async branch");
    assert_eq!(failed.state, JobState::Failed);
    let requeued = store
        .requeue_job_async(&job2)
        .await
        .expect("requeue via async branch")
        .expect("failed job requeued");
    assert_eq!(requeued.state, JobState::Pending);
    assert_eq!(requeued.attempts, 0);
    assert!(store.claim_job_async(&job2).await.expect("reclaim job2"));
    let succeeded2 = store
        .succeed_job_async(&job2, &minimal_ingested(&job2))
        .await
        .expect("succeed job2");
    assert_eq!(succeeded2.state, JobState::Succeeded);

    let _ = std::fs::remove_dir_all(&root);
    cleanup(pg.pool(), &tag).await;
}
