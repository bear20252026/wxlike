//! PG 域实现（#684 3B-1d）：充值、提现、退款与对账。
//!
//! 与 SQLite 版 `crate::settlement` 逐方法等价：
//! * commerce_* 业务表与 `wxlike_ledger::pg_tx` 共用同一个 `sqlx::Transaction`，
//!   业务记录与 ledger 分录/冻结原子提交；
//! * 供应商网络调用（refund/payout/statement）一律在事务之外，绝不持 tx 调 provider；
//! * 多阶段编排（退款/提现：先冻结 → 供应商 → 成功 capture / 拒绝 release）逐语句
//!   搬用 SQLite 状态机与幂等键，条件 UPDATE 的 `rows_affected` 做 CAS 权威认领。

use sqlx::Row;
use wxlike_ledger::Money;

use crate::payments::{IntentDirection, IntentStatus, PaymentTicket};
use crate::ports::{
    map_provider, Entropy, ProviderError, ProviderPayoutStatus, ProviderStatementRow, StatementKind,
};
use crate::settlement::{
    ReconciliationException, ReconciliationReport, Refund, RefundStatus, Topup, TopupStatus,
    Withdrawal, WithdrawalStatus,
};
use crate::Commerce;

use super::*;

impl PgBackend {
    // ─────────────────────────────────────────────────────────────────────
    // 充值（topup）
    // ─────────────────────────────────────────────────────────────────────

    /// 创建充值单：内部生成对本人收款的支付意图（与 SQLite `create_topup` 同序）。
    pub(crate) fn topup_create(
        &self,
        commerce: &Commerce,
        actor: &str,
        amount: Money,
        business_key: &str,
    ) -> Result<(Topup, PaymentTicket)> {
        let intent_key = format!("topup:{business_key}");
        let (intent, ticket) = commerce.create_payment_intent(
            IntentDirection::Topup,
            actor,
            actor,
            amount,
            &intent_key,
        )?;
        let digest = topup_digest_pg(
            actor,
            amount.minor(),
            amount.currency().as_str(),
            &intent.id,
        );
        let scoped_key = format!("topup:{business_key}");
        let now = commerce.now();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            if let Some((existing_digest, existing)) =
                load_topup_by_key_pg(&mut tx, &scoped_key).await?
            {
                if existing_digest != digest {
                    return Err(CommerceError::IdempotencyConflict);
                }
                return Ok((existing, ticket.clone()));
            }
            let id = store::new_id(commerce.entropy());
            let status = map_intent_status_pg(intent.status);
            sqlx::query(
                "INSERT INTO commerce_topups
                    (id, business_key, actor_id, intent_id, amount_minor, currency, status,
                     provider_ref, created_at, updated_at)
                 VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)",
            )
            .bind(&id)
            .bind(&scoped_key)
            .bind(actor)
            .bind(&intent.id)
            .bind(amount.minor())
            .bind(amount.currency().as_str())
            .bind(status.as_str())
            .bind(intent.provider_ref.clone())
            .bind(now)
            .execute(&mut *tx)
            .await?;
            let topup = load_topup_pg(&mut tx, &id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok((topup, ticket.clone()))
        })
    }

    /// 查充值单。
    pub(crate) fn topup_get(&self, actor: &str, topup_id: &str) -> Result<Topup> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let topup = load_topup_pg(&mut conn, topup_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if topup.actor_id != actor {
                return Err(CommerceError::Forbidden);
            }
            Ok(topup)
        })
    }

    /// 以支付意图的真实状态刷新充值单。
    pub(crate) fn topup_confirm(
        &self,
        commerce: &Commerce,
        actor: &str,
        topup_id: &str,
    ) -> Result<Topup> {
        let topup = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            load_topup_pg(&mut conn, topup_id)
                .await?
                .ok_or(CommerceError::NotFound)
        })?;
        if topup.actor_id != actor {
            return Err(CommerceError::Forbidden);
        }
        let intent = commerce.payment_intent(actor, &topup.intent_id)?;
        let status = map_intent_status_pg(intent.status);
        let now = commerce.now();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            sqlx::query(
                "UPDATE commerce_topups
                 SET status = $1, provider_ref = COALESCE($2, provider_ref), updated_at = $3
                 WHERE id = $4",
            )
            .bind(status.as_str())
            .bind(intent.provider_ref.clone())
            .bind(now)
            .bind(topup_id)
            .execute(&mut *tx)
            .await?;
            let updated = load_topup_pg(&mut tx, topup_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }

    // ─────────────────────────────────────────────────────────────────────
    // 退款（refund）
    // ─────────────────────────────────────────────────────────────────────

    /// 发起退款：冻结收款方余额 → 供应商退款 → 成功才入账。
    pub(crate) fn refund_request(
        &self,
        commerce: &Commerce,
        actor: &str,
        intent_id: &str,
        amount: Money,
        business_key: &str,
    ) -> Result<Refund> {
        let digest = refund_digest_pg(intent_id, actor, amount.minor(), amount.currency().as_str());
        let now = commerce.now();
        let (refund, created) = self.block_on(async {
            self.refund_insert(
                commerce,
                intent_id,
                business_key,
                &digest,
                actor,
                amount,
                now,
            )
            .await
        })?;
        if !created {
            // 同参重放只回放现状；供应商退款由 refresh_refund 显式重试。
            return Ok(refund);
        }
        self.refund_dispatch(commerce, &refund)
    }

    /// 幂等创建退款单：冻结收款方钱包，同事务提交业务记录与 hold。
    async fn refund_insert(
        &self,
        commerce: &Commerce,
        intent_id: &str,
        business_key: &str,
        digest: &str,
        actor: &str,
        amount: Money,
        now: i64,
    ) -> Result<(Refund, bool)> {
        let mut tx = self.pool.begin().await?;
        if let Some(existing) =
            store::replay(load_refund_by_key_pg(&mut tx, business_key).await?, digest)?
        {
            return Ok((existing, false));
        }
        let intent = load_intent_row_pg(&mut tx, intent_id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        // 在途（processing）退款行已冻结收款方余额但尚未计入 refunded_minor，
        // 必须与已成功退款一起占用额度，否则不同 business_key 的并发退款会双双
        // 通过额度检查、重复外部退款。
        let processing = processing_refunded_pg(&mut tx, intent_id).await?;
        ensure_refundable_pg(&intent, actor, amount, processing)?;
        let id = store::new_id(commerce.entropy());
        let hold_key = format!("refund:{id}:hold");
        let wallet = ensure_wallet(
            &mut tx,
            &intent.payee_id,
            amount.currency(),
            commerce.config.fund_class,
            now,
        )
        .await?;
        let hold_digest = wxlike_ledger::request_digest_hex(&[
            "hold",
            &wallet,
            amount.currency().as_str(),
            &amount.minor().to_string(),
        ]);
        wxlike_ledger::pg_tx::hold(
            &mut tx,
            &hold_key,
            &wallet,
            amount.minor(),
            amount.currency().as_str(),
            now,
            &hold_digest,
        )
        .await
        .map_err(store::map_ledger)?;
        sqlx::query(
            "INSERT INTO commerce_refunds
                (id, business_key, intent_id, actor_id, amount_minor, currency, status,
                 hold_key, provider_ref, created_at, updated_at)
             VALUES($1, $2, $3, $4, $5, $6, 'processing', $7, NULL, $8, $8)",
        )
        .bind(&id)
        .bind(business_key)
        .bind(intent_id)
        .bind(actor)
        .bind(amount.minor())
        .bind(amount.currency().as_str())
        .bind(&hold_key)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let refund = load_refund_pg(&mut tx, &id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        tx.commit().await?;
        Ok((refund, true))
    }

    /// 用同一幂等键重试供应商退款。
    pub(crate) fn refund_refresh(
        &self,
        commerce: &Commerce,
        actor: &str,
        refund_id: &str,
    ) -> Result<Refund> {
        let current = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let refund = load_refund_pg(&mut conn, refund_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if refund.actor_id != actor {
                return Err(CommerceError::Forbidden);
            }
            Ok(refund)
        })?;
        if current.status != RefundStatus::Processing {
            return Ok(current);
        }
        self.refund_dispatch(commerce, &current)
    }

    /// 供应商退款网络调用（事务之外）；成功走 capture，明确拒绝走同事务回滚。
    fn refund_dispatch(&self, commerce: &Commerce, refund: &Refund) -> Result<Refund> {
        let intent = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            load_intent_row_pg(&mut conn, &refund.intent_id)
                .await?
                .ok_or(CommerceError::NotFound)
        })?;
        let Some(provider_ref) = intent.provider_ref else {
            return Err(CommerceError::ProviderNotConfigured);
        };
        let request = crate::ports::ProviderRefundRequest {
            idempotency_key: format!("refund:{}", refund.id),
            provider_ref,
            amount: refund.amount,
        };
        match commerce.ports.provider.refund(&request) {
            Ok(result) => {
                if result.refunded != refund.amount {
                    return Err(CommerceError::BadInput(
                        "provider refunded amount mismatch".into(),
                    ));
                }
                self.refund_apply(commerce, &refund.id)
            }
            Err(error) => {
                if error == ProviderError::Rejected {
                    // 退款单状态更新与账本冻结释放必须在同一事务内提交（#669 #18）。
                    let now = commerce.now();
                    self.block_on(async { self.refund_release_reject(&refund.id, now).await })?;
                }
                Err(map_provider(error))
            }
        }
    }

    /// 供应商拒绝后的回滚：processing -> failed 并释放预占冻结（同一事务）。
    async fn refund_release_reject(&self, refund_id: &str, now: i64) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let changed = sqlx::query(
            "UPDATE commerce_refunds SET status = 'failed', updated_at = $1
             WHERE id = $2 AND status = 'processing'",
        )
        .bind(now)
        .bind(refund_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed != 1 {
            // 已 succeeded/failed：hold 要么已 capture，要么已释放，不再触碰账本；
            // 0 行是幂等重放的正常结果。
            tx.commit().await?;
            return Ok(());
        }
        wxlike_ledger::pg_tx::release_hold(&mut tx, &format!("refund:{refund_id}:hold"), now)
            .await
            .map_err(store::map_ledger)?;
        tx.commit().await?;
        Ok(())
    }

    /// 退款成功入账：capture hold、条件递增意图已退金额、写 outbox。
    fn refund_apply(&self, commerce: &Commerce, refund_id: &str) -> Result<Refund> {
        let now = commerce.now();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let refund = load_refund_pg(&mut tx, refund_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if refund.status == RefundStatus::Succeeded {
                return Ok(refund);
            }
            if refund.status != RefundStatus::Processing {
                // 失败/其它终态的退款单不能被外部成功回调重新翻成 succeeded。
                return Err(CommerceError::IllegalTransition(
                    "refund is not processing".into(),
                ));
            }
            let intent = load_intent_row_pg(&mut tx, &refund.intent_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            let Some(provider_ref) = intent.provider_ref.clone() else {
                return Err(CommerceError::ProviderNotConfigured);
            };
            refund_capture_pg(&mut tx, commerce, &refund, &intent, &provider_ref, now).await?;
            update_intent_after_refund_pg(&mut tx, &intent, refund.amount.minor(), now).await?;
            emit_outbox_pg(
                &mut tx,
                commerce.entropy(),
                "payment.refunded",
                &intent.id,
                &serde_json::json!({
                    "intent_id": intent.id,
                    "refund_id": refund_id,
                    "amount_minor": refund.amount.minor().to_string(),
                }),
                now,
            )
            .await?;
            let updated = load_refund_pg(&mut tx, refund_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }

    // ─────────────────────────────────────────────────────────────────────
    // 提现（withdrawal）
    // ─────────────────────────────────────────────────────────────────────

    /// 发起提现：冻结 → 供应商出款 → 到账才入账。
    pub(crate) fn withdrawal_request(
        &self,
        commerce: &Commerce,
        actor: &str,
        amount: Money,
        account_ref: &str,
        business_key: &str,
    ) -> Result<Withdrawal> {
        let digest = withdrawal_digest_pg(
            actor,
            account_ref,
            amount.minor(),
            amount.currency().as_str(),
        );
        let now = commerce.now();
        let (withdrawal, created) = self.block_on(async {
            self.withdrawal_insert(
                commerce,
                business_key,
                &digest,
                actor,
                amount,
                account_ref,
                now,
            )
            .await
        })?;
        if !created {
            // 同参重放只回放现状；供应商出款由 refresh_withdrawal 显式推进。
            return Ok(withdrawal);
        }
        let request = crate::ports::ProviderPayoutRequest {
            idempotency_key: format!("withdrawal:{}", withdrawal.id),
            amount: withdrawal.amount,
            account_ref: withdrawal.account_ref.clone(),
        };
        match commerce.ports.provider.payout(&request) {
            Ok(payout) => self.withdrawal_apply(
                commerce,
                &withdrawal.id,
                payout.status,
                &payout.provider_ref,
            ),
            Err(error) => self.withdrawal_payout_rejected(commerce, &withdrawal, error),
        }
    }

    /// 幂等创建提现单并冻结资金（同事务提交业务记录与 hold）。
    async fn withdrawal_insert(
        &self,
        commerce: &Commerce,
        business_key: &str,
        digest: &str,
        actor: &str,
        amount: Money,
        account_ref: &str,
        now: i64,
    ) -> Result<(Withdrawal, bool)> {
        let mut tx = self.pool.begin().await?;
        if let Some(existing) = store::replay(
            load_withdrawal_by_key_pg(&mut tx, business_key).await?,
            digest,
        )? {
            return Ok((existing, false));
        }
        let id = store::new_id(commerce.entropy());
        let hold_key = format!("withdrawal:{id}:hold");
        let wallet = ensure_wallet(
            &mut tx,
            actor,
            amount.currency(),
            commerce.config.fund_class,
            now,
        )
        .await?;
        let hold_digest = wxlike_ledger::request_digest_hex(&[
            "hold",
            &wallet,
            amount.currency().as_str(),
            &amount.minor().to_string(),
        ]);
        wxlike_ledger::pg_tx::hold(
            &mut tx,
            &hold_key,
            &wallet,
            amount.minor(),
            amount.currency().as_str(),
            now,
            &hold_digest,
        )
        .await
        .map_err(store::map_ledger)?;
        sqlx::query(
            "INSERT INTO commerce_withdrawals
                (id, business_key, actor_id, amount_minor, currency, status, hold_key,
                 provider_ref, account_ref, created_at, updated_at)
             VALUES($1, $2, $3, $4, $5, 'pending', $6, NULL, $7, $8, $8)",
        )
        .bind(&id)
        .bind(business_key)
        .bind(actor)
        .bind(amount.minor())
        .bind(amount.currency().as_str())
        .bind(&hold_key)
        .bind(account_ref)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let withdrawal = load_withdrawal_pg(&mut tx, &id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        tx.commit().await?;
        Ok((withdrawal, true))
    }

    /// 供应商拒绝立即解冻；超时等其他错误保持冻结、状态转处理中。
    fn withdrawal_payout_rejected(
        &self,
        commerce: &Commerce,
        withdrawal: &Withdrawal,
        error: ProviderError,
    ) -> Result<Withdrawal> {
        if error == ProviderError::Rejected {
            let now = commerce.now();
            self.block_on(async {
                let mut tx = self.pool.begin().await?;
                let current = load_withdrawal_pg(&mut tx, &withdrawal.id)
                    .await?
                    .ok_or(CommerceError::NotFound)?;
                match current.status {
                    WithdrawalStatus::Paid | WithdrawalStatus::Failed => {
                        // 并发已终态：保持现状，不释放、不覆盖。
                    }
                    WithdrawalStatus::Pending | WithdrawalStatus::Processing => {
                        wxlike_ledger::pg_tx::release_hold(
                            &mut tx,
                            &format!("withdrawal:{}:hold", withdrawal.id),
                            now,
                        )
                        .await?;
                        let changed = sqlx::query(
                            "UPDATE commerce_withdrawals
                             SET status = 'failed', updated_at = $1
                             WHERE id = $2 AND status IN ('pending', 'processing')",
                        )
                        .bind(now)
                        .bind(&withdrawal.id)
                        .execute(&mut *tx)
                        .await?
                        .rows_affected();
                        if changed != 1 {
                            return Err(CommerceError::Conflict(
                                "withdrawal transitioned concurrently".into(),
                            ));
                        }
                    }
                }
                tx.commit().await?;
                Ok(())
            })?;
        } else {
            // 超时等：保持冻结，仅 pending → processing，不覆盖已终态。
            let now = commerce.now();
            self.block_on(async {
                let mut conn = self.pool.acquire().await?;
                sqlx::query(
                    "UPDATE commerce_withdrawals SET status = 'processing', updated_at = $1
                     WHERE id = $2 AND status = 'pending'",
                )
                .bind(now)
                .bind(&withdrawal.id)
                .execute(&mut *conn)
                .await?;
                Ok(())
            })?;
        }
        Err(map_provider(error))
    }

    /// 查询提现单。
    pub(crate) fn withdrawal_get(&self, actor: &str, withdrawal_id: &str) -> Result<Withdrawal> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let withdrawal = load_withdrawal_pg(&mut conn, withdrawal_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if withdrawal.actor_id != actor {
                return Err(CommerceError::Forbidden);
            }
            Ok(withdrawal)
        })
    }

    /// 用同一幂等键重新查询/提交出款，解决超时后的未知状态。
    pub(crate) fn withdrawal_refresh(
        &self,
        commerce: &Commerce,
        actor: &str,
        withdrawal_id: &str,
    ) -> Result<Withdrawal> {
        let current = commerce.withdrawal(actor, withdrawal_id)?;
        if matches!(
            current.status,
            WithdrawalStatus::Paid | WithdrawalStatus::Failed
        ) {
            return Ok(current);
        }
        let request = crate::ports::ProviderPayoutRequest {
            idempotency_key: format!("withdrawal:{}", current.id),
            amount: current.amount,
            account_ref: current.account_ref.clone(),
        };
        match commerce.ports.provider.payout(&request) {
            Ok(payout) => {
                self.withdrawal_apply(commerce, &current.id, payout.status, &payout.provider_ref)
            }
            Err(error) => Err(map_provider(error)),
        }
    }

    /// 处理中提现批量重试（后台作业 `commerce.withdrawal.refresh`）。
    pub(crate) fn withdrawal_refresh_processing(&self, commerce: &Commerce) -> Result<usize> {
        let due = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            processing_withdrawals_pg(&mut conn).await
        })?;
        let mut advanced = 0usize;
        for (id, actor) in due {
            if self.withdrawal_refresh_advanced(commerce, &actor, &id) {
                advanced += 1;
            }
        }
        Ok(advanced)
    }

    /// 重试一笔；返回它是否推进到了终态（paid/failed）。
    fn withdrawal_refresh_advanced(&self, commerce: &Commerce, actor: &str, id: &str) -> bool {
        match self.withdrawal_refresh(commerce, actor, id) {
            Ok(withdrawal) => matches!(
                withdrawal.status,
                WithdrawalStatus::Paid | WithdrawalStatus::Failed
            ),
            // 仍未知：保持冻结与 processing，下一轮用同一幂等键再试。
            Err(_) => false,
        }
    }

    /// 供应商出款结果落账：Paid capture / Failed 释放 / Submitted 转处理中。
    fn withdrawal_apply(
        &self,
        commerce: &Commerce,
        withdrawal_id: &str,
        status: ProviderPayoutStatus,
        provider_ref: &str,
    ) -> Result<Withdrawal> {
        let now = commerce.now();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let withdrawal = load_withdrawal_pg(&mut tx, withdrawal_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if matches!(
                withdrawal.status,
                WithdrawalStatus::Paid | WithdrawalStatus::Failed
            ) {
                return Ok(withdrawal);
            }
            match status {
                ProviderPayoutStatus::Paid => {
                    withdrawal_capture_pg(&mut tx, commerce, &withdrawal, provider_ref, now)
                        .await?;
                }
                ProviderPayoutStatus::Failed => {
                    wxlike_ledger::pg_tx::release_hold(
                        &mut tx,
                        &format!("withdrawal:{withdrawal_id}:hold"),
                        now,
                    )
                    .await?;
                    let changed = sqlx::query(
                        "UPDATE commerce_withdrawals
                         SET status = 'failed', provider_ref = $1, updated_at = $2
                         WHERE id = $3 AND status IN ('pending', 'processing')",
                    )
                    .bind(provider_ref)
                    .bind(now)
                    .bind(withdrawal_id)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                    if changed != 1 {
                        return Err(CommerceError::Conflict(
                            "withdrawal is no longer pending/processing".into(),
                        ));
                    }
                }
                ProviderPayoutStatus::Submitted => {
                    let changed = sqlx::query(
                        "UPDATE commerce_withdrawals
                         SET status = 'processing', provider_ref = $1, updated_at = $2
                         WHERE id = $3 AND status IN ('pending', 'processing')",
                    )
                    .bind(provider_ref)
                    .bind(now)
                    .bind(withdrawal_id)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                    if changed != 1 {
                        return Err(CommerceError::Conflict(
                            "withdrawal is no longer pending/processing".into(),
                        ));
                    }
                }
            }
            let updated = load_withdrawal_pg(&mut tx, withdrawal_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }

    // ─────────────────────────────────────────────────────────────────────
    // 对账（reconciliation）
    // ─────────────────────────────────────────────────────────────────────

    /// 跑一次对账：以供应商对账单为准生成差异队列，不改任何账。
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
            sqlx::query(
                "UPDATE commerce_reconciliation_exceptions
                 SET status = 'resolved', resolved_by = $1, approval_ref = $2, journal_key = $3
                 WHERE id = $4 AND status = 'open'",
            )
            .bind(approver)
            .bind(approval_ref)
            .bind(&posted.transaction.id)
            .bind(exception_id)
            .execute(&mut *tx)
            .await?;
            let updated = load_exception_pg(&mut tx, exception_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }
}

// ─────────────────────────────────────────────────────────────────────────
// 充值 / 退款行映射与纯逻辑（逐字搬用 SQLite 源文件，仅换 PG 行读取）
// ─────────────────────────────────────────────────────────────────────────

fn topup_digest_pg(actor: &str, amount_minor: i64, currency: &str, intent_id: &str) -> String {
    store::digest_hex(&[actor, &amount_minor.to_string(), currency, intent_id])
}

fn map_intent_status_pg(status: IntentStatus) -> TopupStatus {
    match status {
        IntentStatus::PartiallyRefunded | IntentStatus::Refunded => IntentStatus::Succeeded,
        other => other,
    }
}

async fn load_topup_pg(conn: &mut PgConnection, id: &str) -> Result<Option<Topup>> {
    let row = sqlx::query(
        "SELECT id, actor_id, intent_id, amount_minor, currency, status, provider_ref,
                created_at, updated_at
         FROM commerce_topups WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(build_topup_pg(&row)?))
}

async fn load_topup_by_key_pg(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Option<(String, Topup)>> {
    let row = sqlx::query(
        "SELECT id, actor_id, intent_id, amount_minor, currency, status, provider_ref,
                created_at, updated_at
         FROM commerce_topups WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let actor_id: String = row.get(1);
    let intent_id: String = row.get(2);
    let amount_minor: i64 = row.get(3);
    let currency: String = row.get(4);
    let digest = topup_digest_pg(&actor_id, amount_minor, &currency, &intent_id);
    Ok(Some((digest, build_topup_pg(&row)?)))
}

fn build_topup_pg(row: &sqlx::postgres::PgRow) -> Result<Topup> {
    let amount_minor: i64 = row.get(3);
    let currency: String = row.get(4);
    let status: String = row.get(5);
    Ok(Topup {
        id: row.get(0),
        actor_id: row.get(1),
        intent_id: row.get(2),
        amount: Money::from_minor(amount_minor, Currency::parse(&currency)?),
        status: IntentStatus::parse(&status)
            .ok_or_else(|| CommerceError::BadInput("stored topup status".into()))?,
        provider_ref: row.get(6),
        created_at: row.get(7),
        updated_at: row.get(8),
    })
}

fn refund_digest_pg(intent_id: &str, actor: &str, amount_minor: i64, currency: &str) -> String {
    store::digest_hex(&[intent_id, actor, &amount_minor.to_string(), currency])
}

async fn load_refund_pg(conn: &mut PgConnection, id: &str) -> Result<Option<Refund>> {
    let row = sqlx::query(
        "SELECT id, intent_id, actor_id, amount_minor, currency, status, provider_ref,
                created_at, updated_at
         FROM commerce_refunds WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(build_refund_pg(&row)?))
}

async fn load_refund_by_key_pg(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Option<(String, Refund)>> {
    let row = sqlx::query(
        "SELECT id, intent_id, actor_id, amount_minor, currency, status, provider_ref,
                created_at, updated_at
         FROM commerce_refunds WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let intent_id: String = row.get(1);
    let actor_id: String = row.get(2);
    let amount_minor: i64 = row.get(3);
    let currency: String = row.get(4);
    let digest = refund_digest_pg(&intent_id, &actor_id, amount_minor, &currency);
    Ok(Some((digest, build_refund_pg(&row)?)))
}

fn build_refund_pg(row: &sqlx::postgres::PgRow) -> Result<Refund> {
    let amount_minor: i64 = row.get(3);
    let currency: String = row.get(4);
    let status: String = row.get(5);
    Ok(Refund {
        id: row.get(0),
        intent_id: row.get(1),
        actor_id: row.get(2),
        amount: Money::from_minor(amount_minor, Currency::parse(&currency)?),
        status: RefundStatus::parse(&status)?,
        provider_ref: row.get(6),
        created_at: row.get(7),
        updated_at: row.get(8),
    })
}

/// 汇总某意图下仍在途（processing）的退款金额；逐行 checked 求和，避免
/// PG `SUM` 整数溢出退化为 numeric。
async fn processing_refunded_pg(conn: &mut PgConnection, intent_id: &str) -> Result<i64> {
    let rows = sqlx::query(
        "SELECT amount_minor FROM commerce_refunds
         WHERE intent_id = $1 AND status = 'processing'",
    )
    .bind(intent_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut total = 0i64;
    for row in &rows {
        let amount: i64 = row.get(0);
        total = total
            .checked_add(amount)
            .ok_or(CommerceError::AmountTooLarge)?;
    }
    Ok(total)
}

/// 退款资格：金额不超可退（已成功退款 + 在途 processing 预占）、币种一致、
/// 意图已成功，且操作方是收款方（充值单退款则允许付款人本人）。
fn ensure_refundable_pg(
    intent: &RefundIntentRow,
    actor: &str,
    amount: Money,
    processing_minor: i64,
) -> Result<()> {
    let reserved = intent
        .refunded_minor
        .checked_add(processing_minor)
        .ok_or(CommerceError::AmountTooLarge)?;
    let refundable = intent
        .amount
        .minor()
        .checked_sub(reserved)
        .ok_or(CommerceError::AmountTooLarge)?;
    if refundable <= 0 || amount.minor() > refundable {
        return Err(CommerceError::BadInput(
            "refund exceeds the refundable amount".into(),
        ));
    }
    if amount.currency() != intent.amount.currency() {
        return Err(CommerceError::BadInput("refund currency mismatch".into()));
    }
    if !matches!(
        intent.status,
        IntentStatus::Succeeded | IntentStatus::PartiallyRefunded
    ) {
        return Err(CommerceError::IllegalTransition(
            "intent is not refundable".into(),
        ));
    }
    let authorized = actor == intent.payee_id
        || (intent.direction == IntentDirection::Topup && actor == intent.actor_id);
    if !authorized {
        return Err(CommerceError::Forbidden);
    }
    Ok(())
}

/// 退款成功后原子条件递增意图已退金额（CAS）：`refunded_minor + 本次 <= amount`
/// 才放行；并发超额时 `rows_affected()==0` 报错回滚（含 capture 的冻结捕获）。
async fn update_intent_after_refund_pg(
    conn: &mut PgConnection,
    intent: &RefundIntentRow,
    refund_minor: i64,
    now: i64,
) -> Result<()> {
    let new_refunded = intent
        .refunded_minor
        .checked_add(refund_minor)
        .ok_or(CommerceError::AmountTooLarge)?;
    let status = if new_refunded >= intent.amount.minor() {
        IntentStatus::Refunded
    } else {
        IntentStatus::PartiallyRefunded
    };
    let changed = sqlx::query(
        "UPDATE commerce_payment_intents
         SET refunded_minor = refunded_minor + $1, status = $2, updated_at = $3,
             version = version + 1
         WHERE id = $4 AND refunded_minor + $1 <= amount_minor",
    )
    .bind(refund_minor)
    .bind(status.as_str())
    .bind(now)
    .bind(&intent.id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "refund exceeds the intent amount".into(),
        ));
    }
    Ok(())
}

/// 退款到账：capture hold 成正式分录（借记收款钱包、贷记外部世界）。
async fn refund_capture_pg(
    conn: &mut PgConnection,
    commerce: &Commerce,
    refund: &Refund,
    intent: &RefundIntentRow,
    provider_ref: &str,
    now: i64,
) -> Result<()> {
    let external = ensure_external_pg(
        conn,
        commerce.provider_name(),
        refund.amount.currency(),
        commerce.config.fund_class,
        now,
    )
    .await?;
    let wallet = store::wallet_account(&intent.payee_id, refund.amount.currency());
    let request = PostingRequest::new(
        format!("refund:{}:settled", refund.id),
        "payment.refunded",
        refund.amount.currency(),
        vec![
            PostingLine::debit(wallet, refund.amount.minor()),
            PostingLine::credit(external, refund.amount.minor()),
        ],
    )
    .with_memo("refund settled");
    let hold_key = format!("refund:{}:hold", refund.id);
    let digest = wxlike_ledger::request_digest(&request)?;
    let input = posting_input(&request);
    wxlike_ledger::pg_tx::capture_hold(&mut *conn, &hold_key, &input, now, &digest)
        .await
        .map_err(store::map_ledger)?;
    // 仅 processing → succeeded；并发已终态时 rows_affected()==0，报错回滚本次捕获。
    let changed = sqlx::query(
        "UPDATE commerce_refunds
         SET status = 'succeeded', provider_ref = $1, updated_at = $2
         WHERE id = $3 AND status = 'processing'",
    )
    .bind(provider_ref)
    .bind(now)
    .bind(&refund.id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "refund is no longer processing".into(),
        ));
    }
    Ok(())
}

struct RefundIntentRow {
    id: String,
    direction: IntentDirection,
    actor_id: String,
    payee_id: String,
    amount: Money,
    status: IntentStatus,
    provider_ref: Option<String>,
    refunded_minor: i64,
}

async fn load_intent_row_pg(conn: &mut PgConnection, id: &str) -> Result<Option<RefundIntentRow>> {
    let row = sqlx::query(
        "SELECT id, direction, actor_id, payee_id, amount_minor, currency, status,
                provider_ref, refunded_minor
         FROM commerce_payment_intents WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let direction: String = row.get(1);
    let currency: String = row.get(5);
    let status: String = row.get(6);
    Ok(Some(RefundIntentRow {
        id: row.get(0),
        direction: IntentDirection::parse(&direction)
            .ok_or_else(|| CommerceError::BadInput("stored intent direction".into()))?,
        actor_id: row.get(2),
        payee_id: row.get(3),
        amount: Money::from_minor(row.get(4), Currency::parse(&currency)?),
        status: IntentStatus::parse(&status)
            .ok_or_else(|| CommerceError::BadInput("stored intent status".into()))?,
        provider_ref: row.get(7),
        refunded_minor: row.get(8),
    }))
}

// ─────────────────────────────────────────────────────────────────────────
// 提现行映射与出款捕获
// ─────────────────────────────────────────────────────────────────────────

fn withdrawal_digest_pg(
    actor: &str,
    account_ref: &str,
    amount_minor: i64,
    currency: &str,
) -> String {
    store::digest_hex(&[actor, account_ref, &amount_minor.to_string(), currency])
}

async fn load_withdrawal_pg(conn: &mut PgConnection, id: &str) -> Result<Option<Withdrawal>> {
    let row = sqlx::query(
        "SELECT id, actor_id, amount_minor, currency, status, account_ref, provider_ref,
                created_at, updated_at
         FROM commerce_withdrawals WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(build_withdrawal_pg(&row)?))
}

async fn load_withdrawal_by_key_pg(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Option<(String, Withdrawal)>> {
    let row = sqlx::query(
        "SELECT id, actor_id, amount_minor, currency, status, account_ref, provider_ref,
                created_at, updated_at
         FROM commerce_withdrawals WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let actor_id: String = row.get(1);
    let account_ref: String = row.get(5);
    let amount_minor: i64 = row.get(2);
    let currency: String = row.get(3);
    let digest = withdrawal_digest_pg(&actor_id, &account_ref, amount_minor, &currency);
    Ok(Some((digest, build_withdrawal_pg(&row)?)))
}

fn build_withdrawal_pg(row: &sqlx::postgres::PgRow) -> Result<Withdrawal> {
    let amount_minor: i64 = row.get(2);
    let currency: String = row.get(3);
    let status: String = row.get(4);
    Ok(Withdrawal {
        id: row.get(0),
        actor_id: row.get(1),
        amount: Money::from_minor(amount_minor, Currency::parse(&currency)?),
        status: WithdrawalStatus::parse(&status)?,
        account_ref: row.get(5),
        provider_ref: row.get(6),
        created_at: row.get(7),
        updated_at: row.get(8),
    })
}

async fn processing_withdrawals_pg(conn: &mut PgConnection) -> Result<Vec<(String, String)>> {
    let rows = sqlx::query(
        "SELECT id, actor_id FROM commerce_withdrawals
                 WHERE status = 'processing'
                 ORDER BY updated_at ASC, id ASC LIMIT 50",
    )
    .fetch_all(&mut *conn)
    .await?;
    let mut ids = Vec::new();
    for row in &rows {
        ids.push((row.get(0), row.get(1)));
    }
    Ok(ids)
}

/// 出款到账：capture hold 成正式分录（借记钱包、贷记外部世界）。
async fn withdrawal_capture_pg(
    conn: &mut PgConnection,
    commerce: &Commerce,
    withdrawal: &Withdrawal,
    provider_ref: &str,
    now: i64,
) -> Result<()> {
    let withdrawal_id = &withdrawal.id;
    let external = ensure_external_pg(
        conn,
        commerce.provider_name(),
        withdrawal.amount.currency(),
        commerce.config.fund_class,
        now,
    )
    .await?;
    let wallet = store::wallet_account(&withdrawal.actor_id, withdrawal.amount.currency());
    let request = PostingRequest::new(
        format!("withdrawal:{withdrawal_id}:paid"),
        "withdrawal.paid",
        withdrawal.amount.currency(),
        vec![
            PostingLine::debit(wallet, withdrawal.amount.minor()),
            PostingLine::credit(external, withdrawal.amount.minor()),
        ],
    )
    .with_memo("withdrawal paid");
    let hold_key = format!("withdrawal:{withdrawal_id}:hold");
    let digest = wxlike_ledger::request_digest(&request)?;
    let input = posting_input(&request);
    wxlike_ledger::pg_tx::capture_hold(&mut *conn, &hold_key, &input, now, &digest)
        .await
        .map_err(store::map_ledger)?;
    let changed = sqlx::query(
        "UPDATE commerce_withdrawals
         SET status = 'paid', provider_ref = $1, updated_at = $2
         WHERE id = $3 AND status IN ('pending', 'processing')",
    )
    .bind(provider_ref)
    .bind(now)
    .bind(withdrawal_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "withdrawal is no longer pending/processing".into(),
        ));
    }
    emit_outbox_pg(
        conn,
        commerce.entropy(),
        "withdrawal.paid",
        withdrawal_id,
        &serde_json::json!({
            "withdrawal_id": withdrawal_id,
            "amount_minor": withdrawal.amount.minor().to_string(),
        }),
        now,
    )
    .await?;
    Ok(())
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
async fn ensure_external_pg(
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
async fn emit_outbox_pg(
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
