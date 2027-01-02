//! E3：转码流水线——提交即返回、后台跑、失败可重试、完成后回调。
//!
//! 为什么要异步作业：`POST /api/video` 是同步转码，客户端要举着连接等整个
//! ffmpeg 跑完（50 MB 的片子内网尚可，公网就是"上传进度条永远不满"），中途
//! 断网或重启只能从头再来。作业表把这件事拆成
//! **提交（幂等）→ 转码（可重试）→ 回调（可重试）** 三段，各自有状态，
//! 进程重启后接着跑。
//!
//! 状态机形状照搬 `crates/client-core/src/outbox_kernel.rs`（同仓库参照重写，不是照搬代码）：
//! * `state` 是 TEXT 列；未知值直接报错，不当成 `pending` 重跑一遍；
//! * 退避 `1s→2s→4s→8s→16s→30s`、上限 5 次，与 outbox 一致（两套退避 = 用户
//!   在一处等 30 秒、另一处等 5 分钟）；
//! * **幂等键就是内容哈希**：`job_id == video_id`，同一份字节重复提交
//!   `ON CONFLICT DO NOTHING`，不会转两遍；
//! * 失败语义由知道错误含义的那层给（[`JobFailure`]），队列只执行；
//!   `throttled` 不烧尝试次数。
//!
//! 两处偏离 outbox，都是有意的：
//! 1. **转码成功与回调成功是两条状态**。回调挂了不能把作业退回 `pending`——
//!    那会白白重跑一遍几十分钟的 ffmpeg。
//! 2. `running` 卡超过 [`STALE_RUNNING_MS`] 的作业会被重新领取。worker 被杀
//!    不该让作业永远停在 running；重跑安全是因为产物是改名到位的（见
//!    `VideoStore::transcode`），半途而废的产物根本不会出现在对象目录里。

use std::path::Path;
use std::time::Duration;

use anyhow::Context as _;
use axum::extract::multipart::Multipart;
use axum::extract::{Path as AxumPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use wxlike_sqlstore::{Error as SqlStoreError, Row};
use serde::{Deserialize, Serialize};
use wxlike_api::{ApiError, ApiResult};

use crate::{Ingested, UploadTemp, VideoState, VideoStore};

mod callback;
mod http;
mod lifecycle;
mod quota;
mod submit;
mod worker;

pub use callback::{
    deliver_callback, deliver_callback_signed, deliver_callback_signed_to, CallbackBody, Delivery,
    CALLBACK_TOKEN_HEADER,
};
pub(crate) use http::routes;
pub use worker::spawn_worker;

/// 作业最多尝试几次（含首次）。超过进 `failed`，等运营点重试。
///
/// 与客户端发送队列共用同一套退避策略（`wxlike_client_core::runtime::Backoff::DEFAULT`）。
/// 以前这里写着"与 outbox 的 `BASE_DELAY_MS` 一致"——**注释就是重复的证据**，
/// 现在改成同一个常量源，漂移不再可能。
pub const MAX_JOB_ATTEMPTS: u32 = wxlike_client_core::runtime::Backoff::DEFAULT.max_attempts;
/// 首次重试延迟（见 `wxlike_client_core::runtime::Backoff`）。
pub const BASE_DELAY_MS: u64 = wxlike_client_core::runtime::Backoff::DEFAULT.base_ms;
/// 退避上限（见 `wxlike_client_core::runtime::Backoff`）。
pub const MAX_DELAY_MS: u64 = wxlike_client_core::runtime::Backoff::DEFAULT.max_ms;
/// 一轮 worker 只取这么几个作业：**串行转码**。阶梯转码是 CPU 密集型
/// （libx264 每档一遍），并行 4 个只会让 4 个都变慢并拖住整台机器。
/// 要真并发是给 video-service 单独开进程（Q7），不是在这里堆线程。
pub const JOBS_PER_ROUND: u32 = 1;
/// `running` 超过这个时长还没结束 = worker 中途死了，可以重新领取。
pub const STALE_RUNNING_MS: i64 = 30 * 60 * 1000;
/// 出站回调超时（对端挂住时不能把 worker 拖死）。
pub const CALLBACK_TIMEOUT_MS: u64 = 5_000;
/// worker 轮询间隔。
pub const WORKER_POLL: Duration = Duration::from_millis(500);
/// 作业源字节的暂存目录名（相对 `VideoStore::root()`）。
pub const PENDING_DIR: &str = "pending";
/// 错误文本入库前的截断长度：ffmpeg 一次能吐几 KB，作业表不是日志文件。
pub const MAX_ERROR_CHARS: usize = 2_000;

/// 作业状态（DB 里是 TEXT）。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// 等着转（`next_retry_at` 到点才被领取）
    Pending,
    /// 正在转
    Running,
    /// 可播（清单、分片、`play.mp4` 都已落盘）
    Succeeded,
    /// 不再自动重试（错误不可重试，或次数用尽）
    Failed,
}

impl JobState {
    /// 入库用的字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }

    /// 解析状态列。未知值 = 库被别的版本写过，报错而不是猜。
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        Ok(match value {
            "pending" => Self::Pending,
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            other => anyhow::bail!("unknown job state {other:?}"),
        })
    }
}

/// 回调状态（与作业状态分开，见模块头第 1 条偏离）。
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CallbackState {
    /// 这个作业不需要回调（提交时没给地址，也没配全局地址）
    None,
    /// 服务没配 `WXLIKE_VIDEO_CALLBACK_URL`：部署时补上即可，与 `None` 不同——
    /// `None` 是"这个作业不需要"，`NotConfigured` 是"整个服务没配"
    NotConfigured,
    /// 待发/待重试
    Pending,
    /// 已送达
    Delivered,
    /// 不再重试
    Failed,
}

impl CallbackState {
    /// 入库用的字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NotConfigured => "not_configured",
            Self::Pending => "pending",
            Self::Delivered => "delivered",
            Self::Failed => "failed",
        }
    }

    /// 解析回调状态列。
    pub fn parse(value: &str) -> anyhow::Result<Self> {
        Ok(match value {
            "none" => Self::None,
            "not_configured" => Self::NotConfigured,
            "pending" => Self::Pending,
            "delivered" => Self::Delivered,
            "failed" => Self::Failed,
            other => anyhow::bail!("unknown callback state {other:?}"),
        })
    }
}

/// 一个作业，即 `GET /api/video/jobs/{job_id}` 的响应体。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Job {
    /// == `video_id`（源字节的 SHA-256）
    pub job_id: String,
    /// 提交者（issue #7）：查作业/重试只对自己的人开放
    pub owner: String,
    pub state: JobState,
    pub attempts: u32,
    pub next_retry_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_error: Option<String>,
    pub source_size: u64,
    /// 转码成功后才有：播放地址、档位、时长。
    pub result: Option<Ingested>,
    pub callback_state: CallbackState,
    /// 本作业的回调地址（没给则用 `WXLIKE_VIDEO_CALLBACK_URL`）
    pub callback_url: Option<String>,
    pub callback_attempts: u32,
    pub callback_next_retry_at: i64,
    pub callback_error: Option<String>,
}

impl Job {
    /// 内容哈希命中别人的作业时，只返回当前调用者能看的公共字段。
    /// callback URL/错误、last_error、别人的 owner 都不出库（H-37）。
    pub fn public_view_for(&self, caller: &str) -> Job {
        Job {
            owner: caller.to_string(),
            last_error: None,
            callback_state: CallbackState::None,
            callback_url: None,
            callback_attempts: 0,
            callback_next_retry_at: 0,
            callback_error: None,
            ..self.clone()
        }
    }
}

/// 提交结果。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct JobSubmit {
    pub job: Job,
    /// `false` = 这份内容早就转好了（或同一份字节已在队列里），没有新作业入队。
    pub newly_queued: bool,
}

/// 转码失败的原因：与发送队列共用同一个形状（`SendFailure`），
/// `from_err` 的默认归类也一致——两类后台任务都"不猜永久失败"。
pub use wxlike_client_core::outbox_kernel::SendFailure as JobFailure;

/// 第 `attempts` 次失败之后等多久（1/2/4/8/16/30s 封顶）。
///
/// 与发送队列共用 `wxlike_client_core::runtime::Backoff`，不在这里维护第二份公式；
/// `attempts` 为已失败次数（首次失败传 1），走 1-based 兼容方法保持旧语义。
pub fn backoff_ms(attempts: u32) -> u64 {
    wxlike_client_core::runtime::Backoff::DEFAULT.delay_ms_1based(attempts)
}

/// 一轮 worker 的结论（进日志，也是验收断言点）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WorkerReport {
    /// 本轮转完并可播
    pub succeeded: u32,
    /// 本轮转失败但还会重试
    pub retrying: u32,
    /// 本轮转失败且不再自动重试
    pub failed: u32,
    /// 回调送达
    pub callbacks_delivered: u32,
    /// 回调还会重试
    pub callbacks_retrying: u32,
    /// 回调不再重试
    pub callbacks_failed: u32,
}

/// `owner` 在 [`JOB_SELECT_COLUMNS`] 里的下标（追加在最后，既有下标不位移）。
pub(super) const OWNER_COLUMN: usize = 14;

/// 作业行的全部列（三条查询共用一份，少写一遍就会错一位）。
pub(super) const JOB_SELECT_COLUMNS: &str =
    "job_id, state, attempts, next_retry_at, created_at, updated_at,
            last_error, source_size, result, callback_state, callback_url,
            callback_attempts, callback_next_retry_at, callback_error, owner";

/// 到点该转的作业（含卡住的 `running`）。
///
/// 拼出来而不是写死：判据里的 `STALE_RUNNING_MS` 必须跟常量是同一个数，
/// 两处各写一遍 1800000 是等着它漂移的典型写法。
pub(super) static DUE_JOBS_SQL: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "SELECT {JOB_SELECT_COLUMNS}
         FROM video_jobs
         WHERE (state = 'pending' AND next_retry_at <= ?1)
            OR (state = 'running' AND updated_at <= ?1 - {STALE_RUNNING_MS})
         ORDER BY next_retry_at, created_at
         LIMIT ?2"
    )
});

/// 到点该发的回调（同一份列清单，见 [`JOB_SELECT_COLUMNS`]）。
pub(super) static DUE_CALLBACKS_SQL: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "SELECT {JOB_SELECT_COLUMNS}
         FROM video_jobs
         WHERE callback_state = 'pending' AND callback_next_retry_at <= ?1
           AND state IN ('succeeded', 'failed')
         ORDER BY callback_next_retry_at, created_at
         LIMIT ?2"
    )
});

/// 提交被**策略**拒绝（不是服务端故障）。
///
/// 分成两类是为了让 HTTP 层给出正确的状态码：配额是"等一下再来"（429），
/// 回调地址是"你这个参数不对"（400）。混成一个 `anyhow` 字符串的话，
/// 调用方只能靠 grep 消息文本猜。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub kind: RejectKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectKind {
    /// 超出配额/并发预算
    Quota,
    /// 回调地址不合法或不在允许列表
    BadCallback,
}

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Rejected {}

pub(super) fn row_to_job(row: &Row) -> Result<Job, SqlStoreError> {
    // 状态列是 TEXT：未知值说明库被别的版本写过，必须报错而不是当成 pending
    let state = parse_state_column(row.get::<_, String>(1)?)
        .map_err(|e| SqlStoreError::Conversion(e.to_string()))?;
    let callback_state = parse_callback_state_column(row.get::<_, String>(9)?)
        .map_err(|e| SqlStoreError::Conversion(e.to_string()))?;
    let result = row
        .get::<_, Option<String>>(8)?
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|e| SqlStoreError::Conversion(e.to_string()))?;
    Ok(Job {
        job_id: row.get(0)?,
        owner: row.get(OWNER_COLUMN)?,
        state,
        attempts: row.get::<_, i64>(2)?.max(0) as u32,
        next_retry_at: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        last_error: row.get(6)?,
        source_size: row.get::<_, i64>(7)?.max(0) as u64,
        result,
        callback_state,
        callback_url: row.get(10)?,
        callback_attempts: row.get::<_, i64>(11)?.max(0) as u32,
        callback_next_retry_at: row.get(12)?,
        callback_error: row.get(13)?,
    })
}

pub(super) fn parse_state_column(text: String) -> anyhow::Result<JobState> {
    JobState::parse(&text).map_err(|err| {
        tracing::error!(column = "state", error = %err, "作业状态列不认识");
        anyhow::anyhow!("unknown state column: {err}")
    })
}

pub(super) fn parse_callback_state_column(text: String) -> anyhow::Result<CallbackState> {
    CallbackState::parse(&text).map_err(|err| {
        tracing::error!(column = "callback_state", error = %err, "回调状态列不认识");
        anyhow::anyhow!("unknown callback_state column: {err}")
    })
}

/// 错误文本截断（见 [`MAX_ERROR_CHARS`]）。
pub fn truncate_err(message: &str) -> String {
    if message.chars().count() <= MAX_ERROR_CHARS {
        return message.to_string();
    }
    let mut out: String = message.chars().take(MAX_ERROR_CHARS).collect();
    out.push_str("…(truncated)");
    out
}
