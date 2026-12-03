//! 对账：以供应商对账单为准生成差异队列，审批后补挂不可变分录。

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use wxlike_ledger::{Currency, Money, PostingLine, PostingRequest};

use crate::error::{CommerceError, Result};
use crate::ports::{map_provider, StatementKind};
use crate::store;
use crate::Commerce;

use super::{ReconciliationException, ReconciliationReport};

impl Commerce {
    /// 跑一次对账：以供应商对账单为准生成差异队列，不改任何账。
    ///
    /// # Errors
    /// 供应商不可用或存储失败。
    pub fn run_reconciliation(&self) -> Result<ReconciliationReport> {
        let provider_rows = self.ports.provider.statement().map_err(map_provider)?;
        let mut local = local_statement_rows(self)?;
        let mut checked = 0usize;
        let mut pending: Vec<(ProviderMatchRow, String, i64)> = Vec::new();
        match_provider_rows(&provider_rows, &mut local, &mut pending, &mut checked);
        push_local_only(local, &mut pending);
        let run_id = store::new_id(self.entropy());
        let now = self.now();
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exceptions = self.insert_exceptions(&tx, &run_id, pending, now)?;
        tx.commit()?;
        Ok(ReconciliationReport {
            run_id,
            checked,
            exceptions,
        })
    }

    /// 把差异队列写成例外记录（status='open'），等审批后挂账。
    fn insert_exceptions(
        &self,
        tx: &rusqlite::Transaction<'_>,
        run_id: &str,
        pending: Vec<(ProviderMatchRow, String, i64)>,
        now: i64,
    ) -> Result<Vec<ReconciliationException>> {
        let mut exceptions = Vec::new();
        for (row, reason, signed) in pending {
            let id = store::new_id(self.entropy());
            tx.execute(
                "INSERT INTO commerce_reconciliation_exceptions
                    (id, run_id, provider_ref, local_kind, local_id, amount_minor, currency,
                     reason, status, created_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'open', ?9)",
                params![
                    id,
                    run_id,
                    row.provider_ref,
                    row.kind.as_str(),
                    row.local_id,
                    signed,
                    row.currency.as_str(),
                    reason,
                    now
                ],
            )?;
            exceptions.push(load_exception(tx, &id)?.ok_or(CommerceError::NotFound)?);
        }
        Ok(exceptions)
    }

    /// 列出某次对账的差异。
    ///
    /// # Errors
    /// 存储失败。
    pub fn reconciliation_exceptions(&self, run_id: &str) -> Result<Vec<ReconciliationException>> {
        store::validate_id("run", run_id)?;
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id, run_id, provider_ref, local_kind, local_id, amount_minor, currency,
                    reason, status, resolved_by, approval_ref, journal_key, created_at
             FROM commerce_reconciliation_exceptions
             WHERE run_id = ?1 ORDER BY created_at ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![run_id], scan_exception)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(build_exception(row?)?);
        }
        Ok(items)
    }

    /// 审批并挂账一条差异。补账本身是不可变分录，不删除任何历史。
    ///
    /// # Errors
    /// 差异不存在/已处理、缺少审批引用、参数非法或存储失败。
    pub fn resolve_exception(
        &self,
        approver: &str,
        exception_id: &str,
        approval_ref: &str,
        business_key: &str,
    ) -> Result<ReconciliationException> {
        store::validate_id("approver", approver)?;
        store::validate_key(approval_ref)?;
        store::validate_key(business_key)?;
        let now = self.now();
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exception = load_exception(&tx, exception_id)?.ok_or(CommerceError::NotFound)?;
        if exception.status != "open" {
            return Err(CommerceError::Conflict("exception already resolved".into()));
        }
        let currency = exception.amount.currency();
        let external = store::ensure_external(
            &tx,
            self.provider_name(),
            currency,
            self.config.fund_class,
            now,
        )?;
        let suspense = store::ensure_suspense(&tx, currency, self.config.fund_class, now)?;
        let amount = exception.amount.minor();
        if amount == 0 {
            return Err(CommerceError::BadInput("exception has no amount".into()));
        }
        let mut lines = if amount > 0 {
            vec![
                PostingLine::debit(external, amount),
                PostingLine::credit(suspense, amount),
            ]
        } else {
            vec![
                PostingLine::debit(suspense, -amount),
                PostingLine::credit(external, -amount),
            ]
        };
        lines.retain(|line| line.amount != 0);
        let request = PostingRequest::new(
            format!("recon:{exception_id}:{business_key}"),
            "reconciliation.adjustment",
            currency,
            lines,
        )
        .with_memo(format!("approval {approval_ref}"));
        let posted = wxlike_ledger::post_in(&tx, &request, now)?;
        tx.execute(
            "UPDATE commerce_reconciliation_exceptions
             SET status = 'resolved', resolved_by = ?1, approval_ref = ?2, journal_key = ?3
             WHERE id = ?4 AND status = 'open'",
            params![approver, approval_ref, posted.id, exception_id],
        )?;
        let updated = load_exception(&tx, exception_id)?.ok_or(CommerceError::NotFound)?;
        tx.commit()?;
        Ok(updated)
    }
}

/// 对账时的匹配行：差异挂账前的中间表示。
#[derive(Clone)]
struct ProviderMatchRow {
    provider_ref: String,
    kind: StatementKind,
    currency: Currency,
    local_id: String,
}

/// 以"外部世界账户"视角给差异带上符号：收款为正、出款为负。
fn external_side(kind: StatementKind, minor: i64, from_provider: bool) -> i64 {
    match kind {
        StatementKind::Payment => {
            if from_provider {
                minor
            } else {
                -minor
            }
        }
        StatementKind::Refund | StatementKind::Payout => {
            if from_provider {
                -minor
            } else {
                minor
            }
        }
    }
}

/// 供应商对账单逐行与本地匹配：金额不符、供应商单边都进差异队列。
fn match_provider_rows(
    provider_rows: &[crate::ports::ProviderStatementRow],
    local: &mut Vec<LocalStatementRow>,
    pending: &mut Vec<(ProviderMatchRow, String, i64)>,
    checked: &mut usize,
) {
    for row in provider_rows {
        if !row.amount.is_positive() {
            continue;
        }
        *checked += 1;
        let Some(index) = local.iter().position(|candidate| {
            candidate.kind == row.kind
                && candidate.provider_ref == row.provider_ref
                && candidate.currency == row.amount.currency()
        }) else {
            pending.push((
                ProviderMatchRow {
                    provider_ref: row.provider_ref.clone(),
                    kind: row.kind,
                    currency: row.amount.currency(),
                    local_id: String::new(),
                },
                "provider_only".to_string(),
                external_side(row.kind, row.amount.minor(), true),
            ));
            continue;
        };
        let candidate = local.remove(index);
        let delta = row.amount.minor() - candidate.amount_minor;
        if delta == 0 {
            continue;
        }
        pending.push((
            ProviderMatchRow {
                provider_ref: row.provider_ref.clone(),
                kind: row.kind,
                currency: row.amount.currency(),
                local_id: candidate.local_id,
            },
            format!(
                "amount_mismatch: provider {} local {}",
                row.amount.minor(),
                candidate.amount_minor
            ),
            external_side(row.kind, delta, true),
        ));
    }
}

/// 本地有、供应商没有的差异（退款/出款侧方向相反）。
fn push_local_only(
    local: Vec<LocalStatementRow>,
    pending: &mut Vec<(ProviderMatchRow, String, i64)>,
) {
    for row in local {
        pending.push((
            ProviderMatchRow {
                provider_ref: row.provider_ref.clone(),
                kind: row.kind,
                currency: row.currency,
                local_id: row.local_id,
            },
            "local_only".to_string(),
            external_side(row.kind, row.amount_minor, false),
        ));
    }
}

fn load_exception(conn: &Connection, id: &str) -> Result<Option<ReconciliationException>> {
    let raw = conn
        .query_row(
            "SELECT id, run_id, provider_ref, local_kind, local_id, amount_minor, currency,
                    reason, status, resolved_by, approval_ref, journal_key, created_at
             FROM commerce_reconciliation_exceptions WHERE id = ?1",
            params![id],
            scan_exception,
        )
        .optional()?;
    raw.map(build_exception).transpose()
}

struct RawException {
    id: String,
    run_id: String,
    provider_ref: String,
    local_kind: String,
    local_id: String,
    amount_minor: i64,
    currency: String,
    reason: String,
    status: String,
    resolved_by: Option<String>,
    approval_ref: Option<String>,
    journal_key: Option<String>,
    created_at: i64,
}

fn scan_exception(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawException> {
    Ok(RawException {
        id: r.get(0)?,
        run_id: r.get(1)?,
        provider_ref: r.get(2)?,
        local_kind: r.get(3)?,
        local_id: r.get(4)?,
        amount_minor: r.get(5)?,
        currency: r.get(6)?,
        reason: r.get(7)?,
        status: r.get(8)?,
        resolved_by: r.get(9)?,
        approval_ref: r.get(10)?,
        journal_key: r.get("journal_key")?,
        created_at: r.get("created_at")?,
    })
}

fn build_exception(raw: RawException) -> Result<ReconciliationException> {
    Ok(ReconciliationException {
        id: raw.id,
        run_id: raw.run_id,
        provider_ref: raw.provider_ref,
        local_kind: raw.local_kind,
        local_id: raw.local_id,
        amount: Money::from_minor(raw.amount_minor, Currency::parse(&raw.currency)?),
        reason: raw.reason,
        status: raw.status,
        resolved_by: raw.resolved_by,
        approval_ref: raw.approval_ref,
        journal_key: raw.journal_key,
        created_at: raw.created_at,
    })
}

struct LocalStatementRow {
    provider_ref: String,
    kind: StatementKind,
    amount_minor: i64,
    currency: Currency,
    local_id: String,
}

/// 已成功支付、已成功退款与已到账提现的本地对账视图。
fn local_statement_rows(commerce: &Commerce) -> Result<Vec<LocalStatementRow>> {
    const PAYMENT_SQL: &str = "SELECT id, provider_ref, amount_minor, currency
         FROM commerce_payment_intents
         WHERE provider_ref IS NOT NULL
           AND status IN ('succeeded', 'partially_refunded', 'refunded')";
    const REFUND_SQL: &str = "SELECT r.id, i.provider_ref, r.amount_minor, r.currency
         FROM commerce_refunds r
         JOIN commerce_payment_intents i ON i.id = r.intent_id
         WHERE r.status = 'succeeded' AND i.provider_ref IS NOT NULL";
    const PAYOUT_SQL: &str = "SELECT id, provider_ref, amount_minor, currency
         FROM commerce_withdrawals
         WHERE status = 'paid' AND provider_ref IS NOT NULL";
    let conn = commerce.lock();
    let mut rows = Vec::new();
    collect_statement(&conn, PAYMENT_SQL, StatementKind::Payment, &mut rows)?;
    collect_statement(&conn, REFUND_SQL, StatementKind::Refund, &mut rows)?;
    collect_statement(&conn, PAYOUT_SQL, StatementKind::Payout, &mut rows)?;
    Ok(rows)
}

/// 按 `(local_id, provider_ref, amount, currency)` 四列收集一类本地流水。
fn collect_statement(
    conn: &Connection,
    sql: &str,
    kind: StatementKind,
    rows: &mut Vec<LocalStatementRow>,
) -> Result<()> {
    let mut stmt = conn.prepare(sql)?;
    let mapped = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    for row in mapped {
        let (id, reference, amount, currency) = row?;
        rows.push(LocalStatementRow {
            provider_ref: reference,
            kind,
            amount_minor: amount,
            currency: Currency::parse(&currency)?,
            local_id: id,
        });
    }
    Ok(())
}
