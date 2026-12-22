//! PostgreSQL 对账域实现（#684 3B-1d）：本地流水视图、供应商流水匹配与差异挂账。
//!
//! 从 `pg/settlement.rs` 拆出以守住 1200 行巨石红线；逻辑与拆分前逐字一致。

use sqlx::Row;
use wxlike_ledger::Money;

use crate::ports::{map_provider, ProviderStatementRow, StatementKind};
use crate::settlement::{ReconciliationException, ReconciliationReport};
use crate::store;
use crate::Commerce;

use super::*;

impl PgBackend {
    pub(crate) fn recon_run(&self, commerce: &Commerce) -> Result<ReconciliationReport> {
        // 供应商网络调用在事务之外。
        let provider_rows = commerce.ports.provider.statement().map_err(map_provider)?;
        let mut local = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            local_statement_rows_pg(&mut conn).await
        })?;
        let mut checked = 0usize;
        let mut pending: Vec<(ProviderMatchRowPg, String, i64)> = Vec::new();
        match_provider_rows_pg(&provider_rows, &mut local, &mut pending, &mut checked)?;
        push_local_only_pg(local, &mut pending)?;
        let run_id = store::new_id(commerce.entropy());
        let now = commerce.now();
        let exceptions = self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let mut exceptions = Vec::new();
            for (row, reason, signed) in &pending {
                let id = store::new_id(commerce.entropy());
                sqlx::query(
                    "INSERT INTO commerce_reconciliation_exceptions
                        (id, run_id, provider_ref, local_kind, local_id, amount_minor, currency,
                         reason, status, created_at)
                     VALUES($1, $2, $3, $4, $5, $6, $7, $8, 'open', $9)",
                )
                .bind(&id)
                .bind(&run_id)
                .bind(&row.provider_ref)
                .bind(row.kind.as_str())
                .bind(&row.local_id)
                .bind(*signed)
                .bind(row.currency.as_str())
                .bind(reason)
                .bind(now)
                .execute(&mut *tx)
                .await?;
                exceptions.push(
                    load_exception_pg(&mut tx, &id)
                        .await?
                        .ok_or(CommerceError::NotFound)?,
                );
            }
            tx.commit().await?;
            Ok(exceptions)
        })?;
        Ok(ReconciliationReport {
            run_id,
            checked,
            exceptions,
        })
    }

    /// 列出某次对账的差异。
    pub(crate) fn recon_exceptions(&self, run_id: &str) -> Result<Vec<ReconciliationException>> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let rows = sqlx::query(
                "SELECT id, run_id, provider_ref, local_kind, local_id, amount_minor, currency,
                        reason, status, resolved_by, approval_ref, journal_key, created_at
                 FROM commerce_reconciliation_exceptions
                 WHERE run_id = $1 ORDER BY created_at ASC, id ASC",
            )
            .bind(run_id)
            .fetch_all(&mut *conn)
            .await?;
            let mut items = Vec::new();
            for row in &rows {
                items.push(build_exception_pg(row)?);
            }
            Ok(items)
        })
    }

    /// 审批并挂账一条差异。补账本身是不可变分录，不删除任何历史。
    pub(crate) fn recon_resolve(
        &self,
        commerce: &Commerce,
        approver: &str,
        exception_id: &str,
        approval_ref: &str,
        business_key: &str,
    ) -> Result<ReconciliationException> {
        let now = commerce.now();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let exception = load_exception_pg(&mut tx, exception_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if exception.status != "open" {
                return Err(CommerceError::Conflict("exception already resolved".into()));
            }
            let currency = exception.amount.currency();
            let external = ensure_external_pg(
                &mut tx,
                commerce.provider_name(),
                currency,
                commerce.config.fund_class,
                now,
            )
            .await?;
            let suspense =
                ensure_suspense_pg(&mut tx, currency, commerce.config.fund_class, now).await?;
            let amount = exception.amount.minor();
            if amount == 0 {
                return Err(CommerceError::BadInput("exception has no amount".into()));
            }
            let mut lines = adjustment_posting_lines_pg(&external, &suspense, amount)?;
            lines.retain(|line| line.amount != 0);
            let request = PostingRequest::new(
                format!("recon:{exception_id}:{business_key}"),
                "reconciliation.adjustment",
                currency,
                lines,
            )
            .with_memo(format!("approval {approval_ref}"));
            let digest = wxlike_ledger::request_digest(&request)?;
            let input = posting_input(&request);
            let posted = wxlike_ledger::pg_tx::post_checked(&mut tx, &input, now, &digest).await?;
            let changed = sqlx::query(
                "UPDATE commerce_reconciliation_exceptions
                 SET status = 'resolved', resolved_by = $1, approval_ref = $2, journal_key = $3
                 WHERE id = $4 AND status = 'open'",
            )
            .bind(approver)
            .bind(approval_ref)
            .bind(&posted.transaction.id)
            .bind(exception_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if changed != 1 {
                // 并发 resolve 只能有一个赢家；落败方回滚刚写入的分录。
                return Err(CommerceError::Conflict(
                    "exception already resolved".into(),
                ));
            }
            let updated = load_exception_pg(&mut tx, exception_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }
}

// ─────────────────────────────────────────────────────────────────────────
// 对账：行映射、本地流水视图与纯匹配逻辑
// ─────────────────────────────────────────────────────────────────────────

async fn load_exception_pg(
    conn: &mut PgConnection,
    id: &str,
) -> Result<Option<ReconciliationException>> {
    let row = sqlx::query(
        "SELECT id, run_id, provider_ref, local_kind, local_id, amount_minor, currency,
                reason, status, resolved_by, approval_ref, journal_key, created_at
         FROM commerce_reconciliation_exceptions WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(build_exception_pg(&row)?))
}

fn build_exception_pg(row: &sqlx::postgres::PgRow) -> Result<ReconciliationException> {
    let amount_minor: i64 = row.get(5);
    let currency: String = row.get(6);
    Ok(ReconciliationException {
        id: row.get(0),
        run_id: row.get(1),
        provider_ref: row.get(2),
        local_kind: row.get(3),
        local_id: row.get(4),
        amount: Money::from_minor(amount_minor, Currency::parse(&currency)?),
        reason: row.get(7),
        status: row.get(8),
        resolved_by: row.get(9),
        approval_ref: row.get(10),
        journal_key: row.get(11),
        created_at: row.get(12),
    })
}

struct LocalStatementRowPg {
    provider_ref: String,
    kind: StatementKind,
    amount_minor: i64,
    currency: Currency,
    local_id: String,
}

/// 已成功支付、已成功退款与已到账提现的本地对账视图。
async fn local_statement_rows_pg(conn: &mut PgConnection) -> Result<Vec<LocalStatementRowPg>> {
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
    let mut rows = Vec::new();
    collect_statement_pg(conn, PAYMENT_SQL, StatementKind::Payment, &mut rows).await?;
    collect_statement_pg(conn, REFUND_SQL, StatementKind::Refund, &mut rows).await?;
    collect_statement_pg(conn, PAYOUT_SQL, StatementKind::Payout, &mut rows).await?;
    Ok(rows)
}

/// 按 `(local_id, provider_ref, amount, currency)` 四列收集一类本地流水。
async fn collect_statement_pg(
    conn: &mut PgConnection,
    sql: &str,
    kind: StatementKind,
    rows: &mut Vec<LocalStatementRowPg>,
) -> Result<()> {
    let fetched = sqlx::query(sqlx::AssertSqlSafe(sql.to_string()))
        .fetch_all(&mut *conn)
        .await?;
    for row in &fetched {
        let currency: String = row.get(3);
        rows.push(LocalStatementRowPg {
            provider_ref: row.get(1),
            kind,
            amount_minor: row.get(2),
            currency: Currency::parse(&currency)?,
            local_id: row.get(0),
        });
    }
    Ok(())
}

/// 对账时的匹配行：差异挂账前的中间表示。
#[derive(Clone)]
struct ProviderMatchRowPg {
    provider_ref: String,
    kind: StatementKind,
    currency: Currency,
    local_id: String,
}

/// 按差异符号构造补账分录：正差借外部/贷暂收，负差取反后借暂收/贷外部；
/// `i64::MIN` 取负溢出时 fail-closed。
fn adjustment_posting_lines_pg(
    external: &str,
    suspense: &str,
    amount: i64,
) -> Result<Vec<PostingLine>> {
    if amount > 0 {
        return Ok(vec![
            PostingLine::debit(external, amount),
            PostingLine::credit(suspense, amount),
        ]);
    }
    let magnitude = amount.checked_neg().ok_or(CommerceError::AmountTooLarge)?;
    Ok(vec![
        PostingLine::debit(suspense, magnitude),
        PostingLine::credit(external, magnitude),
    ])
}

/// 以"外部世界账户"视角给差异带上符号：收款为正、出款为负。
/// 取负遇到 `i64::MIN` 时返回 [`CommerceError::AmountTooLarge`]，绝不回绕。
fn external_side_pg(kind: StatementKind, minor: i64, from_provider: bool) -> Result<i64> {
    let negate = |value: i64| value.checked_neg().ok_or(CommerceError::AmountTooLarge);
    match kind {
        StatementKind::Payment => {
            if from_provider {
                Ok(minor)
            } else {
                negate(minor)
            }
        }
        StatementKind::Refund | StatementKind::Payout => {
            if from_provider {
                negate(minor)
            } else {
                Ok(minor)
            }
        }
    }
}

/// 供应商对账单逐行与本地匹配：金额不符、供应商单边都进差异队列。
fn match_provider_rows_pg(
    provider_rows: &[ProviderStatementRow],
    local: &mut Vec<LocalStatementRowPg>,
    pending: &mut Vec<(ProviderMatchRowPg, String, i64)>,
    checked: &mut usize,
) -> Result<()> {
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
                ProviderMatchRowPg {
                    provider_ref: row.provider_ref.clone(),
                    kind: row.kind,
                    currency: row.amount.currency(),
                    local_id: String::new(),
                },
                "provider_only".to_string(),
                external_side_pg(row.kind, row.amount.minor(), true)?,
            ));
            continue;
        };
        let candidate = local.remove(index);
        let delta = row
            .amount
            .minor()
            .checked_sub(candidate.amount_minor)
            .ok_or(CommerceError::AmountTooLarge)?;
        if delta == 0 {
            continue;
        }
        pending.push((
            ProviderMatchRowPg {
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
            external_side_pg(row.kind, delta, true)?,
        ));
    }
    Ok(())
}

/// 本地有、供应商没有的差异（退款/出款侧方向相反）。
fn push_local_only_pg(
    local: Vec<LocalStatementRowPg>,
    pending: &mut Vec<(ProviderMatchRowPg, String, i64)>,
) -> Result<()> {
    for row in local {
        pending.push((
            ProviderMatchRowPg {
                provider_ref: row.provider_ref.clone(),
                kind: row.kind,
                currency: row.currency,
                local_id: row.local_id,
            },
            "local_only".to_string(),
            external_side_pg(row.kind, row.amount_minor, false)?,
        ));
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────
// 共享 PG 账户 / outbox 辅助（与 SQLite store::ensure_* / store::emit 同口径）
// ─────────────────────────────────────────────────────────────────────────

/// 幂等建外部世界账户（与 SQLite `store::ensure_external` 同参数）。
pub(super) async fn ensure_external_pg(
    conn: &mut PgConnection,
    provider: &str,
    currency: Currency,
    fund_class: FundClass,
    now: i64,
) -> Result<String> {
    let name = store::external_account(provider, currency);
    wxlike_ledger::pg_tx::create_account(
        conn,
        &name,
        wxlike_ledger::AccountType::Revenue.as_str(),
        currency.as_str(),
        fund_class.as_str(),
        "",
        now,
    )
    .await?;
    Ok(name)
}

/// 幂等建对账暂收账户（与 SQLite `store::ensure_suspense` 同参数）。
async fn ensure_suspense_pg(
    conn: &mut PgConnection,
    currency: Currency,
    fund_class: FundClass,
    now: i64,
) -> Result<String> {
    let name = format!("reconciliation:suspense:{currency}");
    wxlike_ledger::pg_tx::create_account(
        conn,
        &name,
        wxlike_ledger::AccountType::Revenue.as_str(),
        currency.as_str(),
        fund_class.as_str(),
        "",
        now,
    )
    .await?;
    Ok(name)
}

/// 写 outbox 事件（与 SQLite `store::emit` 同列同载荷）。
pub(super) async fn emit_outbox_pg(
    conn: &mut PgConnection,
    entropy: &dyn Entropy,
    event_type: &str,
    aggregate_id: &str,
    payload: &serde_json::Value,
    now: i64,
) -> Result<String> {
    let event_id = store::new_id(entropy);
    sqlx::query(
        "INSERT INTO commerce_outbox
            (event_id, aggregate_id, event_type, payload_json, created_at)
         VALUES($1, $2, $3, $4, $5)",
    )
    .bind(&event_id)
    .bind(aggregate_id)
    .bind(event_type)
    .bind(payload.to_string())
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(event_id)
}
