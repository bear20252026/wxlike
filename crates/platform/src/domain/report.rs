//! P4 举报工单的持久化与管理直调面（状态机在 [`wxlike_report`]）。
//!
//! 分层理由：状态机是纯逻辑（可脱离数据库验收），本文件只做"读出来 →
//! 应用动作 → 写回去"，不重新实现任何流转规则。所有写路径都经过
//! `Ticket::triage/act/close/reject`，非法流转在这里就是 409，而不是
//! 靠 SQL 的 CHECK 兜底。
//!
//! 权限：举报人只能看自己的工单；处置动作经嵌入式 admin 进程内
//! `ReportDesk` 直调（公网 `/api/admin/*` 管理路由已随 #683 R1 移除）。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::report`]。

use crate::error::{PlatformError, Result};
use crate::Platform;
use wxlike_report::{Action, Reason, Ticket, TicketRecord};

use super::repo::report::{ids_by_reporter, ids_by_state, load, open_ids, save as save_ticket};

/// `reports` 一行的读取形状：字段解释统一交给 `TicketRecord::into_ticket`。
pub(crate) type ReportRow = TicketRecord;

impl Platform {
    /// 创建工单（风控由调用方在路由层过闸：举报轰炸在 `recovery` 模块的
    /// `risk_gate` 里拦）。
    pub(crate) async fn create_report(
        &self,
        reporter: &str,
        target_kind: &str,
        target_id: &str,
        reason: Reason,
        detail: &str,
    ) -> Result<Ticket> {
        let id = crate::auth::random_hex(8);
        let ticket = Ticket::open(
            &id,
            reporter,
            target_kind,
            target_id,
            reason,
            detail,
            wxlike_core::types::now_ms(),
        )
        .map_err(map_report_error)?;
        self.save_report(&ticket).await?;
        self.audit(reporter, "report.create", &id, target_kind)
            .await;
        Ok(ticket)
    }

    pub(crate) async fn report(&self, id: &str) -> Result<Option<Ticket>> {
        let c = self.db().acquire();
        let Some(record) = load(&c, id).await? else {
            return Ok(None);
        };
        Ok(Some(record.into_ticket().map_err(|err| {
            tracing::warn!(%err, "bad report row");
            PlatformError::BadInput("bad report row")
        })?))
    }

    /// 举报人自己的工单，最新在前。
    pub(crate) async fn reports_by(&self, reporter: &str, limit: usize) -> Result<Vec<Ticket>> {
        let ids: Vec<String> = {
            let c = self.db().acquire();
            ids_by_reporter(&c, reporter, limit.clamp(1, 200) as i64).await?
        };
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(t) = self.report(&id).await? {
                out.push(t);
            }
        }
        Ok(out)
    }

    /// 处置队列：按状态过滤（`open` / `triaged` / 空 = 全部未终结）。
    pub(crate) async fn report_queue(
        &self,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<Ticket>> {
        let ids: Vec<String> = {
            let c = self.db().acquire();
            let limit = limit.clamp(1, 200) as i64;
            match state {
                Some(s) => ids_by_state(&c, s, limit).await?,
                None => open_ids(&c, limit).await?,
            }
        };
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(t) = self.report(&id).await? {
                out.push(t);
            }
        }
        Ok(out)
    }

    pub(crate) async fn triage_report(&self, id: &str, actor: &str, note: &str) -> Result<Ticket> {
        let mut t = self.report(id).await?.ok_or(PlatformError::NotFound)?;
        t.triage(actor, note, wxlike_core::types::now_ms())
            .map_err(map_report_error)?;
        self.save_report(&t).await?;
        Ok(t)
    }

    pub(crate) async fn act_on_report(
        &self,
        id: &str,
        actor: &str,
        action: Action,
        note: &str,
    ) -> Result<Ticket> {
        let mut t = self.report(id).await?.ok_or(PlatformError::NotFound)?;
        t.act(actor, action, note, wxlike_core::types::now_ms())
            .map_err(map_report_error)?;
        self.save_report(&t).await?;
        self.audit(actor, "report.action", id, &format!("{:?}", t.action))
            .await;
        Ok(t)
    }

    pub(crate) async fn close_report(&self, id: &str, actor: &str, note: &str) -> Result<Ticket> {
        let mut t = self.report(id).await?.ok_or(PlatformError::NotFound)?;
        t.close(actor, note, wxlike_core::types::now_ms())
            .map_err(map_report_error)?;
        self.save_report(&t).await?;
        Ok(t)
    }

    pub(crate) async fn reject_report(&self, id: &str, actor: &str, note: &str) -> Result<Ticket> {
        let mut t = self.report(id).await?.ok_or(PlatformError::NotFound)?;
        t.reject(actor, note, wxlike_core::types::now_ms())
            .map_err(map_report_error)?;
        self.save_report(&t).await?;
        Ok(t)
    }

    async fn save_report(&self, t: &Ticket) -> Result<()> {
        let action = match &t.action {
            Some(a) => Some(serde_json::to_string(a)?),
            None => None,
        };
        let history = serde_json::to_string(&t.history)?;
        let c = self.db().acquire();
        save_ticket(&c, t, action, history).await
    }
}

fn map_report_error(e: wxlike_report::ReportError) -> PlatformError {
    match e {
        wxlike_report::ReportError::IllegalTransition { .. } => {
            PlatformError::Conflict("illegal ticket transition".into())
        }
        wxlike_report::ReportError::EmptyActor => PlatformError::BadInput("actor required"),
        wxlike_report::ReportError::NoteTooLong => PlatformError::BadInput("note too long"),
        wxlike_report::ReportError::BadTargetKind => PlatformError::BadInput(
            "target_kind must be user|message|group|channel|moment|article|video|status",
        ),
        wxlike_report::ReportError::Terminal => PlatformError::Conflict("ticket closed".into()),
    }
}
