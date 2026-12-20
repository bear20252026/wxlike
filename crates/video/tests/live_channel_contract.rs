//! HIGH #4 回归：直播观众播放标识统一为**公开频道 id**。
//!
//! 契约（跨 crate 一致，platform 侧在 `crates/platform/src/domain/live.rs` 单测里
//! 断言同一个 `format!("/live/{channel}/index.m3u8")`）：
//!
//! - 观众面路由 / 落盘目录 / `live_url()` 只用公开 `channel`；
//! - 私有 `stream_key` 只在推流/停播时经 `x-wxlike-stream-key` 请求头传递，
//!   HMAC 载荷为 `channel|stream_key|exp`，同时绑定路径公开 channel 与头里的
//!   stream_key，绝不进观众 URL、清单、分片响应或推流回执；
//! - 推流缺头 / 头与 token 签名 key 不一致 / token 绑定 channel 与路径不符必须 401；
//! - A 频道的合法 (stream_key, token) 推到 B 频道路径必须拒绝且不落盘。
//!
//! 本文件是独立集成测试二进制，进程级 env 不与 `live_hls.rs` 冲突。

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt as _;
use wxlike_video::{
    ingest_token, live_url, routes, VideoState, VideoStore, LIVE_SECRET_ENV,
    LIVE_STREAM_KEY_HEADER, LIVE_TOKEN_HEADER,
};

/// 公开频道 id（观众 URL 路径段、落盘目录名）。
const CHANNEL: &str = "publicchannel0123456789ab";
/// 另一个公开频道 id（跨频道绑定回归的攻击目标）。
const OTHER_CHANNEL: &str = "otherpublicchannel9999zz";
/// 私有推流密钥（仅请求头 + HMAC，不进任何观众可见位置）。
const STREAM_KEY: &str = "privatestreamkey0123456789";
const SECRET: &str = "contract-secret";

async fn push(
    app: &axum::Router,
    path: &str,
    body: Vec<u8>,
    stream_key: Option<&str>,
    token: Option<&str>,
    duration_ms: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder().method("PUT").uri(path);
    if let Some(key) = stream_key {
        builder = builder.header(LIVE_STREAM_KEY_HEADER, key);
    }
    if let Some(value) = token {
        builder = builder.header(LIVE_TOKEN_HEADER, value);
    }
    if let Some(value) = duration_ms {
        builder = builder.header("x-wxlike-segment-duration-ms", value);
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
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let json =
        serde_json::from_str::<serde_json::Value>(&text).unwrap_or(serde_json::Value::String(text));
    (status, json)
}

async fn get(app: &axum::Router, path: &str) -> (StatusCode, Vec<u8>) {
    let res = app
        .clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, bytes)
}

#[tokio::test]
async fn audience_surface_uses_channel_and_never_exposes_stream_key() {
    std::env::set_var(LIVE_SECRET_ENV, SECRET);
    let dir = std::env::temp_dir().join(format!(
        "wxlike-video-contract-{}-{}",
        std::process::id(),
        wxlike_core::types::now_ms()
    ));
    let store = VideoStore::new(dir.clone());
    let app = routes(VideoState {
        store: store.clone(),
    });

    let token = ingest_token(
        SECRET,
        CHANNEL,
        STREAM_KEY,
        wxlike_core::types::now_ms() + 60_000,
    );

    // 1) 推一片：路径用公开 channel，私有 stream_key 只在请求头。
    let (status, body) = push(
        &app,
        &format!("/live/{CHANNEL}/segment/seg_000.ts"),
        b"ts-data".to_vec(),
        Some(STREAM_KEY),
        Some(&token),
        Some("4000"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "合法推流应成功: {body}");

    // 2) 回执播放地址必须是公开 channel 形状，且不含私有 stream_key。
    let playlist_url = body["playlist_url"]
        .as_str()
        .expect("推流回执必须带 playlist_url");
    assert_eq!(playlist_url, live_url(CHANNEL));
    assert_eq!(playlist_url, format!("/live/{CHANNEL}/index.m3u8"));
    assert!(
        !playlist_url.contains(STREAM_KEY),
        "回执 playlist_url 不得泄漏 stream_key: {playlist_url}"
    );
    assert!(
        !body.to_string().contains(STREAM_KEY),
        "整个推流回执不得回显私有 stream_key: {body}"
    );

    // 3) 观众 GET 清单：200、含分片、不含 stream_key。
    let (status, bytes) = get(&app, &live_url(CHANNEL)).await;
    assert_eq!(status, StatusCode::OK);
    let playlist = String::from_utf8(bytes).unwrap();
    assert!(
        playlist.contains("seg_000.ts"),
        "清单应列出分片: {playlist}"
    );
    assert!(
        !playlist.contains(STREAM_KEY),
        "观众清单不得泄漏 stream_key: {playlist}"
    );

    // 4) 观众 GET 分片：200 且字节正确（观众面无需任何凭据）。
    let (status, bytes) = get(&app, &format!("/live/{CHANNEL}/segment/seg_000.ts")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bytes, b"ts-data");

    // 5) 拿私有 stream_key 当观众路径段访问 → 404（它不是公开频道 id）。
    let (status, _) = get(&app, &live_url(STREAM_KEY)).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "私有 stream_key 不得作为观众播放标识"
    );

    // 6) 落盘 window.json 也不持久化私有 stream_key（本实现只存公开 channel）。
    let window_path = store.live_dir(CHANNEL).join("window.json");
    let window_text = String::from_utf8(std::fs::read(&window_path).unwrap()).unwrap();
    assert!(
        !window_text.contains(STREAM_KEY),
        "window.json 不得落盘私有 stream_key: {window_text}"
    );
    assert!(
        window_text.contains(CHANNEL),
        "window.json 应记录公开 channel"
    );

    // 7) 推流带合法 token 但缺 x-wxlike-stream-key 头 → 401。
    let (status, _) = push(
        &app,
        &format!("/live/{CHANNEL}/segment/seg_001.ts"),
        b"x".to_vec(),
        None,
        Some(&token),
        Some("4000"),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "缺 stream_key 头必须 401");

    // 8) 头里声明 STREAM_KEY，但 token 是针对另一把 key 签的 → 401（凭据绑定头里的 key）。
    let other_token = ingest_token(
        SECRET,
        CHANNEL,
        "otherkey000000000000000000",
        wxlike_core::types::now_ms() + 60_000,
    );
    let (status, _) = push(
        &app,
        &format!("/live/{CHANNEL}/segment/seg_001.ts"),
        b"x".to_vec(),
        Some(STREAM_KEY),
        Some(&other_token),
        Some("4000"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "头 stream_key 与 token 签名 key 不一致必须 401"
    );

    // 9) 跨频道绑定回归（#669 HIGH #4 安全 should-fix）：A 频道的合法 token+stream_key
    //    推到 B 频道路径必须 401，且 B 频道目录 / 分片 / 观众清单都不得产生。
    let cross_path = format!("/live/{OTHER_CHANNEL}/segment/seg_cross.ts");
    let (status, body) = push(
        &app,
        &cross_path,
        b"cross-channel-data".to_vec(),
        Some(STREAM_KEY),
        Some(&token), // token 签的是 CHANNEL，不是路径里的 OTHER_CHANNEL
        Some("4000"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "A 频道 token 不得推到 B 频道: {body}"
    );
    assert!(
        !store.live_dir(OTHER_CHANNEL).exists(),
        "跨频道推流被拒后不得创建 B 频道目录或落盘分片"
    );
    let (status, _) = get(&app, &live_url(OTHER_CHANNEL)).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "被拒的 B 频道不得产生观众清单"
    );

    // 9b) 反向：B 频道签发的 token 推 A 频道路径同样 401（channel 绑定双向生效）。
    let other_channel_token = ingest_token(
        SECRET,
        OTHER_CHANNEL,
        STREAM_KEY,
        wxlike_core::types::now_ms() + 60_000,
    );
    let (status, _) = push(
        &app,
        &format!("/live/{CHANNEL}/segment/seg_cross_rev.ts"),
        b"x".to_vec(),
        Some(STREAM_KEY),
        Some(&other_channel_token),
        Some("4000"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "B 频道 token 不得推到 A 频道"
    );
    assert!(
        !store.live_dir(CHANNEL).join("seg_cross_rev.ts").exists(),
        "反向跨频道推流也不得落盘"
    );

    // 9c) 跨频道拒绝不得污染 A 频道会话：合法 token 仍可正常推一片。
    let (status, body) = push(
        &app,
        &format!("/live/{CHANNEL}/segment/seg_001.ts"),
        b"after-reject".to_vec(),
        Some(STREAM_KEY),
        Some(&token),
        Some("4000"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "跨频道拒绝后 A 频道仍可正常推流: {body}"
    );

    std::env::remove_var(LIVE_SECRET_ENV);
    let _ = std::fs::remove_dir_all(&dir);
}
