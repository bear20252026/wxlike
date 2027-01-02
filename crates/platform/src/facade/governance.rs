//! 管理面鉴权、内容审核队列、审计日志与举报工单。

use crate::error::Result;
use crate::Platform;

/// Governance 门面的管理面鉴权切片：管理令牌是否有效。
#[async_trait::async_trait]
pub trait AdminAccess {
    fn admin_ok(&self, presented: Option<&str>) -> bool;
}

#[async_trait::async_trait]
impl AdminAccess for Platform {
    fn admin_ok(&self, presented: Option<&str>) -> bool {
        Platform::admin_ok(self, presented)
    }
}

/// Governance 门面的审核队列切片。
#[async_trait::async_trait]
pub trait ModerationDesk {
    async fn set_moderation_mode(&self, mode: wxlike_moderation::Mode);
    async fn moderation_mode(&self) -> wxlike_moderation::Mode;
    async fn moderation_queue(&self, limit: usize) -> Result<Vec<crate::QueuedItem>>;
    async fn release_moderated(&self, id: &str, actor: &str) -> Result<Option<crate::QueuedItem>>;
    async fn reject_moderated(&self, id: &str, actor: &str) -> Result<bool>;
}

#[async_trait::async_trait]
impl ModerationDesk for Platform {
    async fn set_moderation_mode(&self, mode: wxlike_moderation::Mode) {
        Platform::set_moderation_mode(self, mode)
    }

    async fn moderation_mode(&self) -> wxlike_moderation::Mode {
        Platform::moderation_mode(self)
    }

    async fn moderation_queue(&self, limit: usize) -> Result<Vec<crate::QueuedItem>> {
        Platform::moderation_queue(self, limit).await
    }

    async fn release_moderated(&self, id: &str, actor: &str) -> Result<Option<crate::QueuedItem>> {
        Platform::release_moderated(self, id, actor).await
    }

    async fn reject_moderated(&self, id: &str, actor: &str) -> Result<bool> {
        Platform::reject_moderated(self, id, actor).await
    }
}

/// Governance 门面的审计切片：只写、自查两条。
///
/// admin 的运维面是最大的调用方（56 处），但它只需要"记一笔"和"看自己的"，
/// 不需要认识 `Platform` 的其余方法。
#[async_trait::async_trait]
pub trait AuditTrail {
    async fn audit(&self, actor: &str, action: &str, target: &str, detail: &str);
    async fn audit_of(
        &self,
        actor: &str,
        limit: usize,
    ) -> Result<Vec<(i64, String, String, String)>>;
}

#[async_trait::async_trait]
impl AuditTrail for Platform {
    async fn audit(&self, actor: &str, action: &str, target: &str, detail: &str) {
        Platform::audit(self, actor, action, target, detail).await
    }

    async fn audit_of(
        &self,
        actor: &str,
        limit: usize,
    ) -> Result<Vec<(i64, String, String, String)>> {
        Platform::audit_of(self, actor, limit).await
    }
}

/// Governance 门面的举报工单切片。
#[async_trait::async_trait]
pub trait ReportDesk {
    async fn create_report(
        &self,
        reporter: &str,
        target_kind: &str,
        target_id: &str,
        reason: wxlike_report::Reason,
        detail: &str,
    ) -> Result<wxlike_report::Ticket>;
    async fn report(&self, id: &str) -> Result<Option<wxlike_report::Ticket>>;
    async fn reports_by(&self, reporter: &str, limit: usize) -> Result<Vec<wxlike_report::Ticket>>;
    async fn report_queue(
        &self,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<wxlike_report::Ticket>>;
    async fn triage_report(
        &self,
        id: &str,
        actor: &str,
        note: &str,
    ) -> Result<wxlike_report::Ticket>;
    async fn act_on_report(
        &self,
        id: &str,
        actor: &str,
        action: wxlike_report::Action,
        note: &str,
    ) -> Result<wxlike_report::Ticket>;
    async fn close_report(
        &self,
        id: &str,
        actor: &str,
        note: &str,
    ) -> Result<wxlike_report::Ticket>;
    async fn reject_report(
        &self,
        id: &str,
        actor: &str,
        note: &str,
    ) -> Result<wxlike_report::Ticket>;
}

#[async_trait::async_trait]
impl ReportDesk for Platform {
    async fn create_report(
        &self,
        reporter: &str,
        target_kind: &str,
        target_id: &str,
        reason: wxlike_report::Reason,
        detail: &str,
    ) -> Result<wxlike_report::Ticket> {
        Platform::create_report(self, reporter, target_kind, target_id, reason, detail).await
    }

    async fn report(&self, id: &str) -> Result<Option<wxlike_report::Ticket>> {
        Platform::report(self, id).await
    }

    async fn reports_by(&self, reporter: &str, limit: usize) -> Result<Vec<wxlike_report::Ticket>> {
        Platform::reports_by(self, reporter, limit).await
    }

    async fn report_queue(
        &self,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<wxlike_report::Ticket>> {
        Platform::report_queue(self, state, limit).await
    }

    async fn triage_report(
        &self,
        id: &str,
        actor: &str,
        note: &str,
    ) -> Result<wxlike_report::Ticket> {
        Platform::triage_report(self, id, actor, note).await
    }

    async fn act_on_report(
        &self,
        id: &str,
        actor: &str,
        action: wxlike_report::Action,
        note: &str,
    ) -> Result<wxlike_report::Ticket> {
        Platform::act_on_report(self, id, actor, action, note).await
    }

    async fn close_report(
        &self,
        id: &str,
        actor: &str,
        note: &str,
    ) -> Result<wxlike_report::Ticket> {
        Platform::close_report(self, id, actor, note).await
    }

    async fn reject_report(
        &self,
        id: &str,
        actor: &str,
        note: &str,
    ) -> Result<wxlike_report::Ticket> {
        Platform::reject_report(self, id, actor, note).await
    }
}
