//! 商户资金服务的职责子模块（由 `commerce/service.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl CommerceService {
    // -- 补账分录 -----------------------------------------------------------

    /// 人工补账：只能写分录，且必须借贷平衡。
    /// 返回写入的分录（同一 `entry_no` 内多条）。
    pub fn post_journal(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        entry_no: &str,
        memo: &str,
        source: &str,
        lines: &[JournalLine],
    ) -> Result<Vec<JournalEntry>> {
        auth::require(role, Resource::Journal, Action::ApproveMoney)?;
        self.stepup.require(actor, Action::ApproveMoney)?;
        let debit = validate_journal(entry_no, memo, source, lines)?;
        let now = now_ms();
        let out = {
            let conn = self.store.lock();
            insert_journal_lines(&conn, actor, entry_no, memo, source, lines, now)?
        };
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.journal_post",
                "journal",
                entry_no,
            )
            .reason(memo)
            .trace(trace)
            .after(serde_json::json!({
                "entry_no": entry_no,
                "lines": lines.len(),
                "debit_cents": debit,
            })),
        )?;
        Ok(out)
    }

    pub fn journal(&self) -> Result<Vec<JournalEntry>> {
        let conn = self.store.lock();
        let mut stmt = conn.prepare(
            "SELECT id, entry_no, account, direction, amount_cents, memo, source, created_by, \
             created_at FROM g14_journal ORDER BY created_at, id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(JournalEntry {
                    id: r.get(0)?,
                    entry_no: r.get(1)?,
                    line_no: 0,
                    account: r.get(2)?,
                    direction: r.get(3)?,
                    amount_cents: r.get(4)?,
                    memo: r.get(5)?,
                    source: r.get(6)?,
                    created_by: r.get(7)?,
                    created_at: r.get(8)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}
