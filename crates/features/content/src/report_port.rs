//! 内容举报工单端口（#682 PR2.2 parity 补齐）。
//!
//! 旧平台 `POST /api/videos/{id}/report` 与朋友圈 `moment.report` 走 G14/report
//! 工单流（`wxlike_report` + 平台 `ReportDesk`）。合并后的 content 动作面不直接
//! 依赖 report 域，而是定义本端口，由 server 挂载层注入真实适配器（见
//! `server/src/content_mount.rs` 的 `PlatformReportAdapter`）。
//!
//! 内容域在调用端口前先做**可见性授权**（不可见 → 404 防探测，与旧实现一致），
//! 端口只负责 reason 解析、工单落库与返回工单摘要。未注入真实端口时使用
//! [`NotImplementedReport`] 诚实返回 501，**绝不伪造举报成功**。

use async_trait::async_trait;
use serde_json::Value;

use crate::error::{ContentError, Result};
use crate::Content;

/// 内容举报工单端口。实现方负责把 `reason` 解析为 report 域枚举、落库并返回
/// 可序列化的工单摘要（至少含 `ticket_id`/`state`）。
#[async_trait]
pub trait ContentReportPort: Send + Sync {
    /// 创建举报工单。`target_kind` 取 `moment` / `video`（其余对象类型可扩展）。
    async fn create_report(
        &self,
        reporter: &str,
        target_kind: &str,
        target_id: &str,
        reason: &str,
        detail: &str,
    ) -> Result<Value>;
}

impl Content {
    /// 创建内容举报工单（`moment` / `video`）。
    ///
    /// 先做可见性授权：对象不存在/不可见统一返回 404（防探测，与旧平台 report
    /// handler 一致）；可见性裁决的存储错误经 `?` 上抛为 500，不折叠成 404。
    /// 授权通过后才调用注入的举报端口；端口未装配时返回诚实 501，不伪造工单。
    pub async fn report_content(
        &self,
        viewer: &str,
        target_kind: &str,
        target_id: &str,
        reason: &str,
        detail: &str,
    ) -> Result<Value> {
        let kind = match target_kind {
            "moment" | "video" => target_kind,
            _ => {
                return Err(ContentError::BadInput(
                    "不支持的举报对象类型（仅 moment/video）".into(),
                ))
            }
        };
        if target_id.trim().is_empty() {
            return Err(ContentError::BadInput("target_id 不能为空".into()));
        }
        if reason.trim().is_empty() {
            return Err(ContentError::BadInput("reason 不能为空".into()));
        }
        if !self.object_visible(viewer, kind, target_id).await? {
            return Err(ContentError::NotFound("内容不存在".into()));
        }
        self.reports
            .create_report(viewer, kind, target_id, reason.trim(), detail)
            .await
    }
}

/// 未装配真实举报后端时的诚实默认：明确 501，不产生假工单。
pub struct NotImplementedReport;

#[async_trait]
impl ContentReportPort for NotImplementedReport {
    async fn create_report(
        &self,
        _reporter: &str,
        _target_kind: &str,
        _target_id: &str,
        _reason: &str,
        _detail: &str,
    ) -> Result<Value> {
        Err(ContentError::NotImplemented(
            "举报工单端口未装配：server 需注入 ReportDesk 适配器（#682 PR2.2）".into(),
        ))
    }
}
