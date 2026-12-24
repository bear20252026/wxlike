//! M-07：隐私导出/删除的域侧端口。
//!
//! 审计原文（`M-07`）的病灶是"bookkeeping 占位"：后台把请求标成完成，
//! 但既没有导出产物，也没有真的删数据。修法只有一条——**完成必须有域侧
//! 终态做前提**，所以这里把"发起作业 / 复读终态 / 取产物"做成显式端口：
//!
//! * 生产实现 [`DirectPrivacyPort`] 进程内直调平台隐私域（`AdminOpsDesk`），
//!   公网 `/api/admin/identity/*` 路由已随 #683 R1 移除；身份治理/隐私直调
//!   仍用 identity 域签发的 Admin audience 会话令牌做平台侧二次鉴权，操作者名
//!   作为参数传入用于审计；
//! * 作业与产物都由平台域的 worker 产生（导出打包、注销清理都在域事务里），
//!   adminx 不复制这些规则，也不自行落"完成"；
//! * 测试实现 [`FixturePrivacyPort`] 只用于让状态机可确定推进，**不是**生产路径。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::{AdminError, Result};
use crate::jobs::PrivacyKind;

/// 单次取件的体积上限（64 MiB）。导出文档是本人可见数据的整合，
/// 超过这个量级说明配置或端点出了问题，不该继续往内存里读。
pub const MAX_ARTIFACT_BYTES: usize = 64 * 1024 * 1024;

/// 域侧隐私作业的对外形状（平台 `AdminPrivacyJobView` 的镜像）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DomainPrivacyJob {
    pub job_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub kind: String,
    pub status: String,
    #[serde(default)]
    pub requested_at: i64,
    #[serde(default)]
    pub bytes: i64,
    #[serde(default)]
    pub download_ready: bool,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub revoked_sessions: Option<usize>,
}

/// 端口。三个动作分别对应"真的开始""真的到了哪一步""真的取到产物"。
#[async_trait]
pub trait PrivacyPort: Send + Sync {
    async fn start(
        &self,
        target: &str,
        kind: PrivacyKind,
        actor: &str,
        reason: &str,
        trace: &str,
    ) -> Result<DomainPrivacyJob>;
    async fn job(&self, target: &str, job_id: &str) -> Result<DomainPrivacyJob>;
    /// 产物原文。只有 `done` 的作业会有；取不到就是错误，不返回空包。
    async fn artifact(&self, target: &str, job_id: &str) -> Result<Vec<u8>>;
}

/// 生产实现：进程内直调平台隐私域（#683），不经 HTTP `upstream`。
pub struct DirectPrivacyPort {
    platform: wxlike_platform::PlatformState,
    token: String,
}

impl DirectPrivacyPort {
    pub fn new(platform: wxlike_platform::PlatformState, token: impl Into<String>) -> Self {
        Self {
            platform,
            token: token.into(),
        }
    }

    async fn run<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(
                &wxlike_platform::PlatformState,
                &str,
            ) -> std::result::Result<T, wxlike_platform::ApiError>
            + Send
            + 'static,
    {
        let platform = self.platform.clone();
        let token = self.token.clone();
        tokio::task::spawn_blocking(move || f(&platform, &token))
            .await
            .map_err(|err| AdminError::upstream(0, format!("隐私任务被终止: {err}")))?
            .map_err(|err| AdminError::upstream(err.status.as_u16(), err.message))
    }
}

#[async_trait]
impl PrivacyPort for DirectPrivacyPort {
    async fn start(
        &self,
        target: &str,
        kind: PrivacyKind,
        actor: &str,
        reason: &str,
        trace: &str,
    ) -> Result<DomainPrivacyJob> {
        use wxlike_platform::AdminOpsDesk;
        let target = crate::target::check_target(target)?;
        let (actor, reason, trace) = (actor.to_string(), reason.to_string(), trace.to_string());
        let kind_str = kind.as_str().to_string();
        let body = self
            .run(move |p, token| {
                p.admin_privacy_start_direct(token, &target, &kind_str, &actor, &reason, &trace)
            })
            .await?;
        job_from(body)
    }

    async fn job(&self, target: &str, job_id: &str) -> Result<DomainPrivacyJob> {
        use wxlike_platform::AdminOpsDesk;
        let target = crate::target::check_target(target)?;
        let job_id = crate::target::check_target(job_id)?;
        let body = self
            .run(move |p, token| p.admin_privacy_job_direct(token, &target, &job_id))
            .await?;
        job_from(body)
    }

    async fn artifact(&self, target: &str, job_id: &str) -> Result<Vec<u8>> {
        use wxlike_platform::AdminOpsDesk;
        let target = crate::target::check_target(target)?;
        let job_id = crate::target::check_target(job_id)?;
        let bytes = self
            .platform
            .admin_privacy_artifact_direct(&self.token, &target, &job_id)
            .await
            .map_err(|err| AdminError::upstream(err.status.as_u16(), err.message))?;
        if bytes.is_empty() {
            return Err(AdminError::upstream(0, "域侧产物是空的：不能当成功导出"));
        }
        if bytes.len() > MAX_ARTIFACT_BYTES {
            return Err(AdminError::upstream(
                0,
                format!("域侧产物 {} 字节，超过上限", bytes.len()),
            ));
        }
        Ok(bytes)
    }
}

/// 平台回执 → [`DomainPrivacyJob`]。缺 `job_id`/`status` 的回执是坏回执。
fn job_from(body: serde_json::Value) -> Result<DomainPrivacyJob> {
    let job: DomainPrivacyJob = serde_json::from_value(body)
        .map_err(|err| AdminError::upstream(0, format!("域侧作业回执读不出来: {err}")))?;
    if job.job_id.is_empty() || job.status.is_empty() {
        return Err(AdminError::upstream(0, "域侧作业回执缺 job_id/status"));
    }
    Ok(job)
}

/// 无平台句柄装配（只读测试）时的 fail-closed 端口。
pub struct UnavailablePrivacyPort;

#[async_trait]
impl PrivacyPort for UnavailablePrivacyPort {
    async fn start(
        &self,
        _target: &str,
        _kind: PrivacyKind,
        _actor: &str,
        _reason: &str,
        _trace: &str,
    ) -> Result<DomainPrivacyJob> {
        Err(AdminError::upstream(503, "未装配平台句柄，隐私作业不可用"))
    }

    async fn job(&self, _target: &str, _job_id: &str) -> Result<DomainPrivacyJob> {
        Err(AdminError::upstream(503, "未装配平台句柄，隐私作业不可用"))
    }

    async fn artifact(&self, _target: &str, _job_id: &str) -> Result<Vec<u8>> {
        Err(AdminError::upstream(503, "未装配平台句柄，隐私作业不可用"))
    }
}

/// 测试/联调端口：作业状态由用例显式推进。
///
/// **不**是生产兜底：`WXLIKE` 生产装配只用 [`DirectPrivacyPort`]（见
/// `G14::with_http`）。这里的目的是让"作业没跑完 → 不能标注完成"这条规则
/// 在单测里可确定地复现。
#[derive(Default)]
pub struct FixturePrivacyPort {
    state: Mutex<FixtureState>,
}

#[derive(Default)]
struct FixtureState {
    seq: usize,
    jobs: HashMap<String, (String, String, DomainPrivacyJob)>,
    artifacts: HashMap<String, Vec<u8>>,
    fail_start: bool,
    starts: Vec<(String, String, String, String)>, // target, kind, actor, reason
}

impl FixturePrivacyPort {
    pub fn new() -> Self {
        Self::default()
    }

    /// 让下一次 `start` 失败（用例：域侧不可达时不能留下"排队中"的假票据）。
    pub fn fail_next_start(&self) {
        self.lock().fail_start = true;
    }

    /// 记一次真实启动（便于断言理由/操作者确实到了域侧）。
    pub fn starts(&self) -> Vec<(String, String, String, String)> {
        self.lock().starts.clone()
    }

    /// 把作业推进到 `done` 并挂上产物（导出文档 / 注销摘要）。
    pub fn finish(&self, job_id: &str, artifact: Vec<u8>) {
        let mut st = self.lock();
        let key = st
            .jobs
            .iter()
            .find(|(_, (_, _, job))| job.job_id == job_id)
            .map(|(k, _)| k.clone());
        if let Some(key) = key {
            if let Some((_, _, job)) = st.jobs.get_mut(&key) {
                job.status = "done".into();
                job.bytes = artifact.len() as i64;
                job.download_ready = job.kind == "export";
            }
            st.artifacts.insert(key, artifact);
        }
    }

    /// 把作业推进到 `failed`（带域侧原因）。
    pub fn fail(&self, job_id: &str, reason: &str) {
        let mut st = self.lock();
        for (_, _, job) in st.jobs.values_mut() {
            if job.job_id == job_id {
                job.status = "failed".into();
                job.error = reason.to_string();
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FixtureState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl PrivacyPort for FixturePrivacyPort {
    async fn start(
        &self,
        target: &str,
        kind: PrivacyKind,
        actor: &str,
        reason: &str,
        _trace: &str,
    ) -> Result<DomainPrivacyJob> {
        let mut st = self.lock();
        if st.fail_start {
            st.fail_start = false;
            return Err(AdminError::upstream(503, "fixture: 域侧不可达"));
        }
        st.seq += 1;
        let job_id = format!("djob_{:04}", st.seq);
        let job = DomainPrivacyJob {
            job_id: job_id.clone(),
            user_id: target.to_string(),
            kind: kind.as_str().to_string(),
            status: "queued".into(),
            requested_at: crate::read::now_ms(),
            bytes: 0,
            download_ready: false,
            error: String::new(),
            revoked_sessions: None,
        };
        st.starts.push((
            target.to_string(),
            kind.as_str().to_string(),
            actor.to_string(),
            reason.to_string(),
        ));
        st.jobs.insert(
            format!("{target}/{job_id}"),
            (target.to_string(), job_id.clone(), job.clone()),
        );
        Ok(job)
    }

    async fn job(&self, target: &str, job_id: &str) -> Result<DomainPrivacyJob> {
        let st = self.lock();
        st.jobs
            .get(&format!("{target}/{job_id}"))
            .map(|(_, _, job)| job.clone())
            .ok_or_else(|| AdminError::upstream(404, "fixture: 没有这条作业"))
    }

    async fn artifact(&self, target: &str, job_id: &str) -> Result<Vec<u8>> {
        let st = self.lock();
        let key = format!("{target}/{job_id}");
        let Some((_, _, job)) = st.jobs.get(&key) else {
            return Err(AdminError::upstream(404, "fixture: 没有这条作业"));
        };
        if job.status != "done" {
            return Err(AdminError::upstream(409, "fixture: 作业还没完成"));
        }
        st.artifacts
            .get(&key)
            .cloned()
            .ok_or_else(|| AdminError::upstream(404, "fixture: 没有产物"))
    }
}

/// 供测试与装配共享的端口句柄。
pub type SharedPrivacyPort = Arc<dyn PrivacyPort>;
