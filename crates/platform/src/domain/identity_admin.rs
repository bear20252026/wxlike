//! G02-09 账户治理的管理端编排（从 `identity_admin` handler 收进来）。
//!
//! 这里只做三件事：拿一次连接、把 identity/relations 域函数跑完、把域错误
//! 映射成 HTTP。handler 从此不再接触 `Connection`，也不再把"鉴权 + 治理 +
//! 群缓存失效"拆在闭包里自己拼。
//!
//! 同步域 API 仍由 handler 包进 `spawn_blocking`（ADR-28）；本模块不引入
//! `await`，事务边界保持在一次连接守卫内。

use serde::Serialize;

use crate::error::{ApiError, PlatformError};
use crate::storage::sql_port::{RelExecAdapter, StorageSqlExec};
use crate::Platform;

/// identity 域错误 → HTTP（旧 QR secret 流的错误映射随 `/api/qr/tickets` 一并删除；
/// 治理端仍需同一映射，Db/存储/编码分支不回显内部细节）。
fn id_err(err: wxlike_identity::IdError) -> ApiError {
    use wxlike_identity::IdError;
    match err {
        IdError::BadInput(what) => ApiError::unprocessable(format!("bad input: {what}")),
        IdError::Unauthorized(what) => ApiError::unauthorized(format!("unauthorized: {what}")),
        IdError::Forbidden(what) => ApiError::forbidden(format!("forbidden: {what}")),
        IdError::NotFound(what) => ApiError::not_found(format!("no such {what}")),
        IdError::Conflict(what) => ApiError::conflict(what),
        IdError::Expired => ApiError::new(axum::http::StatusCode::GONE, "ticket expired"),
        IdError::RateLimited { retry_after_ms } => ApiError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            format!("rate limited, retry after {retry_after_ms} ms"),
        ),
        IdError::Db(err) => {
            tracing::error!(error = %err, "qr login: database failure");
            ApiError::internal("database failure")
        }
        IdError::Corrupt(what) => {
            tracing::error!(row = %what, "qr login: corrupt stored row");
            ApiError::internal("storage failure")
        }
        IdError::Storage(msg) => {
            tracing::error!(error = %msg, "qr login: storage failure");
            ApiError::internal("storage failure")
        }
        IdError::Json(err) => {
            tracing::error!(error = %err, "qr login: encoding failure");
            ApiError::internal("encoding failure")
        }
    }
}
use wxlike_identity::governance::{
    self, AdminDeviceView, AdminUserView, GovernCommand, GovernEffect, PlatformGovernancePort,
};
use wxlike_identity::preferences::{Job, JobKind, JobStatus};
use wxlike_relations::governance::{
    self as relations_governance, AdminGroupView, GroupGovernCommand, GroupGovernEffect,
    GroupGovernanceEvent,
};

/// M-07：管理端隐私作业视图。
///
/// 只有域侧 worker 能推进作业；这个视图把可核验的终态（状态、产物体量、失败
/// 原因）交给 adminx，让"标记完成"必须有真实执行做前提，而不是一句 bookkeeping。
#[derive(Clone, Debug, Serialize)]
pub struct AdminPrivacyJobView {
    pub job_id: String,
    pub user_id: String,
    pub kind: String,
    pub status: String,
    pub requested_at: i64,
    pub bytes: i64,
    /// 产物已就绪（只有导出在 `done` 时为真）。
    pub download_ready: bool,
    pub error: String,
    /// 注销起始响应才带：本次连带撤销的会话数。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revoked_sessions: Option<usize>,
}

impl AdminPrivacyJobView {
    fn of(job: &Job) -> Self {
        Self {
            job_id: job.id.clone(),
            user_id: job.user_id.clone(),
            kind: job.kind.as_str().to_string(),
            status: job.status.as_str().to_string(),
            requested_at: job.requested_at,
            bytes: job.bytes,
            download_ready: job.kind == JobKind::Export && job.status == JobStatus::Done,
            error: job.error.clone(),
            revoked_sessions: None,
        }
    }
}

impl Platform {
    /// 封禁：域内即时撤销会话，平台镜像/事件经 `GovernanceLinks` 端口。
    pub(crate) async fn admin_suspend(
        &self,
        operator_token: &str,
        cmd: &GovernCommand,
    ) -> Result<GovernEffect, ApiError> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        let pending = governance::suspend_tx(
            &StorageSqlExec(&c),
            operator_token,
            cmd,
            now,
        )
        .await
        .map_err(PlatformError::from)?;
        pending.finish(&self.governance).await.map_err(id_err)
    }

    /// 解封（可逆，留痕）。
    pub(crate) async fn admin_unsuspend(
        &self,
        operator_token: &str,
        cmd: &GovernCommand,
    ) -> Result<GovernEffect, ApiError> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        let pending = governance::unsuspend_tx(
            &StorageSqlExec(&c),
            operator_token,
            cmd,
            now,
        )
        .await
        .map_err(PlatformError::from)?;
        pending.finish(&self.governance).await.map_err(id_err)
    }

    /// 撤销设备：同事务作废该设备的会话/刷新链/step-up。
    pub(crate) async fn admin_revoke_device(
        &self,
        operator_token: &str,
        cmd: &GovernCommand,
    ) -> Result<GovernEffect, ApiError> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        let effect = governance::revoke_device_tx(
            &StorageSqlExec(&c),
            operator_token,
            cmd,
            now,
        )
        .await
        .map_err(PlatformError::from)?;
        // 事件必须在事务提交后派发：提交失败时不能先告诉平台"设备已下线"。
        self.governance.dispatch(&effect.events);
        Ok(effect)
    }

    /// 管理员元数据视图（白名单投影）；群数/举报数经 `UserMetadataPort`。
    pub(crate) async fn admin_user_view(
        &self,
        operator_token: &str,
        user_id: &str,
    ) -> Result<AdminUserView, ApiError> {
        let c = self.db().acquire();
        governance::user_view_with(
            &StorageSqlExec(&c),
            operator_token,
            user_id,
            &self.governance,
            wxlike_core::types::now_ms() as i64,
        )
        .await
        .map_err(id_err)
    }

    /// 管理员设备元数据视图（服务端复读；管理端危险操作预览用）。
    pub(crate) async fn admin_device_view(
        &self,
        operator_token: &str,
        device_id: &str,
    ) -> Result<AdminDeviceView, ApiError> {
        let c = self.db().acquire();
        governance::device_view_with(
            &StorageSqlExec(&c),
            operator_token,
            device_id,
            wxlike_core::types::now_ms() as i64,
        )
        .await
        .map_err(id_err)
    }

    /// 管理员群当前状态视图。先做 Admin audience 鉴权（relations 域只读不鉴权），
    /// 再在同一连接上读群；预览与确认都可复用。
    pub(crate) async fn admin_group_view(
        &self,
        operator_token: &str,
        group_id: &str,
    ) -> Result<AdminGroupView, ApiError> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        let exec = StorageSqlExec(&c);
        wxlike_identity::session::authenticate_with(
            &exec,
            operator_token,
            wxlike_identity::Audience::Admin,
            now,
        )
        .await
        .map_err(id_err)?;
        relations_governance::group_view_with(&RelExecAdapter(&c), group_id)
            .await
            .map_err(|err| ApiError::from(PlatformError::from(err)))
    }

    /// 群治理：先做 Admin audience 鉴权（relations 域函数不鉴权），再执行
    /// freeze/unfreeze/transfer/dissolve，并把群成员缓存就地失效。
    pub(crate) async fn admin_govern_group(
        &self,
        operator_token: &str,
        cmd: &GroupGovernCommand,
    ) -> Result<GroupGovernEffect, ApiError> {
        let now = wxlike_core::types::now_ms() as i64;
        // 鉴权与群治理复用同一条借出连接：令牌在连接上校验，治理写入失败时一并回滚。
        let c = self.db().acquire();
        let exec = StorageSqlExec(&c);
        wxlike_identity::session::authenticate_with(
            &exec,
            operator_token,
            wxlike_identity::Audience::Admin,
            now,
        )
        .await
        .map_err(PlatformError::from)?;
        let effect = relations_governance::govern_with(&RelExecAdapter(&c), cmd, now)
            .await
            .map_err(PlatformError::from)?;
        for event in &effect.events {
            if let GroupGovernanceEvent::CacheClear { scope, key } = event {
                if scope == "group" {
                    self.invalidate_group(key.as_str());
                }
            }
        }
        Ok(effect)
    }

    /// 管理端隐私作业（M-07）：Admin audience 会话校验。
    ///
    /// 与治理端点是同一套信任模型：`x-admin-token` 不是静态密钥，而是 identity
    /// 域签发的管理会话令牌；受众不对（用户令牌）一律 401。
    async fn require_admin_operator(&self, operator_token: &str) -> Result<(), ApiError> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        wxlike_identity::session::authenticate_with(
            &StorageSqlExec(&c),
            operator_token,
            wxlike_identity::Audience::Admin,
            now,
        )
        .await
        .map_err(id_err)?;
        Ok(())
    }

    /// 管理端发起隐私导出/注销（M-07）。
    ///
    /// 作业仍是域侧的唯一执行者：这里只调用 [`Self::request_export_job`] /
    /// [`Self::schedule_deletion`]，不自行落"完成"标记。导出产物由 worker 写入
    /// 媒体仓；注销在事务里清数据并留每域清点摘要。
    pub(crate) async fn admin_privacy_start(
        &self,
        operator_token: &str,
        target: &str,
        kind: &str,
        actor: &str,
        reason: &str,
        trace: &str,
    ) -> Result<AdminPrivacyJobView, ApiError> {
        let target = crate::validate::id(target)?;
        let actor = check_admin_actor(actor)?;
        let reason = check_admin_reason(reason)?;
        self.require_admin_operator(operator_token).await?;
        let mut view = match kind {
            "export" => AdminPrivacyJobView::of(&self.request_export_job(target).await?),
            "delete" => {
                let (job, revoked) = self.schedule_deletion(target).await?;
                let mut view = AdminPrivacyJobView::of(&job);
                view.revoked_sessions = Some(revoked);
                view
            }
            _ => {
                return Err(ApiError::unprocessable(
                    "bad input: kind must be export or delete",
                ))
            }
        };
        view.kind = kind.to_string();
        self.audit(
            &actor,
            &format!("admin.privacy.{kind}.start"),
            target,
            &format!("trace={trace} reason={reason}"),
        ).await;
        Ok(view)
    }

    /// 管理端复读作业（M-07）。别人的作业一律 404——作业 id 不是存在性探测面。
    pub(crate) async fn admin_privacy_job(
        &self,
        operator_token: &str,
        target: &str,
        job_id: &str,
    ) -> Result<AdminPrivacyJobView, ApiError> {
        let target = crate::validate::id(target)?;
        self.require_admin_operator(operator_token).await?;
        let job = self.account_job(target, job_id).await?;
        Ok(AdminPrivacyJobView::of(&job))
    }

    /// 管理端取产物引用（M-07）：只有 `done` 且产物非空的作业才放行。
    ///
    /// 两种作业的 `artifact` 语义不同，必须分开：
    /// * 导出 → 媒体仓里的**内容摘要**，再用 [`Self::admin_job_artifact`] 取件；
    /// * 注销 → 每域清点摘要**本身就是产物**（不是媒体 id），直接回原文。
    ///
    /// 返回 `(kind, reference)`，由 handler 决定取件方式。
    pub(crate) async fn admin_privacy_artifact_ref(
        &self,
        operator_token: &str,
        target: &str,
        job_id: &str,
    ) -> Result<(String, String), ApiError> {
        let target = crate::validate::id(target)?;
        self.require_admin_operator(operator_token).await?;
        let job = self.account_job(target, job_id).await?;
        if job.status != JobStatus::Done {
            return Err(ApiError::conflict(format!(
                "job is {}: artifact only exists after done",
                job.status.as_str()
            )));
        }
        if job.artifact.is_empty() {
            return Err(ApiError::internal("job has no artifact"));
        }
        Ok((job.kind.as_str().to_string(), job.artifact))
    }
}

/// 管理端操作者名：审计要落到具体的人，不能是空串或控制字符。
fn check_admin_actor(raw: &str) -> Result<String, ApiError> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > 64 || t.chars().any(|c| c.is_control()) {
        return Err(ApiError::unprocessable("bad input: actor"));
    }
    Ok(t.to_string())
}

/// 管理端依据必填（合规请求要能复核"谁批的、凭什么"）。
fn check_admin_reason(raw: &str) -> Result<String, ApiError> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > 200 || t.chars().any(|c| c.is_control()) {
        return Err(ApiError::unprocessable("bad input: reason"));
    }
    Ok(t.to_string())
}
