//! 管理面鉴权、内容审核队列、审计日志与举报工单。

use crate::error::Result;
use crate::Platform;

/// Governance 门面的管理面鉴权切片：管理令牌是否有效。
pub trait AdminAccess {
    fn admin_ok(&self, presented: Option<&str>) -> bool;
}

impl AdminAccess for Platform {
    fn admin_ok(&self, presented: Option<&str>) -> bool {
        Platform::admin_ok(self, presented)
    }
}

/// Governance 门面的审核队列切片。
pub trait ModerationDesk {
    fn set_moderation_mode(&self, mode: wxlike_moderation::Mode);
    fn moderation_mode(&self) -> wxlike_moderation::Mode;
    fn moderation_queue(&self, limit: usize) -> Result<Vec<crate::QueuedItem>>;
    fn release_moderated(&self, id: &str, actor: &str) -> Result<Option<crate::QueuedItem>>;
    fn reject_moderated(&self, id: &str, actor: &str) -> Result<bool>;
}

impl ModerationDesk for Platform {
    fn set_moderation_mode(&self, mode: wxlike_moderation::Mode) {
        Platform::set_moderation_mode(self, mode)
    }

    fn moderation_mode(&self) -> wxlike_moderation::Mode {
        Platform::moderation_mode(self)
    }

    fn moderation_queue(&self, limit: usize) -> Result<Vec<crate::QueuedItem>> {
        Platform::moderation_queue(self, limit)
    }

    fn release_moderated(&self, id: &str, actor: &str) -> Result<Option<crate::QueuedItem>> {
        Platform::release_moderated(self, id, actor)
    }

    fn reject_moderated(&self, id: &str, actor: &str) -> Result<bool> {
        Platform::reject_moderated(self, id, actor)
    }
}

/// Governance 门面的审计切片：只写、自查两条。
///
/// admin 的运维面是最大的调用方（56 处），但它只需要"记一笔"和"看自己的"，
/// 不需要认识 `Platform` 的其余方法。
pub trait AuditTrail {
    fn audit(&self, actor: &str, action: &str, target: &str, detail: &str);
    fn audit_of(&self, actor: &str, limit: usize) -> Result<Vec<(i64, String, String, String)>>;
}

impl AuditTrail for Platform {
    fn audit(&self, actor: &str, action: &str, target: &str, detail: &str) {
        Platform::audit(self, actor, action, target, detail)
    }

    fn audit_of(&self, actor: &str, limit: usize) -> Result<Vec<(i64, String, String, String)>> {
        Platform::audit_of(self, actor, limit)
    }
}

/// Governance 门面的举报工单切片。
pub trait ReportDesk {
    fn create_report(
        &self,
        reporter: &str,
        target_kind: &str,
        target_id: &str,
        reason: wxlike_report::Reason,
        detail: &str,
    ) -> Result<wxlike_report::Ticket>;
    fn report(&self, id: &str) -> Result<Option<wxlike_report::Ticket>>;
    fn reports_by(&self, reporter: &str, limit: usize) -> Result<Vec<wxlike_report::Ticket>>;
    fn report_queue(&self, state: Option<&str>, limit: usize)
        -> Result<Vec<wxlike_report::Ticket>>;
    fn triage_report(&self, id: &str, actor: &str, note: &str) -> Result<wxlike_report::Ticket>;
    fn act_on_report(
        &self,
        id: &str,
        actor: &str,
        action: wxlike_report::Action,
        note: &str,
    ) -> Result<wxlike_report::Ticket>;
    fn close_report(&self, id: &str, actor: &str, note: &str) -> Result<wxlike_report::Ticket>;
    fn reject_report(&self, id: &str, actor: &str, note: &str) -> Result<wxlike_report::Ticket>;
}

impl ReportDesk for Platform {
    fn create_report(
        &self,
        reporter: &str,
        target_kind: &str,
        target_id: &str,
        reason: wxlike_report::Reason,
        detail: &str,
    ) -> Result<wxlike_report::Ticket> {
        Platform::create_report(self, reporter, target_kind, target_id, reason, detail)
    }

    fn report(&self, id: &str) -> Result<Option<wxlike_report::Ticket>> {
        Platform::report(self, id)
    }

    fn reports_by(&self, reporter: &str, limit: usize) -> Result<Vec<wxlike_report::Ticket>> {
        Platform::reports_by(self, reporter, limit)
    }

    fn report_queue(
        &self,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<wxlike_report::Ticket>> {
        Platform::report_queue(self, state, limit)
    }

    fn triage_report(&self, id: &str, actor: &str, note: &str) -> Result<wxlike_report::Ticket> {
        Platform::triage_report(self, id, actor, note)
    }

    fn act_on_report(
        &self,
        id: &str,
        actor: &str,
        action: wxlike_report::Action,
        note: &str,
    ) -> Result<wxlike_report::Ticket> {
        Platform::act_on_report(self, id, actor, action, note)
    }

    fn close_report(&self, id: &str, actor: &str, note: &str) -> Result<wxlike_report::Ticket> {
        Platform::close_report(self, id, actor, note)
    }

    fn reject_report(&self, id: &str, actor: &str, note: &str) -> Result<wxlike_report::Ticket> {
        Platform::reject_report(self, id, actor, note)
    }
}
