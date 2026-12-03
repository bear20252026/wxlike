//! 商户资金服务的职责子模块（由 `commerce/service.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl CommerceService {
    // -- 对账 ---------------------------------------------------------------

    /// 导入一批差异（对账作业写的）。同一 `(batch, external_no)` 不重复入。
    pub fn import_diff(&self, diff: &ReconDiff) -> Result<bool> {
        let conn = self.store.lock();
        let exists: i64 = conn.query_row(
            "SELECT count(*) FROM g14_recon_diff WHERE batch = ?1 AND external_no = ?2",
            params![diff.batch, diff.external_no],
            |r| r.get(0),
        )?;
        if exists > 0 {
            return Ok(false);
        }
        conn.execute(
            "INSERT INTO g14_recon_diff (id, batch, external_no, internal_no, kind, \
             amount_delta_cents, state, note, resolved_by, resolved_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,'',NULL,NULL)",
            params![
                diff.id,
                diff.batch,
                diff.external_no,
                diff.internal_no,
                diff.kind,
                diff.amount_delta_cents,
                diff.state
            ],
        )?;
        Ok(true)
    }

    pub fn diffs(&self, batch: Option<&str>) -> Result<Vec<ReconDiff>> {
        let conn = self.store.lock();
        let (sql, args): (&str, Vec<Box<dyn rusqlite::ToSql>>) = match batch {
            Some(b) => (
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, \
                 resolved_by, resolved_at FROM g14_recon_diff WHERE batch = ?1 ORDER BY external_no",
                vec![Box::new(b.to_string()) as Box<dyn rusqlite::ToSql>],
            ),
            None => (
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, \
                 resolved_by, resolved_at FROM g14_recon_diff ORDER BY batch, external_no",
                Vec::<Box<dyn rusqlite::ToSql>>::new(),
            ),
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), |r| {
                Ok(ReconDiff {
                    id: r.get(0)?,
                    batch: r.get(1)?,
                    external_no: r.get(2)?,
                    internal_no: r.get(3)?,
                    kind: r.get(4)?,
                    amount_delta_cents: r.get(5)?,
                    state: r.get(6)?,
                    note: r.get(7)?,
                    resolved_by: r.get(8)?,
                    resolved_at: r.get(9)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 处理差异。`adjusted` 必须配一条平账分录——差异不能"点一下就消失"。
    pub fn resolve_diff(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        diff_id: &str,
        decision: &str,
        note: &str,
    ) -> Result<ReconDiff> {
        auth::require(role, Resource::Recon, Action::ApproveMoney)?;
        self.stepup.require(actor, Action::ApproveMoney)?;
        check_diff_input(note, decision)?;
        upstream::check_target(diff_id)?;
        let before = open_diff_state(&self.store, diff_id)?;
        set_diff_state(&self.store, actor, diff_id, decision, note)?;
        let after = self
            .diffs(None)?
            .into_iter()
            .find(|d| d.id == diff_id)
            .ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.resolve_diff",
                "recon_diff",
                diff_id,
            )
            .reason(note)
            .trace(trace)
            .before(serde_json::json!({"state": before}))
            .after(serde_json::json!({"state": decision})),
        )?;
        Ok(after)
    }
}
