//! 作业面 HTTP 路由：提交、查询、人工重试与 multipart 字段读取。

use super::*;

// ---------------------------------------------------------------------------
// HTTP surface（异步作业面，与同步的 `POST /api/video` 并存）
// ---------------------------------------------------------------------------

pub(crate) fn routes(state: VideoState) -> Router {
    Router::new()
        .route("/api/video/jobs", post(create_job))
        .route("/api/video/jobs/{job_id}", get(get_job))
        .route("/api/video/jobs/{job_id}/retry", post(retry_job))
        .with_state(state)
}

/// 提交一个转码作业：`bytes` 是视频本体，`callback_url` 可选（不填则用服务端的
/// `WXLIKE_VIDEO_CALLBACK_URL`，两者都没有就不回调，作业状态里写明原因）。
///
/// 新入队回 202（后台才转），命中已有对象回 200（已经可播，`newly_queued=false`）。
async fn create_job(
    State(state): State<VideoState>,
    headers: HeaderMap,
    mut form: Multipart,
) -> ApiResult<(StatusCode, Json<JobSubmit>)> {
    let caller = crate::policy::require_caller(state.store.policy(), &headers)?;
    let (source, size, callback_url) = read_job_fields(&state.store, &mut form)
        .await
        .map_err(ApiError::unprocessable)?;
    if size == 0 {
        return Err(ApiError::unprocessable("empty upload"));
    }
    // `submit_job_file` 会把已落盘的源文件 rename 进 pending 目录；哈希和
    // SQLite 写都不能在异步线程上做（审计第 5 轮）。
    let store = state.store.clone();
    let submit = tokio::task::spawn_blocking(move || {
        store.submit_job_file(source.path(), &caller, callback_url.as_deref())
    })
    .await
    .map_err(|err| {
        tracing::error!(error = %err, "submit task panicked");
        ApiError::internal("submit failed")
    })?
    .map_err(reject_or_internal)?;
    // 后台执行器随第一次提交起来（见 `VideoStore::start_worker`）
    state.store.start_worker();
    let status = if submit.newly_queued {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(submit)))
}

async fn get_job(
    State(state): State<VideoState>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<String>,
) -> ApiResult<Json<Job>> {
    let caller = crate::policy::require_caller(state.store.policy(), &headers)?;
    crate::check_id(&job_id)?;
    let job = state
        .store
        .job(&job_id)
        .map_err(|e| internal_logged("video job lookup failed", e))?
        .ok_or_else(|| ApiError::not_found("no such job"))?;
    // 别人的作业一律 404：不确认它存在，也不泄露它的状态
    let also_uploaded = state
        .store
        .owns_video(&job_id, &caller)
        .map_err(|e| internal_logged("video ownership lookup failed", e))?;
    if job.owner != caller && !also_uploaded {
        return Err(ApiError::not_found("no such job"));
    }
    Ok(Json(job))
}

/// `submit_job` 的拒绝映射：配额 → 429，回调地址 → 400，其余是服务端故障。
///
/// 服务端故障**不回显 anyhow 链**（可能带绝对路径）：细节进日志，客户端
/// 只看到固定一句（审计第 5 轮，与 `crate::not_found_if_missing` 同口径）。
fn reject_or_internal(err: anyhow::Error) -> ApiError {
    if let Some(rejected) = err.downcast_ref::<Rejected>() {
        return match rejected.kind {
            RejectKind::Quota => {
                ApiError::new(StatusCode::TOO_MANY_REQUESTS, rejected.message.clone())
            }
            RejectKind::BadCallback => ApiError::bad_request(rejected.message.clone()),
        };
    }
    tracing::error!(error = %format!("{err:#}"), "video job submit failed");
    ApiError::internal("submit failed")
}

/// 作业面的其它 500 映射：同上，日志留全量、客户端拿固定文案。
fn internal_logged(what: &'static str, err: anyhow::Error) -> ApiError {
    tracing::error!(error = %format!("{err:#}"), what);
    ApiError::internal("video job store failure")
}

/// 人工重试一个终态作业。
///
/// 404 = 没这个作业；409 = 作业还在跑/已成功（重试它会白烧一遍 ffmpeg）；
/// 200 = 已重新入队。
async fn retry_job(
    State(state): State<VideoState>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<String>,
) -> ApiResult<Json<Job>> {
    let caller = crate::policy::require_caller(state.store.policy(), &headers)?;
    crate::check_id(&job_id)?;
    let current = state
        .store
        .job(&job_id)
        .map_err(|e| internal_logged("video job lookup failed", e))?
        .ok_or_else(|| ApiError::not_found("no such job"))?;
    // 重试会改共享状态：只有提交者本人能按，别人连"它存在"都不该知道
    if current.owner != caller {
        return Err(ApiError::not_found("no such job"));
    }
    if current.state != JobState::Failed {
        return Err(ApiError::conflict(format!(
            "job is {:?}, only a failed job can be retried",
            current.state
        )));
    }
    state
        .store
        .requeue_job(&job_id)
        .map_err(|e| internal_logged("video job requeue failed", e))?
        .map(Json)
        .ok_or_else(|| ApiError::conflict("job left the failed state mid-retry"))
}

/// 读 `callback_url`；空串视为没给，非 http(s) 直接拒绝。
async fn read_callback_field(
    field: axum::extract::multipart::Field<'_>,
    slot: &mut Option<String>,
) -> Result<(), String> {
    let raw = field
        .bytes()
        .await
        .map_err(|e| format!("read callback_url: {e}"))?;
    let text = String::from_utf8_lossy(&raw).trim().to_string();
    if text.is_empty() {
        return Ok(());
    }
    if !(text.starts_with("http://") || text.starts_with("https://")) {
        return Err("callback_url must be an http(s) URL".into());
    }
    *slot = Some(text);
    Ok(())
}

async fn read_source_field(
    field: axum::extract::multipart::Field<'_>,
    source: &mut Option<(UploadTemp, u64)>,
    store: &VideoStore,
) -> Result<(), String> {
    if source.is_some() {
        return Err("duplicate `bytes` field".into());
    }
    *source = Some(crate::stage_field(field, store.root()).await?);
    Ok(())
}

/// 一次遍历把 `bytes` 与可选的 `callback_url` 都读出来。视频字段直接流式
/// 落到临时文件，不读成 `Vec<u8>`；重复出现直接报错（否则静默丢第一份）。
async fn read_job_fields(
    store: &VideoStore,
    form: &mut Multipart,
) -> Result<(UploadTemp, u64, Option<String>), String> {
    let mut source: Option<(UploadTemp, u64)> = None;
    let mut callback_url: Option<String> = None;
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| format!("multipart: {e}"))?
    {
        let name = field.name().unwrap_or_default().to_string();
        match name.as_str() {
            // `file` 是 `bytes` 的别名（与 `/api/video` 同一收宽口径）
            "bytes" | "file" => {
                read_source_field(field, &mut source, store).await?;
            }
            "callback_url" => read_callback_field(field, &mut callback_url).await?,
            other => return Err(format!("unexpected field `{other}`")),
        }
    }
    let (source, size) = source.ok_or_else(|| "missing `bytes` field".to_string())?;
    Ok((source, size, callback_url))
}
