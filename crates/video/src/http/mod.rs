//! 视频 HTTP 面：播放面（匿名）与控制面（认证）路由、上传与分片/Range 响应。

use std::path::{Path, PathBuf};

use axum::extract::multipart::Multipart;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, State};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use wxlike_api::{ApiError, ApiResult};

use super::media::{Ingested, Rendition, VideoMeta};
use super::rendition::{select_rendition, usable_bandwidth};
use super::upload::{stage_field, UploadTemp, MAX_VIDEO_BYTES};
use crate::jobs;
use crate::live;
use crate::policy;
use crate::range;
use crate::stats;
use crate::VideoStore;

mod validate;
use validate::not_found_if_missing;
pub use validate::{check_id, check_id_ok, check_rendition, check_segment_name, check_segment_ok};

/// Shared service state.
#[derive(Clone)]
pub struct VideoState {
    pub store: VideoStore,
}

pub fn routes(state: VideoState) -> Router {
    // **播放面与控制面分开**（issue #7）。
    //
    // 播放面必须匿名可用：`<video src>` 与 HLS 播放器不会给图片/分片请求带
    // `Authorization`（与 #14 的媒体面同一个约束）。控制面（上传、建作业、
    // 查/重试作业）则必须在**解析请求体之前**就认出调用者——见 `policy::guard`。
    let playback = Router::new()
        .route("/api/video/{video_id}", get(meta))
        .route("/api/video/{video_id}/playlist.m3u8", get(playlist))
        .route("/api/video/{video_id}/seg/{name}", get(segment))
        .route(
            "/api/video/{video_id}/{rendition}/playlist.m3u8",
            get(rendition_playlist),
        )
        .route(
            "/api/video/{video_id}/{rendition}/seg/{name}",
            get(segment_in_rendition),
        )
        // 档位播放列表里的分片 URI 是**相对名**（`seg_000.ts`）。播放器拿它
        // 相对清单地址解析，落点就是 `/api/video/{id}/{rendition}/seg_000.ts`
        // ——没有 `/seg/` 这一段。以前只有带 `/seg/` 的路由，标准播放器解析
        // 出的地址全是 404；这一条让相对名直接命中（`playlist.m3u8` 的静态
        // 路由优先级更高，不会被它吞掉）。
        .route(
            "/api/video/{video_id}/{rendition}/{name}",
            get(segment_named),
        )
        .route("/api/video/{video_id}/play.mp4", get(play_mp4))
        .route("/api/video/{video_id}/thumb.png", get(thumb))
        .route("/api/video/{video_id}/select", get(select))
        .with_state(state.clone());

    let control = Router::new()
        .route("/api/video", post(upload))
        .with_state(state.clone())
        .merge(jobs::routes(state.clone()))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            policy::guard,
        ));

    playback
        .merge(control)
        // Zone E 的两面自带凭据（stats 用上报 token、live 用推流签名），
        // 不套控制面的闸门。
        .merge(stats::routes(state.clone()))
        .merge(live::routes(state))
        .layer(DefaultBodyLimit::max(MAX_VIDEO_BYTES))
}

async fn upload(
    State(state): State<VideoState>,
    headers: axum::http::HeaderMap,
    mut form: Multipart,
) -> ApiResult<Json<Ingested>> {
    // 同步上传也要登录（issue #7）：500 MiB 的匿名上传是"带宽 + 磁盘 + CPU
    // 三份资源任人取用"，不是"一个方便的调试入口"。
    let caller = policy::require_caller(state.store.policy(), &headers).await?;
    let (source, size) = read_field(&mut form, state.store.root())
        .await
        .map_err(ApiError::unprocessable)?;
    if size == 0 {
        return Err(ApiError::unprocessable("empty upload"));
    }
    state
        .store
        .check_upload_quota_async(&caller, size)
        .await
        .map_err(|err| match err.downcast_ref::<jobs::Rejected>() {
            Some(rejected) => ApiError::new(
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                rejected.message.clone(),
            ),
            None => internal_error(&err, "video quota check failed"),
        })?;
    let ingested = state
        .store
        .ingest_file(source.path())
        .await
        .map_err(|e| internal_error(&e, "video ingest failed"))?;
    state
        .store
        .set_owner_async(&ingested.video_id, &caller, size)
        .await
        .map_err(|e| internal_error(&e, "video owner write failed"))?;
    Ok(Json(ingested))
}

/// 读盘（含元数据 JSON 解析）一律进 blocking 池：异步线程上做同步 IO，
/// 一个慢盘就能拖住整条 worker（审计第 5 轮）。下面的 helper 收拢这一模式。
async fn read_meta_blocking(store: VideoStore, video_id: String) -> ApiResult<VideoMeta> {
    tokio::task::spawn_blocking(move || store.meta(&video_id))
        .await
        .map_err(panic_as_internal)?
        .map_err(not_found_if_missing)
}

async fn read_artifact_blocking(
    store: VideoStore,
    video_id: String,
    read: fn(&VideoStore, &str) -> anyhow::Result<Vec<u8>>,
) -> ApiResult<Vec<u8>> {
    tokio::task::spawn_blocking(move || read(&store, &video_id))
        .await
        .map_err(panic_as_internal)?
        .map_err(not_found_if_missing)
}

async fn read_segment_blocking(
    store: VideoStore,
    video_id: String,
    name: String,
) -> ApiResult<Vec<u8>> {
    tokio::task::spawn_blocking(move || store.segment(&video_id, &name))
        .await
        .map_err(panic_as_internal)?
        .map_err(not_found_if_missing)
}

pub(crate) fn panic_as_internal(err: tokio::task::JoinError) -> ApiError {
    tracing::error!(error = %err, "video read task panicked");
    ApiError::internal("video storage failure")
}

/// 500 的对外文案只有这一句（`docs/api.md`：SQL/IO 细节只进服务端日志）。
pub(crate) const VIDEO_INTERNAL_ERROR: &str = "video service internal error";

/// 内部错误统一出口：完整 anyhow 链进日志，响应体只给固定一句。
pub(crate) fn internal_error(err: &anyhow::Error, what: &str) -> ApiError {
    tracing::error!(error = %format!("{err:#}"), "{what}");
    ApiError::internal(VIDEO_INTERNAL_ERROR)
}

async fn meta(
    State(state): State<VideoState>,
    AxumPath(video_id): AxumPath<String>,
) -> ApiResult<Json<VideoMeta>> {
    check_id(&video_id)?;
    Ok(Json(read_meta_blocking(state.store, video_id).await?))
}

async fn playlist(
    State(state): State<VideoState>,
    AxumPath(video_id): AxumPath<String>,
) -> ApiResult<impl IntoResponse> {
    check_id(&video_id)?;
    let body = read_artifact_blocking(state.store, video_id, VideoStore::playlist).await?;
    Ok((
        [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
        body,
    ))
}

async fn segment(
    State(state): State<VideoState>,
    AxumPath((video_id, name)): AxumPath<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    check_id(&video_id)?;
    check_segment_name(&name)?;
    let body = read_segment_blocking(state.store, video_id, name).await?;
    Ok(([(header::CONTENT_TYPE, "video/mp2t")], body))
}

/// 档位播放列表：`/api/video/{id}/720/playlist.m3u8`（master 里引用的就是它）。
async fn rendition_playlist(
    State(state): State<VideoState>,
    AxumPath((video_id, rendition)): AxumPath<(String, String)>,
) -> ApiResult<impl IntoResponse> {
    check_id(&video_id)?;
    check_rendition(&rendition)?;
    let height: u32 = rendition
        .parse()
        .map_err(|_| ApiError::not_found("malformed rendition"))?;
    let store = state.store;
    let body = tokio::task::spawn_blocking(move || store.rendition_playlist(&video_id, height))
        .await
        .map_err(panic_as_internal)?
        .map_err(not_found_if_missing)?;
    Ok((
        [(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")],
        body,
    ))
}

/// 多档分片：`/api/video/{id}/720/seg/seg_000.ts`。档位目录与分片名都先校验
/// 再拼路径（`../` 变体一律 404）。
async fn segment_in_rendition(
    State(state): State<VideoState>,
    AxumPath((video_id, rendition, name)): AxumPath<(String, String, String)>,
) -> ApiResult<impl IntoResponse> {
    check_id(&video_id)?;
    check_rendition(&rendition)?;
    check_segment_name(&name)?;
    let body = read_segment_blocking(state.store, video_id, format!("{rendition}/{name}")).await?;
    Ok(([(header::CONTENT_TYPE, "video/mp2t")], body))
}

/// 档位内的**相对**分片名：`/api/video/{id}/720/seg_000.ts`。
///
/// 档位清单（ffmpeg 产物）里写的就是相对名，播放器相对清单 URL 解析出的
/// 就是这条路由（见 `routes()` 里挂载处的说明）。校验与 `segment_in_rendition`
/// 同一套：档位目录 2–4 位数字、分片名走 `check_segment_name`。
async fn segment_named(
    State(state): State<VideoState>,
    AxumPath((video_id, rendition, name)): AxumPath<(String, String, String)>,
) -> ApiResult<impl IntoResponse> {
    check_id(&video_id)?;
    check_rendition(&rendition)?;
    check_segment_name(&name)?;
    let body = read_segment_blocking(state.store, video_id, format!("{rendition}/{name}")).await?;
    Ok(([(header::CONTENT_TYPE, "video/mp2t")], body))
}

/// `play.mp4`：**支持 `Range`**（E1 的第一块欠账）。
///
/// `<video>` 拖进度条靠的就是这条：206 + `Content-Range` + `Accept-Ranges`。
/// 读盘跑在 blocking 池里，而且只读请求那一段，不再整文件进内存。
async fn play_mp4(
    State(state): State<VideoState>,
    AxumPath(video_id): AxumPath<String>,
    headers: axum::http::HeaderMap,
) -> ApiResult<axum::response::Response> {
    check_id(&video_id)?;
    let path = state.store.dir_public(&video_id).join("play.mp4");
    Ok(serve_file(path, "video/mp4", headers).await)
}

/// 缩略图同样走 Range 路径（长图渐进加载、以及断线重传）。
async fn thumb(
    State(state): State<VideoState>,
    AxumPath(video_id): AxumPath<String>,
    headers: axum::http::HeaderMap,
) -> ApiResult<axum::response::Response> {
    check_id(&video_id)?;
    let path = state.store.dir_public(&video_id).join("thumb.png");
    Ok(serve_file(path, "image/png", headers).await)
}

/// 阻塞文件响应统一走这里（206/416/404 的判定在 `range` 模块）。
///
/// 点播与直播的分片/清单共用这一条：两份 Range 实现必然漂移，而漂移的代价是
/// 某一类客户端拖不动进度条。`range::respond_with_range` 内部用分块流响应，
/// 不再把整文件读进内存，因此这里直接 `.await`，无需 `spawn_blocking`。
pub(crate) async fn serve_file(
    path: PathBuf,
    content_type: &'static str,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    range::respond_with_range(&path, content_type, &headers).await
}

/// 选流（Track B 的"按码率选流"）：规则写在 Rust 里，三端才可能选到同一档。
///
/// `?kbps=1200` 是客户端上一段的**实测**可用带宽（千比特/秒）。服务端按
/// [`SELECTION_HEADROOM_PCT`] 留余量后挑最高档；一档都放不下时给最低档。
async fn select(
    State(state): State<VideoState>,
    AxumPath(video_id): AxumPath<String>,
    axum::extract::Query(q): axum::extract::Query<SelectQuery>,
) -> ApiResult<Json<SelectedRendition>> {
    check_id(&video_id)?;
    let kbps = q
        .kbps
        .ok_or_else(|| ApiError::unprocessable("need ?kbps=<measured available kbps>"))?;
    if kbps == 0 {
        return Err(ApiError::unprocessable("kbps must be positive"));
    }
    let meta = read_meta_blocking(state.store, video_id.clone()).await?;
    let available_bps = kbps.saturating_mul(1_000);
    let chosen = select_rendition(&meta.renditions, available_bps)
        .ok_or_else(|| ApiError::not_found("video has no renditions"))?;
    Ok(Json(SelectedRendition {
        video_id,
        available_bps,
        usable_bps: usable_bandwidth(available_bps),
        rendition: chosen.clone(),
        all_heights: meta.renditions.iter().map(|r| r.height).collect(),
    }))
}

/// `GET /api/video/{id}/select` 的查询参数。
#[derive(serde::Deserialize, Debug)]
pub struct SelectQuery {
    /// 实测可用带宽，千比特/秒
    pub kbps: Option<u64>,
}

/// 选流结论：客户端要的档位，外加"为什么是这档"的两个数。
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct SelectedRendition {
    pub video_id: String,
    /// 客户端报来的可用带宽
    pub available_bps: u64,
    /// 留完余量后本轮可用额度
    pub usable_bps: u64,
    pub rendition: Rendition,
    /// 这个对象一共有哪几档（便于客户端理解"为什么给了我 360p"）
    pub all_heights: Vec<u32>,
}

/// 读上传的视频本体。字段名收 `bytes`（新客户端）与 `file`（老客户端/与
/// `/api/media` 的 `file` 同名）——与 media 面的收宽不同（那边还收 `data`），
/// 视频面只此两个别名，多收一个就多一个能绕过字段校验的口子。
///
/// 字段内容**流式落盘**，不经过 `Vec<u8>`。
async fn read_field(form: &mut Multipart, root: &Path) -> Result<(UploadTemp, u64), String> {
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| format!("multipart: {e}"))?
    {
        if matches!(field.name(), Some("bytes") | Some("file")) {
            return stage_field(field, root).await;
        }
    }
    Err("missing `bytes` field".into())
}
