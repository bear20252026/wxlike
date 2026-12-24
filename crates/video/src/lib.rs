//! wxlike-video — video-service（P2 最小版 → P5 完整版 / ADR-21）。
//!
//! 上传 → FFprobe 元数据 → FFmpeg **多分辨率阶梯** HLS（360/720/1080，只降不升）
//! → master playlist → 缩略图 → 本地对象存储。
//! 无状态任务式服务：`video_id` 是源字节的 SHA-256（内容寻址，与 media 一致，
//! 同一视频上传两次天然只转码一次）。消息侧只传引用（`msgmeta::VideoPayload`），
//! 视频二进制永不经过消息网关。
//!
//! 多分辨率约定：每个档位独立编码成 `play_{h}.mp4` 并从该文件 `-c copy` 切
//! HLS（**一次编码/档**，不重复转码）；`play.mp4` 取最高档，供 webview 原生
//! `<video>` 播放（倍速需要可控播放器，HLS 只做互操作面）。
//!
//! 播放闭环演示（需要 ffmpeg/ffprobe 在 PATH 或由 `WXLIKE_FFMPEG` 指定）：
//!
//! ```bash
//! ffmpeg -y -f lavfi -i testsrc=duration=3:size=640x360:rate=24 \
//!        -f lavfi -i sine=frequency=440:duration=3 -shortest /tmp/demo.mp4
//! curl --noproxy '*' -F bytes=@/tmp/demo.mp4 http://127.0.0.1:8099/api/video
//! curl --noproxy '*' http://127.0.0.1:8099/api/video/{video_id}/playlist.m3u8
//! ```

// 既有兄弟模块（职责未在本次拆分范围内）。
mod db;
mod jobs;
mod live;
pub mod pg;
pub mod policy;
mod range;
mod stats;
mod timing;

// 原 crate 根巨石按职责拆出的内部子模块（实现细节，不扩大公开面）。
mod http;
mod ingest;
mod media;
mod probe;
mod rendition;
mod store;
mod tools;
mod upload;

// 既有公开重导出（逐字保留，`wxlike_video::X` 路径不变）。
pub use jobs::{
    backoff_ms, deliver_callback, deliver_callback_signed, deliver_callback_signed_to,
    spawn_worker, CallbackBody, CallbackState, Delivery, Job, JobFailure, JobState, JobSubmit,
    RejectKind, Rejected, WorkerReport, BASE_DELAY_MS, CALLBACK_TIMEOUT_MS, CALLBACK_TOKEN_HEADER,
    MAX_DELAY_MS, MAX_ERROR_CHARS, MAX_JOB_ATTEMPTS, STALE_RUNNING_MS, WORKER_POLL,
};
pub use live::{
    check_channel_id, check_live_segment_name, check_stream_key, ingest_secret_from_env,
    ingest_token, live_playlist, live_url, playlist_of, sign_ingest, verify_ingest_token,
    LiveSegment, LiveWindow, LIVE_DEFAULT_WINDOW, LIVE_MAX_WINDOW, LIVE_SECRET_ENV,
    LIVE_SEGMENT_MAX_BYTES, LIVE_SEGMENT_MAX_BYTES_ENV, LIVE_SEGMENT_MS_HEADER,
    LIVE_STREAM_KEY_HEADER, LIVE_TARGET_MS, LIVE_TOKEN_HEADER, LIVE_WINDOW_ENV,
};
pub use policy::{CallbackPolicy, VideoAuth, VideoPolicy};
pub use range::{
    parse_range, read_range, serve_range, ByteRange, Served, MAX_RANGE_READ_BYTES,
    STREAM_CHUNK_BYTES,
};
pub use stats::{
    ViewerWatch, WatchError, WatchEvent, WatchEventRecord, WatchStats, DEFAULT_VIEWER_PAGE,
    MAX_EVENT_ID_CHARS, MAX_VIEWER_PAGE, MAX_WATCHED_MS, MAX_WATCH_ID_CHARS, STATS_TOKEN_ENV,
    STATS_TOKEN_HEADER, WATCH_BURST,
};

// 拆分后仍在 crate 根公开的项：由各职责子模块 re-export，路径与拆分前一致。
pub use http::{
    check_id, check_id_ok, check_rendition, check_segment_name, check_segment_ok, routes,
    SelectQuery, SelectedRendition, VideoState,
};
pub use ingest::HLS_SECONDS;
pub use media::{play_url, playlist_url, thumb_url, Ingested, Rendition, TranscodeInfo, VideoMeta};
pub use pg::PgVideo;
pub use probe::{Probe, ProbeFormat, ProbeStream};
pub use rendition::{
    master_playlist, rendition_heights, select_rendition, usable_bandwidth, LADDER,
    SELECTION_HEADROOM_PCT, TARGET_HEIGHT,
};
pub use store::VideoStore;
pub use tools::{
    ffmpeg_bin, ffprobe_bin, tools_available, FFMPEG_TIMEOUT, FFPROBE_TIMEOUT, MAX_TRANSCODE_BYTES,
};
pub use upload::MAX_VIDEO_BYTES;

// crate 内部跨模块复用项（不进入公开 API）。
pub(crate) use http::{internal_error, panic_as_internal, serve_file};
pub(crate) use upload::{stage_field, UploadTemp};
