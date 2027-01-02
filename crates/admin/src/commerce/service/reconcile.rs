//! 对账：差异来自 commerce_reconciliation_exceptions；adjusted 落真实账本分录。
use super::*;
use crate::commerce::helpers::{domain, to_diff};

impl CommerceService {
    pub async fn diffs(&self, batch: Option<&str>) -> Result<Vec<ReconDiff>> {
        Ok(domain(self.domain.recon_exceptions_for_admin(batch).await)?
            .into_iter()
            .map(to_diff)
            .collect())
    }

    pub async fn resolve_diff(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        diff_id: &str,
        decision: &str,
        note: &str,
    ) -> Result<ReconDiff> {
        auth::require(role, Resource::Recon, Action::ApproveMoney)?;
        self.stepup.require(actor, Action::ApproveMoney).await?;
        if note.trim().is_empty() {
            return Err(AdminError::bad_input("处理差异必须写说明（复核要看）"));
        }
        let allowed = ["matched", "adjusted", "ignored"];
        if !allowed.contains(&decision) {
            return Err(AdminError::bad_input(format!(
                "decision 只能是 {}",
                allowed.join("/")
            )));
        }
        let diff_id = crate::target::check_target(diff_id)?;
        let before = self
            .diffs(None)
            .await?
            .into_iter()
            .find(|d| d.id == diff_id)
            .ok_or(AdminError::NotFound)?;
        if before.state != "open" {
            return Err(AdminError::bad_input(format!(
                "差异已经是 {}，不能重复处理",
                before.state
            )));
        }
        let after = to_diff(domain(
            self.domain
                .resolve_recon_for_admin(actor, &diff_id, decision, note)
                .await,
        )?);
        self.audit
            .append(
                Draft::new(
                    actor,
                    role.as_str(),
                    "commerce.resolve_diff",
                    "recon_diff",
                    &diff_id,
                )
                .reason(note)
                .trace(trace)
                .before(serde_json::json!({"state": before.state}))
                .after(serde_json::json!({"state": after.state})),
            )
            .await?;
        Ok(after)
    }
}
