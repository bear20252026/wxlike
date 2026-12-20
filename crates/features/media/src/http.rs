//! HTTP projection of the media domain.
//!
//! The router is intentionally dumb: it authenticates, parses, calls one service
//! method and renders the shared error shape. Owner checks, idempotency and
//! revocation all live in the service, so a second transport cannot bypass them.

use std::collections::HashMap;
use std::io::SeekFrom;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, FromRef, Path, Query, State};
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE,
    CONTENT_SECURITY_POLICY, CONTENT_TYPE, RANGE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse as _, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt as _, AsyncSeekExt as _};
use tokio_util::io::ReaderStream;

use crate::access::constant_time_eq;
use crate::backup::{
    BackupPlan, BackupSummary, CacheCandidate, CachePlan, EncryptionMeta, ImportOutcome,
    RollbackOutcome,
};
use crate::error::{MediaError, Result as MediaResult};
use crate::files::{FileListQuery, FilePage, ShareGrant};
use crate::ids;
use crate::model::{Audience, Preset};
use crate::platform::{
    PlatformBroker, PlatformCapabilities, PlatformKind, PlatformRequest, PlatformResult,
};
use crate::uploads::{
    validate_voice_upload_meta, CompletedUpload, MediaCapabilities, UploadProgress, UploadSession,
    UploadStart,
};
use crate::MediaService;

pub const API_PREFIX: &str = "/api/v1";
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const RANGE_PREFIX: &str = "bytes=";
pub const NO_STORE: &str = "private, no-store";

/// 会话解析端口由 G02 组合根注入（共享脊柱 `wxlike_api::SessionResolver`）；
/// 本 crate 只要求"bearer 令牌 -> 可信用户主体"，不自行解析请求头。
pub use wxlike_api::{SessionResolver, UserSession};
use wxlike_api::{AuthError, Audience as ApiAudience, FnResolver, SessionInfo};

/// Development resolver: one static bearer token for one user. Production must
/// inject a real session resolver through [`MediaApp::new`].
pub struct StaticBearer {
    pub token: String,
    pub user_id: String,
}

impl SessionResolver for StaticBearer {
    fn resolve(&self, token: &str) -> Result<Option<SessionInfo>, AuthError> {
        // 令牌已由共享的 `wxlike_api::bearer_token`（底层 `wxlike_types::Bearer`）
        // 解析；这里只做常量时间比对，避免计时侧信道。
        if constant_time_eq(token.as_bytes(), self.token.as_bytes()) {
            Ok(Some(SessionInfo {
                user_id: self.user_id.clone(),
                audience: ApiAudience::User,
            }))
        } else {
            Ok(None)
        }
    }
}

pub struct AppState {
    pub service: Arc<MediaService>,
    pub resolver: Arc<dyn SessionResolver>,
    pub broker: PlatformBroker,
}

pub struct MediaApp {
    state: Arc<AppState>,
}

impl MediaApp {
    pub fn new(service: Arc<MediaService>, resolver: Arc<dyn SessionResolver>) -> Self {
        Self {
            state: Arc::new(AppState {
                service,
                resolver,
                broker: PlatformBroker::new(),
            }),
        }
    }

    pub fn router(self) -> Router {
        let chunk_limit = MAX_BODY_BYTES;
        Router::new()
            .route("/api/v1/media/capabilities", get(capabilities))
            .route("/api/v1/uploads", post(start_upload))
            .route("/api/v1/uploads/{id}", get(upload_status))
            .route("/api/v1/uploads/{id}/chunks", put(upload_chunk))
            .route("/api/v1/uploads/{id}/complete", post(complete_upload))
            .route("/api/v1/uploads/{id}/cancel", post(cancel_upload))
            .route("/api/v1/objects/{id}/access", post(authorize_download))
            .route("/api/v1/objects/{id}/revoke", post(revoke_access))
            .route("/api/v1/objects/{id}", get(download))
            .route("/api/v1/files", get(list_files))
            .route("/api/v1/files/{id}", patch(patch_file).delete(trash_file))
            .route("/api/v1/files/{id}/restore", post(restore_file))
            .route("/api/v1/files/{id}/purge", delete(purge_file))
            .route("/api/v1/files/{id}/shares", post(create_share))
            .route("/api/v1/shares/{id}", delete(revoke_share))
            .route("/api/v1/jobs", post(submit_job))
            .route("/api/v1/jobs/{id}", get(job_status))
            .route("/api/v1/jobs/{id}/cancel", post(cancel_job))
            .route("/api/v1/backups/plan", post(plan_backup))
            .route("/api/v1/backups", post(export_backup))
            .route("/api/v1/backups/{id}/package", get(download_backup))
            .route("/api/v1/backups/verify", post(verify_backup))
            .route("/api/v1/backups/import", post(import_backup))
            .route("/api/v1/backups/{id}/rollback", post(rollback_backup))
            .route("/api/v1/backups/{id}/keys", post(restore_backup_keys))
            .route("/api/v1/cache/plan", post(cache_plan))
            .route("/api/v1/cache/execute", post(cache_execute))
            .route("/api/v1/platform/capabilities", get(platform_capabilities))
            .route("/api/v1/platform/requests", post(platform_request))
            .route("/api/v1/platform/audio/indicator", get(audio_indicator))
            .layer(DefaultBodyLimit::max(chunk_limit))
            .with_state(self.state)
    }
}

/// 过渡别名：handler 签名仍写 `Principal`，底层是共享的 [`UserSession`] 提取器
/// （经 `Arc<dyn SessionResolver>: FromRef<Arc<AppState>>` 注入，受众固定 User）。
pub type Principal = UserSession;

/// 让共享提取器能从 media 的 `AppState` 取出注入的会话解析器。
impl FromRef<Arc<AppState>> for Arc<dyn SessionResolver> {
    fn from_ref(state: &Arc<AppState>) -> Self {
        state.resolver.clone()
    }
}

fn map_err(err: MediaError) -> wxlike_api::ApiError {
    err.into_api()
}

fn map<T>(result: MediaResult<T>) -> std::result::Result<Json<T>, wxlike_api::ApiError> {
    result.map(Json).map_err(map_err)
}

async fn capabilities(
    State(state): State<Arc<AppState>>,
    _auth: Principal,
) -> std::result::Result<Json<MediaCapabilities>, wxlike_api::ApiError> {
    Ok(Json(state.service.capabilities()))
}

async fn start_upload(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<UploadStart>,
) -> std::result::Result<(StatusCode, Json<UploadSession>), wxlike_api::ApiError> {
    let session = state
        .service
        .upload_start(&auth.0, body.0)
        .map_err(map_err)?;
    Ok((StatusCode::CREATED, Json(session)))
}

async fn upload_status(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<Json<UploadSession>, wxlike_api::ApiError> {
    map(state.service.upload_status(&auth.0, &id))
}

#[derive(Deserialize)]
struct ChunkQuery {
    offset: u64,
}

async fn upload_chunk(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
    Query(query): Query<ChunkQuery>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> std::result::Result<Json<UploadProgress>, wxlike_api::ApiError> {
    let declared = headers
        .get("x-chunk-sha256")
        .and_then(|value| value.to_str().ok());
    map(state
        .service
        .upload_chunk(&auth.0, &id, query.offset, &body, declared))
}

#[derive(Deserialize)]
struct CompleteBody {
    #[serde(default)]
    digest: Option<String>,
    /// 语音完成时随附的时长/波形（与 start 同一套校验）；权威持久化在消息层。
    #[serde(default)]
    duration_ms: Option<u32>,
    #[serde(default)]
    waveform: Option<Vec<u8>>,
}

async fn complete_upload(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
    body: Json<CompleteBody>,
) -> std::result::Result<Json<CompletedUpload>, wxlike_api::ApiError> {
    // 先取会话用途，再按 voice 规则校验随附元数据；非 voice 会话忽略这两个字段。
    let purpose = state
        .service
        .upload_status(&auth.0, &id)
        .map_err(map_err)?
        .purpose;
    validate_voice_upload_meta(purpose, body.0.duration_ms, body.0.waveform.as_deref())
        .map_err(map_err)?;
    map(state
        .service
        .upload_complete(&auth.0, &id, body.0.digest.as_deref()))
}

async fn cancel_upload(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<Json<UploadSession>, wxlike_api::ApiError> {
    map(state.service.upload_cancel(&auth.0, &id))
}

async fn authorize_download(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<Json<crate::access::SignedAccess>, wxlike_api::ApiError> {
    map(state.service.download_authorize(&auth.0, &id))
}

#[derive(Serialize)]
struct EpochView {
    epoch: i64,
}

async fn revoke_access(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<Json<EpochView>, wxlike_api::ApiError> {
    let epoch = state
        .service
        .revoke_object_access(&auth.0, &id)
        .map_err(map_err)?;
    Ok(Json(EpochView { epoch }))
}

#[derive(Deserialize, Default)]
struct DownloadQuery {
    exp: Option<i64>,
    epoch: Option<i64>,
    sig: Option<String>,
    share: Option<String>,
}

async fn download(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<DownloadQuery>,
    headers: HeaderMap,
) -> std::result::Result<Response, wxlike_api::ApiError> {
    ids::validate_object_id(&id).map_err(map_err)?;
    let caller = optional_user_caller(&state, &headers)?;
    let object = resolve_download(&state, &id, &query, caller.as_deref())?;
    let range = parse_range(
        headers.get(RANGE).and_then(|v| v.to_str().ok()),
        object.size,
    );
    stream_object(&state, &object.object_id, object.size, &object.mime, range)
        .await
        .map_err(map_err)
}

/// download 是可选鉴权端点（签名下载链接 / 分享 token 可匿名访问）：
/// - 无头/非法 Bearer、`Ok(None)`、Admin 受众 → `None`（匿名 caller，绝不降级成某个用户）；
/// - resolver 后端故障 → 503，**不**降级成匿名（fail-closed：存储/会话故障时不能把
///   私有对象当公开分享放行）。
fn optional_user_caller(
    state: &AppState,
    headers: &HeaderMap,
) -> std::result::Result<Option<String>, wxlike_api::ApiError> {
    let Some(token) = wxlike_api::bearer_token(headers) else {
        return Ok(None);
    };
    match state.resolver.resolve(token) {
        Ok(Some(info)) if info.audience == ApiAudience::User => Ok(Some(info.user_id)),
        Ok(_) => Ok(None),
        Err(AuthError::Backend(_)) => {
            Err(wxlike_api::ApiError::unavailable("AUTH_BACKEND_UNAVAILABLE"))
        }
    }
}

fn resolve_download(
    state: &AppState,
    object_id: &str,
    query: &DownloadQuery,
    caller: Option<&str>,
) -> std::result::Result<crate::model::ObjectRecord, wxlike_api::ApiError> {
    if let Some(token) = query.share.as_deref().filter(|value| !value.is_empty()) {
        return state.service.resolve_share(token, caller).map_err(map_err);
    }
    let (Some(exp), Some(epoch), Some(sig)) = (query.exp, query.epoch, query.sig.as_deref()) else {
        return Err(MediaError::Unauthorized.into_api());
    };
    state
        .service
        .verify_signed(object_id, exp, epoch, sig, crate::db::now_ms())
        .map_err(map_err)
}

#[derive(Clone, Copy)]
struct ByteRange {
    start: u64,
    len: u64,
}

fn parse_range(raw: Option<&str>, size: u64) -> Option<ByteRange> {
    let spec = raw?.strip_prefix(RANGE_PREFIX)?;
    let (start, end) = spec.split_once('-')?;
    let start: u64 = start.parse().ok()?;
    if start >= size {
        return Some(ByteRange { start, len: 0 });
    }
    let end: u64 = if end.is_empty() {
        size.saturating_sub(1)
    } else {
        end.parse::<u64>().ok()?.min(size.saturating_sub(1))
    };
    if end < start {
        return None;
    }
    Some(ByteRange {
        start,
        len: end - start + 1,
    })
}

async fn stream_object(
    state: &AppState,
    object_id: &str,
    total: u64,
    mime: &str,
    range: Option<ByteRange>,
) -> MediaResult<Response> {
    let file = state
        .service
        .open_object(object_id)?
        .ok_or(MediaError::NotFound)?;
    let mut file = tokio::fs::File::from_std(file);
    let (status, start, len) = match range {
        Some(range) if range.len == 0 => (StatusCode::RANGE_NOT_SATISFIABLE, 0, 0),
        Some(range) => (StatusCode::PARTIAL_CONTENT, range.start, range.len),
        None => (StatusCode::OK, 0, total),
    };
    if start > 0 {
        file.seek(SeekFrom::Start(start)).await?;
    }
    let reader = file.take(len);
    let stream = ReaderStream::new(reader);
    // 被动 MIME 白名单：白名单外的类型（text/html、image/svg+xml、JS 等）强制
    // octet-stream 并 attachment 下载，绝不以内联活动文档回显。
    let inline_safe = ids::is_passive_inline_mime(mime);
    let served_type = if inline_safe {
        mime
    } else {
        "application/octet-stream"
    };
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(served_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(CONTENT_LENGTH, HeaderValue::from(len));
    headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    // 始终禁止 MIME 嗅探，并以沙箱 CSP 关闭脚本/插件/同源，纵深防御存储型 XSS。
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    if !inline_safe {
        // object_id 已在入口校验为 sha256 hex，作为文件名无注入面。
        let disposition = format!("attachment; filename=\"{object_id}\"");
        if let Ok(value) = HeaderValue::from_str(&disposition) {
            headers.insert(CONTENT_DISPOSITION, value);
        }
    }
    if status == StatusCode::PARTIAL_CONTENT {
        let end = start + len.saturating_sub(1);
        let value = format!("bytes {start}-{end}/{total}");
        if let Ok(header) = HeaderValue::from_str(&value) {
            headers.insert(CONTENT_RANGE, header);
        }
    } else if status == StatusCode::RANGE_NOT_SATISFIABLE {
        let value = format!("bytes */{total}");
        if let Ok(header) = HeaderValue::from_str(&value) {
            headers.insert(CONTENT_RANGE, header);
        }
    }
    Ok(response)
}

async fn list_files(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Query(query): Query<FileListQuery>,
) -> std::result::Result<Json<FilePage>, wxlike_api::ApiError> {
    map(state.service.list_files(&auth.0, query))
}

#[derive(Deserialize)]
struct FilePatch {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    folder: Option<String>,
}

async fn patch_file(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
    body: Json<FilePatch>,
) -> std::result::Result<Json<crate::model::FileItem>, wxlike_api::ApiError> {
    let item = match (body.0.name, body.0.folder) {
        (Some(name), _) => state.service.rename_file(&auth.0, &id, &name),
        (None, Some(folder)) => state.service.move_file(&auth.0, &id, &folder),
        (None, None) => Err(MediaError::bad("name or folder is required")),
    };
    map(item)
}

async fn trash_file(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, wxlike_api::ApiError> {
    state.service.trash_file(&auth.0, &id).map_err(map_err)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn restore_file(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, wxlike_api::ApiError> {
    state.service.restore_file(&auth.0, &id).map_err(map_err)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn purge_file(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, wxlike_api::ApiError> {
    state.service.purge_file(&auth.0, &id).map_err(map_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ShareBody {
    #[serde(default)]
    ttl_ms: Option<i64>,
    #[serde(default)]
    audience: Option<Audience>,
}

async fn create_share(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
    body: Json<ShareBody>,
) -> std::result::Result<(StatusCode, Json<ShareGrant>), wxlike_api::ApiError> {
    let ttl = body.0.ttl_ms.unwrap_or(state.service.config().share_ttl_ms);
    let grant = state
        .service
        .create_share(&auth.0, &id, ttl, body.0.audience)
        .map_err(map_err)?;
    Ok((StatusCode::CREATED, Json(grant)))
}

async fn revoke_share(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<StatusCode, wxlike_api::ApiError> {
    state.service.revoke_share(&auth.0, &id).map_err(map_err)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct JobBody {
    object_id: String,
    preset: Preset,
}

async fn submit_job(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<JobBody>,
) -> std::result::Result<(StatusCode, Json<crate::processing::JobView>), wxlike_api::ApiError> {
    let job = state
        .service
        .submit_job(&auth.0, &body.0.object_id, body.0.preset)
        .map_err(map_err)?;
    Ok((StatusCode::ACCEPTED, Json(job)))
}

async fn job_status(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<Json<crate::processing::JobView>, wxlike_api::ApiError> {
    map(state.service.job_status(&auth.0, &id))
}

async fn cancel_job(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<Json<crate::processing::JobView>, wxlike_api::ApiError> {
    map(state.service.cancel_job(&auth.0, &id))
}

#[derive(Deserialize)]
struct ExportBody {
    device_id: String,
    #[serde(default)]
    encryption: Option<EncryptionMeta>,
}

async fn export_backup(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<ExportBody>,
) -> std::result::Result<(StatusCode, Json<BackupSummary>), wxlike_api::ApiError> {
    let encryption = body.0.encryption.unwrap_or_else(EncryptionMeta::plaintext);
    let summary = state
        .service
        .export_backup(&auth.0, &body.0.device_id, encryption)
        .map_err(map_err)?;
    Ok((StatusCode::CREATED, Json(summary)))
}

/// ADR-28 (#122): the plan walks every owned object with store stats and the
/// snapshot port — blocking work that must never run on the async runtime.
async fn plan_backup(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<ExportBody>,
) -> std::result::Result<Json<BackupPlan>, wxlike_api::ApiError> {
    let encryption = body.0.encryption.unwrap_or_else(EncryptionMeta::plaintext);
    let service = Arc::clone(&state.service);
    let user = auth.0;
    let device = body.0.device_id;
    let plan =
        tokio::task::spawn_blocking(move || service.plan_backup_export(&user, &device, encryption))
            .await
            .map_err(|_| MediaError::internal("backup plan task panicked"))?
            .map_err(map_err)?;
    Ok(Json(plan))
}

/// ADR-28 (#122): rollback is multi-statement SQL plus physical GC; offload
/// it to the blocking pool like every other durable media mutation here.
async fn rollback_backup(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<Json<RollbackOutcome>, wxlike_api::ApiError> {
    let service = Arc::clone(&state.service);
    let user = auth.0;
    let outcome = tokio::task::spawn_blocking(move || service.rollback_backup_import(&user, &id))
        .await
        .map_err(|_| MediaError::internal("rollback task panicked"))?
        .map_err(map_err)?;
    Ok(Json(outcome))
}

async fn download_backup(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
) -> std::result::Result<Response, wxlike_api::ApiError> {
    let path = state
        .service
        .backup_package(&auth.0, &id)
        .map_err(map_err)?;
    let file = std::fs::File::open(path).map_err(|err| MediaError::Io(err).into_api())?;
    let stream = ReaderStream::new(tokio::fs::File::from_std(file));
    let mut response = Response::new(Body::from_stream(stream));
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    headers.insert(CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
    Ok(response.into_response())
}

#[derive(Deserialize)]
struct BackupObjectBody {
    object_id: String,
}

async fn verify_backup(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<BackupObjectBody>,
) -> std::result::Result<Json<BackupSummary>, wxlike_api::ApiError> {
    // 整包读取 + 摘要校验是重同步 IO，放到 blocking 池，避免阻塞 Tokio worker。
    let service = state.service.clone();
    let user_id = auth.0;
    let object_id = body.0.object_id;
    let summary =
        tokio::task::spawn_blocking(move || service.verify_backup_object(&user_id, &object_id))
            .await
            .map_err(|err| MediaError::internal(format!("verify task panicked: {err}")).into_api())?
            .map_err(map_err)?;
    Ok(Json(summary))
}

#[derive(Deserialize)]
struct ImportBody {
    device_id: String,
    object_id: String,
}

async fn import_backup(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<ImportBody>,
) -> std::result::Result<Json<ImportOutcome>, wxlike_api::ApiError> {
    // 暂存拷贝 + 两阶段导入是重同步 IO/DB，放到 blocking 池，避免阻塞 Tokio。
    let service = state.service.clone();
    let user_id = auth.0;
    let device_id = body.0.device_id;
    let object_id = body.0.object_id;
    let outcome = tokio::task::spawn_blocking(move || {
        service.import_backup_object(&user_id, &device_id, &object_id)
    })
    .await
    .map_err(|err| MediaError::internal(format!("import task panicked: {err}")).into_api())?
    .map_err(map_err)?;
    Ok(Json(outcome))
}

#[derive(Deserialize)]
struct KeysBody {
    object_id: String,
}

async fn restore_backup_keys(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    Path(id): Path<String>,
    body: Json<KeysBody>,
) -> std::result::Result<Json<KeyRestore>, wxlike_api::ApiError> {
    // 暂存拷贝 + 密钥恢复 + 临时文件清理都是同步 IO/DB，整体放到 blocking 池。
    let service = state.service.clone();
    let user_id = auth.0;
    let object_id = body.0.object_id;
    let key_ref = tokio::task::spawn_blocking(move || {
        let path = service.stage_backup_object(&user_id, &object_id)?;
        let result = service.restore_backup_keys(&user_id, &id, &path);
        // 暂存文件清理是 best-effort：删除失败不改变恢复结果，残留交给缓存回收。
        if let Err(err) = std::fs::remove_file(&path) {
            tracing::debug!(error = %err, "恢复备份后清理暂存文件失败");
        }
        result
    })
    .await
    .map_err(|err| MediaError::internal(format!("restore task panicked: {err}")).into_api())?
    .map_err(map_err)?;
    Ok(Json(KeyRestore { key_ref }))
}

#[derive(Serialize)]
struct KeyRestore {
    key_ref: String,
}

#[derive(Deserialize)]
struct CachePlanBody {
    budget_bytes: u64,
    candidates: Vec<CacheCandidate>,
}

async fn cache_plan(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<CachePlanBody>,
) -> std::result::Result<Json<CachePlan>, wxlike_api::ApiError> {
    // 候选分类含 DB/存储探测与文件元数据，放到 blocking 池避免阻塞 Tokio。
    let service = state.service.clone();
    let user_id = auth.0;
    let budget_bytes = body.0.budget_bytes;
    let candidates = body.0.candidates;
    let plan =
        tokio::task::spawn_blocking(move || service.plan_cache(&user_id, budget_bytes, candidates))
            .await
            .map_err(|err| {
                MediaError::internal(format!("cache plan task panicked: {err}")).into_api()
            })?
            .map_err(map_err)?;
    Ok(Json(plan))
}

#[derive(Serialize)]
struct CacheExecute {
    freed_bytes: u64,
}

async fn cache_execute(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<CachePlan>,
) -> std::result::Result<Json<CacheExecute>, wxlike_api::ApiError> {
    // 客户端提交的 CachePlan 不可信；执行端逐条做 key/对象归属/就绪复核，
    // 且文件删除是同步 IO，放到 blocking 池，避免阻塞 Tokio worker。
    let service = state.service.clone();
    let user_id = auth.0;
    let plan = body.0;
    let freed_bytes =
        tokio::task::spawn_blocking(move || service.execute_cache_plan(&user_id, &plan))
            .await
            .map_err(|err| {
                MediaError::internal(format!("cache execute task panicked: {err}")).into_api()
            })?
            .map_err(map_err)?;
    Ok(Json(CacheExecute { freed_bytes }))
}

#[derive(Deserialize)]
struct PlatformQuery {
    platform: String,
}

async fn platform_capabilities(
    State(_state): State<Arc<AppState>>,
    _auth: Principal,
    Query(query): Query<PlatformQuery>,
) -> std::result::Result<Json<PlatformCapabilities>, wxlike_api::ApiError> {
    let kind = PlatformKind::parse(&query.platform).map_err(map_err)?;
    Ok(Json(kind.capabilities()))
}

#[derive(Deserialize)]
struct PlatformBody {
    platform: String,
    request: PlatformRequest,
}

async fn platform_request(
    State(state): State<Arc<AppState>>,
    auth: Principal,
    body: Json<PlatformBody>,
) -> std::result::Result<Json<PlatformResult>, wxlike_api::ApiError> {
    let kind = PlatformKind::parse(&body.0.platform).map_err(map_err)?;
    let result = state
        .broker
        .authorize(kind, &auth.0, &body.0.request)
        .map_err(map_err)?;
    Ok(Json(result))
}

#[derive(Serialize)]
struct Indicator {
    active: bool,
}

async fn audio_indicator(State(state): State<Arc<AppState>>, _auth: Principal) -> Json<Indicator> {
    Json(Indicator {
        active: state.broker.indicator_active(),
    })
}

/// Fixture map shared by the HTTP tests: token -> user id（固定 User 受众）。
pub fn fixture_resolver(tokens: &[(&str, &str)]) -> Arc<dyn SessionResolver> {
    let map: HashMap<String, String> = tokens
        .iter()
        .map(|(token, user)| ((*token).to_string(), (*user).to_string()))
        .collect();
    Arc::new(FnResolver(move |token: &str| {
        Ok(map.get(token).map(|user_id| SessionInfo {
            user_id: user_id.clone(),
            audience: ApiAudience::User,
        }))
    }))
}
