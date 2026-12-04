//! E3：转码作业队列与出站回调。
//!
//! 这些用例**不跑 ffmpeg**（除最后一条走 HTTP 提交的路径）：作业的状态机、
//! 退避、幂等、领取 CAS、回调重试全是库层逻辑，用假字节就能验收。
//! 真转码的端到端在 `jobs_pipeline.rs`（`-- --ignored`，需要 ffmpeg）。
//!
//! 每个用例一个**独立的 store**（独立根目录 = 独立 `video.db`）：HTTP 提交路径会
//! 给那个根目录起后台 worker，别的用例不能被它改状态。

// 根文件位于 tests/jobs_queue/main.rs；由 crates/video/tests/jobs_queue.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

#[path = "../support/mod.rs"]
mod support;

use axum::body::Body;

use axum::http::{header, Request, StatusCode};

use std::net::TcpListener;

use support::spawn_sink;

use tower::ServiceExt as _;

use wxlike_video::{
    backoff_ms, deliver_callback, deliver_callback_signed_to, routes, CallbackBody, CallbackState,
    Delivery, Ingested, JobFailure, JobState, Rendition, VideoState, VideoStore, BASE_DELAY_MS,
    MAX_DELAY_MS, MAX_JOB_ATTEMPTS, STALE_RUNNING_MS,
};

fn store(tag: &str) -> VideoStore {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-video-jobs-{tag}-{}-{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    ));
    // 回调用例打本机 sink：白名单 + 显式允许私网（issue #8）
    VideoStore::new(dir).with_policy(
        // 本地信任的认证器：这些用例测的是队列语义，不是准入（准入在 video_access.rs）
        wxlike_video::VideoPolicy::trusted_local("tester").with_callbacks(
            wxlike_video::CallbackPolicy::allow_hosts(["127.0.0.1".to_string()])
                .allow_private(true),
        ),
    )
}

fn bytes_of(tag: &str) -> Vec<u8> {
    format!("fake video payload {tag}").into_bytes()
}

fn ingested(job_id: &str) -> Ingested {
    Ingested {
        video_id: job_id.to_string(),
        playlist_url: format!("/api/video/{job_id}/playlist.m3u8"),
        play_url: format!("/api/video/{job_id}/play.mp4"),
        thumb_url: format!("/api/video/{job_id}/thumb.png"),
        duration_ms: 3_000,
        width: 640,
        height: 360,
        renditions: vec![Rendition {
            height: 360,
            width: 640,
            bandwidth_bps: 900_000,
            playlist: "360/playlist.m3u8".into(),
        }],
    }
}

fn now() -> i64 {
    wxlike_core::types::now_ms() as i64
}

// ---------------------------------------------------------------------------
// 退避与状态机
// ---------------------------------------------------------------------------

fn body_of(job_id: &str) -> CallbackBody {
    CallbackBody {
        job_id: job_id.to_string(),
        state: JobState::Succeeded,
        result: Some(ingested(job_id)),
        attempts: 1,
        updated_at: now(),
    }
}

async fn multipart_job(
    app: &axum::Router,
    payload: &[u8],
    callback_url: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let boundary = "wxlike-jobs-test";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"bytes\"; filename=\"v.mp4\"\r\nContent-Type: video/mp4\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(payload);
    if let Some(url) = callback_url {
        body.extend_from_slice(
            format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"callback_url\"\r\n\r\n{url}").as_bytes(),
        );
    }
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/video/jobs")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let bytes = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

mod callbacks;
mod http_routes_worker;
mod queue_scheduling;
mod staged_source_failures;
