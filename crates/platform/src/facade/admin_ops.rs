//! #683：admin 进程内直调平台治理/隐私域的最小公开门面。
//!
//! 只转发 [`Platform`] 既有 `pub(crate)` 管理端编排，不复制任何业务逻辑；
//! 鉴权仍由域函数按 `Admin` audience 二次校验，admin 只传会话令牌与操作者。

use serde_json::Value;

use crate::error::ApiError;
use crate::Platform;
use wxlike_identity::governance::GovernCommand;
use wxlike_relations::governance::{GroupAction, GroupGovernCommand};

fn json<T: serde::Serialize>(value: T) -> std::result::Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|err| ApiError::internal(err.to_string()))
}

/// 账户治理/隐私管理端命令（admin 的 `identity::PlatformPort` 直调面）。
#[async_trait::async_trait]
pub trait AdminOpsDesk: Send + Sync {
    async fn admin_suspend_direct(
        &self,
        token: &str,
        target: &str,
        reason: &str,
        until_ms: Option<i64>,
        actor: &str,
        trace: &str,
    ) -> std::result::Result<Value, ApiError>;
    async fn admin_unsuspend_direct(
        &self,
        token: &str,
        target: &str,
        reason: &str,
        actor: &str,
        trace: &str,
    ) -> std::result::Result<Value, ApiError>;
    async fn admin_revoke_device_direct(
        &self,
        token: &str,
        target: &str,
        reason: &str,
        actor: &str,
        trace: &str,
    ) -> std::result::Result<Value, ApiError>;
    async fn admin_govern_group_direct(
        &self,
        token: &str,
        target: &str,
        action: &str,
        reason: &str,
        actor: &str,
        trace: &str,
        new_owner: Option<&str>,
    ) -> std::result::Result<Value, ApiError>;
    async fn admin_user_view_direct(
        &self,
        token: &str,
        target: &str,
    ) -> std::result::Result<Value, ApiError>;
    async fn admin_device_view_direct(
        &self,
        token: &str,
        target: &str,
    ) -> std::result::Result<Value, ApiError>;
    async fn admin_group_view_direct(
        &self,
        token: &str,
        target: &str,
    ) -> std::result::Result<Value, ApiError>;
    async fn admin_privacy_start_direct(
        &self,
        token: &str,
        target: &str,
        kind: &str,
        actor: &str,
        reason: &str,
        trace: &str,
    ) -> std::result::Result<Value, ApiError>;
    async fn admin_privacy_job_direct(
        &self,
        token: &str,
        target: &str,
        job: &str,
    ) -> std::result::Result<Value, ApiError>;
    /// 设置审核模式（字符串 `pre_review` / `post_review`）。
    async fn moderation_mode_direct(
        &self,
        mode: &str,
        actor: &str,
    ) -> std::result::Result<Value, ApiError>;
    /// 取产物原文：导出走媒体仓（await），注销摘要直接返回。
    async fn admin_privacy_artifact_direct(
        &self,
        token: &str,
        target: &str,
        job: &str,
    ) -> std::result::Result<Vec<u8>, ApiError>;
}

#[async_trait::async_trait]
impl AdminOpsDesk for Platform {
    async fn admin_suspend_direct(
        &self,
        token: &str,
        target: &str,
        reason: &str,
        until_ms: Option<i64>,
        actor: &str,
        trace: &str,
    ) -> std::result::Result<Value, ApiError> {
        let cmd = GovernCommand {
            target: target.to_string(),
            reason: reason.to_string(),
            until_ms,
            actor: actor.to_string(),
            trace: trace.to_string(),
            verb: None,
            new_owner: None,
        };
        json(Platform::admin_suspend(self, token, &cmd).await?)
    }

    async fn admin_unsuspend_direct(
        &self,
        token: &str,
        target: &str,
        reason: &str,
        actor: &str,
        trace: &str,
    ) -> std::result::Result<Value, ApiError> {
        let cmd = GovernCommand {
            target: target.to_string(),
            reason: reason.to_string(),
            until_ms: None,
            actor: actor.to_string(),
            trace: trace.to_string(),
            verb: None,
            new_owner: None,
        };
        json(Platform::admin_unsuspend(self, token, &cmd).await?)
    }

    async fn admin_revoke_device_direct(
        &self,
        token: &str,
        target: &str,
        reason: &str,
        actor: &str,
        trace: &str,
    ) -> std::result::Result<Value, ApiError> {
        let cmd = GovernCommand {
            target: target.to_string(),
            reason: reason.to_string(),
            until_ms: None,
            actor: actor.to_string(),
            trace: trace.to_string(),
            verb: None,
            new_owner: None,
        };
        json(Platform::admin_revoke_device(self, token, &cmd).await?)
    }

    async fn admin_govern_group_direct(
        &self,
        token: &str,
        target: &str,
        action: &str,
        reason: &str,
        actor: &str,
        trace: &str,
        new_owner: Option<&str>,
    ) -> std::result::Result<Value, ApiError> {
        let action = GroupAction::parse(action)
            .ok_or_else(|| ApiError::unprocessable("bad input: unknown action"))?;
        let cmd = GroupGovernCommand {
            group_id: target.to_string(),
            action,
            reason: reason.to_string(),
            actor: actor.to_string(),
            trace: trace.to_string(),
            new_owner: new_owner.map(str::to_string),
        };
        json(Platform::admin_govern_group(self, token, &cmd).await?)
    }

    async fn admin_user_view_direct(
        &self,
        token: &str,
        target: &str,
    ) -> std::result::Result<Value, ApiError> {
        json(Platform::admin_user_view(self, token, target).await?)
    }

    async fn admin_device_view_direct(
        &self,
        token: &str,
        target: &str,
    ) -> std::result::Result<Value, ApiError> {
        json(Platform::admin_device_view(self, token, target).await?)
    }

    async fn admin_group_view_direct(
        &self,
        token: &str,
        target: &str,
    ) -> std::result::Result<Value, ApiError> {
        json(Platform::admin_group_view(self, token, target).await?)
    }

    async fn admin_privacy_start_direct(
        &self,
        token: &str,
        target: &str,
        kind: &str,
        actor: &str,
        reason: &str,
        trace: &str,
    ) -> std::result::Result<Value, ApiError> {
        json(Platform::admin_privacy_start(
            self, token, target, kind, actor, reason, trace,
        )
        .await?)
    }

    async fn admin_privacy_job_direct(
        &self,
        token: &str,
        target: &str,
        job: &str,
    ) -> std::result::Result<Value, ApiError> {
        json(Platform::admin_privacy_job(self, token, target, job).await?)
    }

    async fn moderation_mode_direct(
        &self,
        mode: &str,
        actor: &str,
    ) -> std::result::Result<Value, ApiError> {
        let parsed = match mode {
            "pre_review" => wxlike_moderation::Mode::PreReview,
            "post_review" => wxlike_moderation::Mode::PostReview,
            _ => {
                return Err(ApiError::unprocessable(
                    "mode 只能是 pre_review 或 post_review",
                ))
            }
        };
        Platform::set_moderation_mode(self, parsed);
        Platform::audit(self, actor, "moderation.mode", "", mode).await;
        Ok(serde_json::json!({ "mode": mode }))
    }

    async fn admin_privacy_artifact_direct(
        &self,
        token: &str,
        target: &str,
        job: &str,
    ) -> std::result::Result<Vec<u8>, ApiError> {
        let (kind, reference) = Platform::admin_privacy_artifact_ref(self, token, target, job)
            .await?;
        if kind == "delete" {
            Ok(reference.into_bytes())
        } else {
            Platform::admin_job_artifact(self, &reference)
                .await
                .map_err(ApiError::from)
        }
    }
}
