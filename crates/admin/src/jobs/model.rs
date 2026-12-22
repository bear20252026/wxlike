use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wxlike_sqlstore::Row;

use crate::audit::AuditLog;
use crate::error::Result;
use crate::identity::PlatformPort;
use crate::store::Store;

/// 隐私导出令牌有效期。24 小时：够申请者下载，又不至于长期躺在聊天记录里。
pub const PRIVACY_TOKEN_TTL_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Running => "running",
            JobState::Succeeded => "succeeded",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(JobState::Queued),
            "running" => Some(JobState::Running),
            "succeeded" => Some(JobState::Succeeded),
            "failed" => Some(JobState::Failed),
            "cancelled" => Some(JobState::Cancelled),
            _ => None,
        }
    }

    /// 只有这两种能重试：成功的重试没有意义，运行中的重试会并行跑两份。
    pub fn retryable(self) -> bool {
        matches!(self, JobState::Failed | JobState::Cancelled)
    }

    /// 只有这两种能取消。
    pub fn cancellable(self) -> bool {
        matches!(self, JobState::Queued | JobState::Running)
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobState::Succeeded | JobState::Failed | JobState::Cancelled
        )
    }
}

/// 作业种类。仅登记 adminx 会去重试/取消的那些。
pub const JOB_KINDS: &[&str] = &[
    "transcode",
    "push",
    "sync",
    "import",
    "privacy_export",
    "batch_identity",
];

#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub ref_id: String,
    pub state: String,
    pub attempts: i64,
    pub retry_of: Option<String>,
    pub payload: serde_json::Value,
    pub last_error: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub finished_at: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct JobFilter {
    pub kind: Option<String>,
    pub state: Option<JobState>,
    pub limit: Option<usize>,
    pub offset: Option<i64>,
}

/// 批量作业的回执。写进 `payload.receipt`，取消/失败都能看到进度。
#[derive(Clone, Debug, Default, Serialize)]
pub struct Receipt {
    /// 整批目标的集合哈希，确认令牌与作业回执用同一口径。
    #[serde(default)]
    pub target_hash: String,
    pub total: usize,
    pub processed: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub skipped: usize,
    pub cancelled: bool,
    /// 逐条结果（成功的记回执号，失败的记原因）。
    pub items: Vec<ItemResult>,
}

impl Receipt {
    pub(super) fn record(&mut self, target: &str, outcome: &Result<crate::identity::Effect>) {
        match outcome {
            Ok(effect) => {
                self.processed += 1;
                self.succeeded += 1;
                self.items.push(ItemResult {
                    target: target.to_string(),
                    ok: true,
                    detail: effect.reference.clone(),
                });
            }
            Err(err) => {
                self.processed += 1;
                self.failed += 1;
                self.items.push(ItemResult {
                    target: target.to_string(),
                    ok: false,
                    detail: err.to_string(),
                });
            }
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ItemResult {
    pub target: String,
    pub ok: bool,
    pub detail: String,
}

pub(super) const JOB_COLS: &str =
    "id, kind, ref_id, state, attempts, retry_of, payload, last_error, \
     created_at, updated_at, finished_at";

pub(super) fn row_to_job(row: &Row) -> std::result::Result<Job, wxlike_sqlstore::Error> {
    let payload: String = row.get(6)?;
    Ok(Job {
        id: row.get(0)?,
        kind: row.get(1)?,
        ref_id: row.get(2)?,
        state: row.get(3)?,
        attempts: row.get(4)?,
        retry_of: row.get(5)?,
        payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
        last_error: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
        finished_at: row.get(10)?,
    })
}

#[derive(Clone)]
pub struct JobService {
    pub(super) store: Store,
    pub(super) audit: AuditLog,
    pub(super) port: Arc<dyn PlatformPort>,
}
