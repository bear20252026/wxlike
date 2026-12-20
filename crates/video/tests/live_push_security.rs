//! HIGH-1 回归：直播推流必须**先鉴权、再读体**（issue #654）。
//!
//! 旧实现 `push_segment(body: Bytes)` 在进入 handler 前就把整个请求体缓冲进内存，
//! 未认证请求也能先灌到全局 500 MiB 上限（流式 DoS：带宽/内存/磁盘三份资源任取）。
//! 本文件钉住三件事：
//! 1. 未认证的超大 body 早 401（鉴权在读取之前），且不创建目录、不落盘；
//! 2. 合法签名的小分片仍 201 并落盘（重构没有打断正常推流路径）；
//! 3. 已认证但超过单分片上限 → 413，且不落盘、不进窗口。
//!
//! 与 `live_hls.rs` 一样独占进程内的 `WXLIKE_LIVE_INGEST_SECRET` 与
//! `WXLIKE_LIVE_SEGMENT_MAX_BYTES` 环境变量（集成测试二进制之间进程隔离，
//! 但本文件内多测试会并行踩同一进程环境），所以这里只有一个串行 `#[tokio::test]`。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt as _;
use wxlike_video::{
    ingest_token, routes, VideoState, VideoStore, LIVE_SECRET_ENV, LIVE_SEGMENT_MAX_BYTES_ENV,
    LIVE_SEGMENT_MS_HEADER, LIVE_STREAM_KEY_HEADER, LIVE_TOKEN_HEADER,
};

/// 公开频道 id（路由路径段/目录）；私有推流密钥另走请求头。
const CHANNEL: &str = "a1b2c3d4e5f6a1b2c3d4e5f6";
const STREAM_KEY: &str = "b2c3d4e5f6a1b2c3d4e5f6a1";
const SECRET: &str = "unit-test-live-push-secret";
/// 把单分片上限压到很小，测试里用 KB 级 body 就能触发 413，不必真的分配 64 MiB。
const SEGMENT_LIMIT: usize = 4096;

async fn push(
    app: &axum::Router,
    path: &str,
    body: Vec<u8>,
    stream_key: Option<&str>,
    token: Option<&str>,
    duration_ms: Option<&str>,
) -> (StatusCode, String) {
    let mut builder = Request::builder().method("PUT").uri(path);
    if let Some(key) = stream_key {
        builder = builder.header(LIVE_STREAM_KEY_HEADER, key);
    }
    if let Some(value) = token {
        builder = builder.header(LIVE_TOKEN_HEADER, value);
    }
    if let Some(value) = duration_ms {
        builder = builder.header(LIVE_SEGMENT_MS_HEADER, value);
    }
    let res = app
        .clone()
        .oneshot(builder.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn fresh_token(channel: &str, key: &str) -> String {
    let exp = wxlike_core::types::now_ms() + 60_000;
    ingest_token(SECRET, channel, key, exp)
}

#[tokio::test]
async fn push_segment_authorizes_before_reading_body_and_enforces_limit() {
    std::env::set_var(LIVE_SECRET_ENV, SECRET);
    std::env::set_var(LIVE_SEGMENT_MAX_BYTES_ENV, SEGMENT_LIMIT.to_string());

    let dir = std::env::temp_dir().join(format!(
        "wxlike-video-live-push-sec-{}-{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    ));
    let store = VideoStore::new(dir.clone());
    let app = routes(VideoState {
        store: store.clone(),
    });
    let uri = format!("/live/{CHANNEL}/segment/seg_000.ts");
    let segment_path = store.live_dir(CHANNEL).join("seg_000.ts");

    // 1) 未认证 + 超大 body（> 单分片上限）：必须先在鉴权阶段 401，
    //    而不是先把 body 读到上限再回 413。这是"鉴权前移"的行为代理断言。
    let big = vec![0u8; SEGMENT_LIMIT + 4096];
    let (status, body) = push(&app, &uri, big, None, None, Some("4000")).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "未认证请求必须在鉴权阶段被拒（不能先读体到 413），got: {body}"
    );
    assert!(
        !store.live_dir(CHANNEL).exists(),
        "未认证请求不得创建直播目录/窗口"
    );
    assert!(!segment_path.exists(), "未认证请求不得落盘分片");

    // 1b) 带了合法 token 但缺私有 stream_key 头：同样 401（无法确定 HMAC 针对哪把 key）。
    let (status, _) = push(
        &app,
        &uri,
        b"x".to_vec(),
        None,
        Some(&fresh_token(CHANNEL, STREAM_KEY)),
        Some("4000"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "缺 stream_key 头必须 401");

    // 2) 合法签名 + 小 body：201 且内容落盘（鉴权前移 + 限长读取没有打断正常推流）。
    let payload = b"ts-payload".to_vec();
    let (status, body) = push(
        &app,
        &uri,
        payload.clone(),
        Some(STREAM_KEY),
        Some(&fresh_token(CHANNEL, STREAM_KEY)),
        Some("4000"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "合法推流应成功，got: {body}");
    assert!(segment_path.exists(), "合法分片必须落盘");
    assert_eq!(std::fs::read(&segment_path).unwrap(), payload);

    // 3) 已认证但 body 超过上限：413，且拒绝落盘、不进窗口（限长在鉴权之后生效）。
    let uri2 = format!("/live/{CHANNEL}/segment/seg_001.ts");
    let segment_path2 = store.live_dir(CHANNEL).join("seg_001.ts");
    let too_big = vec![0u8; SEGMENT_LIMIT + 1];
    let (status, body) = push(
        &app,
        &uri2,
        too_big,
        Some(STREAM_KEY),
        Some(&fresh_token(CHANNEL, STREAM_KEY)),
        Some("4000"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::PAYLOAD_TOO_LARGE,
        "超过单分片上限必须 413，got: {body}"
    );
    assert!(body.contains("exceeds"), "413 错误应说明超限，got: {body}");
    assert!(!segment_path2.exists(), "超限分片不得落盘");
    let window = store
        .live_window(CHANNEL)
        .unwrap()
        .expect("seg_000 成功后应已建窗");
    assert!(
        !window.segments.iter().any(|s| s.name == "seg_001.ts"),
        "超限分片不得进入滚动窗口"
    );

    // 清理进程级环境变量与临时目录，避免污染同进程后续测试（本文件仅一个测试，稳妥起见）。
    std::env::remove_var(LIVE_SEGMENT_MAX_BYTES_ENV);
    std::env::remove_var(LIVE_SECRET_ENV);
    std::fs::remove_dir_all(&dir).ok();
}
