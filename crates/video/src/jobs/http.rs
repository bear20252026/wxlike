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
    let caller = crate::policy::require_caller(state.store.policy(), &headers).await?;
    let (source, size, callback_url) = read_job_fields(&state.store, &mut form)
        .await
        .map_err(ApiError::unprocessable)?;
    if size == 0 {
        return Err(ApiError::unprocessable("empty upload"));
    }
    // 提交在 async 上下文直接走统一存储端口：PG 由 `PgVideo` 承接，SQLite 由
    // 元数据走原生 async PG 仓储；哈希/rename 是同步 FS，与 async worker 里的 `std::fs` 同口径。
    let submit = state
        .store
        .submit_job_file(source.path(), &caller, callback_url.as_deref())
        .await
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
    let caller = crate::policy::require_caller(state.store.policy(), &headers).await?;
    crate::check_id(&job_id)?;
    let job = state
        .store
        .job(&job_id)
        .await
        .map_err(|e| internal_logged("video job lookup failed", e))?
        .ok_or_else(|| ApiError::not_found("no such job"))?;
    // 别人的作业一律 404：不确认它存在，也不泄露它的状态
    let also_uploaded = state
        .store
        .owns_video(&job_id, &caller)
        .await
        .map_err(|e| internal_logged("video ownership lookup failed", e))?;
    // 授权 + 最小响应：属主拿全量；仅因同字节上传（owns_video）放行的协作者
    // 只拿脱敏视图，不泄露他人 owner / callback_url / 内部错误；其余 404。
    let view = authorized_job_view(job, &caller, also_uploaded)
        .ok_or_else(|| ApiError::not_found("no such job"))?;
    Ok(Json(view))
}

/// 作业读授权与响应最小化的纯决策（便于离线单测）：
/// - 属主：返回完整 [`Job`]（含自己的 callback_url）；
/// - 非属主但 `also_uploaded`（同字节上传者）：返回 [`Job::public_view_for`] 脱敏视图；
/// - 其余：`None`，handler 统一映射成 404，不确认作业存在。
fn authorized_job_view(job: Job, caller: &str, also_uploaded: bool) -> Option<Job> {
    if job.owner == caller {
        Some(job)
    } else if also_uploaded {
        Some(job.public_view_for(caller))
    } else {
        None
    }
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
    let caller = crate::policy::require_caller(state.store.policy(), &headers).await?;
    crate::check_id(&job_id)?;
    let current = state
        .store
        .job(&job_id)
        .await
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
        .await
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallbackState, Job, JobState};

    /// 直接构造作业夹具：授权与脱敏是纯决策，不经过 PG 仓储（保持单元测试离线）。
    fn fixture_job() -> Job {
        Job {
            job_id: "a".repeat(64),
            owner: "bob".to_string(),
            state: JobState::Pending,
            attempts: 0,
            next_retry_at: 0,
            created_at: 0,
            updated_at: 0,
            last_error: Some("transcode boom".to_string()),
            source_size: 12,
            result: None,
            callback_state: CallbackState::Pending,
            callback_url: Some("https://hooks.example.com/x".to_string()),
            callback_attempts: 0,
            callback_next_retry_at: 0,
            callback_error: Some("callback boom".to_string()),
        }
    }

    #[tokio::test]
    async fn job_view_authorization_and_minimization() {
        let job = fixture_job();

        // 外人且无同字节上传归属：None（handler 映射 404，不确认存在）。
        assert!(authorized_job_view(job.clone(), "alice", false).is_none());

        // 同字节上传者（owns_video=true）但非属主：可读，但必须脱敏，
        // 不泄露提交者 owner、callback_url 与内部错误。
        let view = authorized_job_view(job.clone(), "alice", true).expect("协作者可读");
        assert_eq!(view.owner, "alice");
        assert_eq!(view.callback_url, None);
        assert_eq!(view.last_error, None);
        assert_eq!(view.callback_error, None);

        // 属主本人：拿全量，含自己的回调地址与内部错误。
        let owner_view = authorized_job_view(job.clone(), "bob", false).expect("属主可读");
        assert_eq!(owner_view.owner, "bob");
        assert_eq!(
            owner_view.callback_url.as_deref(),
            Some("https://hooks.example.com/x")
        );
        assert_eq!(owner_view.last_error.as_deref(), Some("transcode boom"));
    }
}
