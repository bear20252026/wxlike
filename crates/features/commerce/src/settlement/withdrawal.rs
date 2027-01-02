//! 提现：冻结 → 供应商出款 → 到账才入账；超时保持冻结并按同一幂等键重试。

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use wxlike_ledger::{Currency, Money, PostingLine, PostingRequest};

use crate::error::{CommerceError, Result};
use crate::ports::map_provider;
use crate::store;
use crate::Commerce;

use super::{Withdrawal, WithdrawalStatus};

impl Commerce {
    /// 发起提现：冻结 → 供应商出款 → 到账才入账。
    ///
    /// # Errors
    /// 余额不足、参数非法、供应商超时/拒绝或存储失败。
    pub async fn request_withdrawal(
        &self,
        actor: &str,
        amount: Money,
        account_ref: &str,
        business_key: &str,
    ) -> Result<Withdrawal> {
        store::validate_id("actor", actor)?;
        store::validate_id("account", account_ref)?;
        store::validate_key(business_key)?;
        store::check_limit(amount, self.config.max_transfer_minor)?;
        if let Some(pg) = &self.pg {
            return pg
                .withdrawal_request(self, actor, amount, account_ref, business_key)
                .await;
        }
        let digest = withdrawal_digest(
            actor,
            account_ref,
            amount.minor(),
            amount.currency().as_str(),
        );
        let now = self.now();
        let (withdrawal, created) = self
            .insert_withdrawal(business_key, &digest, actor, amount, account_ref, now)
            .await?;
        if !created {
            // 同参重放只回放现状；供应商出款由 refresh_withdrawal 显式推进。
            return Ok(withdrawal);
        }
        let request = crate::ports::ProviderPayoutRequest {
            idempotency_key: format!("withdrawal:{}", withdrawal.id),
            amount: withdrawal.amount,
            account_ref: withdrawal.account_ref.clone(),
        };
        match self.ports.provider.payout(&request) {
            Ok(payout) => {
                self.apply_payout(&withdrawal.id, payout.status, &payout.provider_ref)
                    .await
            }
            Err(error) => self.payout_rejected(&withdrawal, error).await,
        }
    }

    /// 幂等创建提现单并冻结资金（同事务提交业务记录与 hold）。
    /// 返回 `(提现单, 是否本次新建)`：重放时不该再碰供应商。
    async fn insert_withdrawal(
        &self,
        business_key: &str,
        digest: &str,
        actor: &str,
        amount: Money,
        account_ref: &str,
        now: i64,
    ) -> Result<(Withdrawal, bool)> {
        let business_key = business_key.to_string();
        let digest = digest.to_string();
        let actor = actor.to_string();
        let account_ref = account_ref.to_string();
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(existing) =
                store::replay(load_withdrawal_by_key(&tx, &business_key)?, &digest)?
            {
                return Ok((existing, false));
            }
            let id = store::new_id(ctx.entropy());
            let hold_key = format!("withdrawal:{id}:hold");
            let wallet = store::ensure_wallet(&tx, &actor, amount.currency(), ctx.fund_class, now)?;
            wxlike_ledger::hold_in(&tx, &hold_key, &wallet, amount, now)
                .map_err(store::map_ledger)?;
            tx.execute(
                "INSERT INTO commerce_withdrawals
                    (id, business_key, actor_id, amount_minor, currency, status, hold_key,
                     provider_ref, account_ref, created_at, updated_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, 'pending', ?6, NULL, ?7, ?8, ?8)",
                params![
                    id,
                    business_key,
                    actor,
                    amount.minor(),
                    amount.currency().as_str(),
                    hold_key,
                    account_ref,
                    now
                ],
            )?;
            let withdrawal = load_withdrawal(&tx, &id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok((withdrawal, true))
        })
        .await
    }

    /// 供应商拒绝立即解冻；超时等其他错误保持冻结、状态转处理中。
    ///
    /// 拒绝分支在 `IMMEDIATE` 事务内先读终态：若并发的 `apply_payout` 已把
    /// 提现推进到 paid/failed，则绝不重复释放冻结、也不用 `failed` 覆盖终态；
    /// 仅 pending/processing 才释放 hold 并做条件状态翻转（CAS）。
    async fn payout_rejected(
        &self,
        withdrawal: &Withdrawal,
        error: crate::ports::ProviderError,
    ) -> Result<Withdrawal> {
        if error == crate::ProviderError::Rejected {
            let now = self.now();
            let withdrawal_id = withdrawal.id.clone();
            self.with_sqlite(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let current =
                    load_withdrawal(&tx, &withdrawal_id)?.ok_or(CommerceError::NotFound)?;
                match current.status {
                    WithdrawalStatus::Paid | WithdrawalStatus::Failed => {
                        // 并发已终态：保持现状，不释放、不覆盖。
                    }
                    WithdrawalStatus::Pending | WithdrawalStatus::Processing => {
                        wxlike_ledger::release_hold_in(
                            &tx,
                            &format!("withdrawal:{withdrawal_id}:hold"),
                            now,
                        )?;
                        let changed = tx.execute(
                            "UPDATE commerce_withdrawals
                             SET status = 'failed', updated_at = ?1
                             WHERE id = ?2 AND status IN ('pending', 'processing')",
                            params![now, &withdrawal_id],
                        )?;
                        if changed != 1 {
                            return Err(CommerceError::Conflict(
                                "withdrawal transitioned concurrently".into(),
                            ));
                        }
                    }
                }
                tx.commit()?;
                Ok(())
            })
            .await?;
        } else {
            // 超时等：保持冻结，仅 pending → processing，不覆盖已终态。
            let now = self.now();
            let withdrawal_id = withdrawal.id.clone();
            self.with_sqlite(move |conn| {
                conn.execute(
                    "UPDATE commerce_withdrawals SET status = 'processing', updated_at = ?1
                     WHERE id = ?2 AND status = 'pending'",
                    params![now, withdrawal_id],
                )?;
                Ok::<_, CommerceError>(())
            })
            .await?;
        }
        Err(map_provider(error))
    }

    /// 查询提现单。
    ///
    /// # Errors
    /// 不存在或无权查看。
    pub async fn withdrawal(&self, actor: &str, withdrawal_id: &str) -> Result<Withdrawal> {
        store::validate_id("actor", actor)?;
        if let Some(pg) = &self.pg {
            return pg.withdrawal_get(actor, withdrawal_id).await;
        }
        let actor = actor.to_string();
        let withdrawal_id = withdrawal_id.to_string();
        self.with_sqlite(move |conn| {
            let withdrawal =
                load_withdrawal(conn, &withdrawal_id)?.ok_or(CommerceError::NotFound)?;
            if withdrawal.actor_id != actor {
                return Err(CommerceError::Forbidden);
            }
            Ok(withdrawal)
        })
        .await
    }

    /// 当前用户的提现单列表（按创建时间倒序，`limit` 上限 100）。
    ///
    /// 供 server 提现只读面复用同一后端（SQLite/PG），不再另开
    /// `commerce.db` rusqlite 只读连接。
    ///
    /// # Errors
    /// 存储失败或历史行损坏。
    pub async fn list_withdrawals(&self, actor: &str, limit: u32) -> Result<Vec<Withdrawal>> {
        store::validate_id("actor", actor)?;
        let limit = limit.clamp(1, 100);
        if let Some(pg) = &self.pg {
            return pg.withdrawal_list(actor, limit).await;
        }
        let actor = actor.to_string();
        self.with_sqlite(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT id, actor_id, amount_minor, currency, status, account_ref, provider_ref,
                        created_at, updated_at
                 FROM commerce_withdrawals WHERE actor_id = ?1
                 ORDER BY created_at DESC, id DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![actor, limit], scan_withdrawal)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(build_withdrawal(row?)?);
            }
            Ok(out)
        })
        .await
    }

    /// 用同一幂等键重新查询/提交出款，解决超时后的未知状态。
    ///
    /// # Errors
    /// 不存在、无权查看、已终态或供应商失败。
    pub async fn refresh_withdrawal(&self, actor: &str, withdrawal_id: &str) -> Result<Withdrawal> {
        if let Some(pg) = &self.pg {
            return pg.withdrawal_refresh(self, actor, withdrawal_id).await;
        }
        let current = self.withdrawal(actor, withdrawal_id).await?;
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
        match self.ports.provider.payout(&request) {
            Ok(payout) => {
                self.apply_payout(&current.id, payout.status, &payout.provider_ref)
                    .await
            }
            Err(error) => Err(map_provider(error)),
        }
    }

    /// 处理中提现批量重试（后台作业 `commerce.withdrawal.refresh`）。
    ///
    /// 只挑 `processing` 状态（超时后资金保持冻结的那批），逐笔走与
    /// [`Self::refresh_withdrawal`] 相同的供应商通道与同一 payout 幂等键
    /// `withdrawal:{id}`——供应商侧重复提交不会出第二笔款。单笔仍超时/
    /// 不可达只跳过该笔，状态保持 processing 等下一轮；绝不本地写已到账。
    /// 返回本轮推进到终态（paid/failed）的笔数。
    ///
    /// # Errors
    /// 选取清单时存储失败。
    pub async fn refresh_processing_withdrawals(&self) -> Result<usize> {
        if let Some(pg) = &self.pg {
            return pg.withdrawal_refresh_processing(self).await;
        }
        let due = self.processing_withdrawals().await?;
        let mut advanced = 0usize;
        for (id, actor) in due {
            if self.refresh_advanced(&actor, &id).await {
                advanced += 1;
            }
        }
        Ok(advanced)
    }

    /// 本轮要重试的 processing 提现（最多 50 笔，按更新时间升序）。
    async fn processing_withdrawals(&self) -> Result<Vec<(String, String)>> {
        self.with_sqlite(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, actor_id FROM commerce_withdrawals
                     WHERE status = 'processing'
                     ORDER BY updated_at ASC, id ASC LIMIT 50",
            )?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row?);
            }
            Ok(ids)
        })
        .await
    }

    /// 重试一笔；返回它是否推进到了终态（paid/failed）。
    async fn refresh_advanced(&self, actor: &str, id: &str) -> bool {
        match self.refresh_withdrawal(actor, id).await {
            Ok(withdrawal) => matches!(
                withdrawal.status,
                WithdrawalStatus::Paid | WithdrawalStatus::Failed
            ),
            // 仍未知：保持冻结与 processing，下一轮用同一幂等键再试。
            Err(_) => false,
        }
    }

    async fn apply_payout(
        &self,
        withdrawal_id: &str,
        status: crate::ports::ProviderPayoutStatus,
        provider_ref: &str,
    ) -> Result<Withdrawal> {
        let now = self.now();
        let withdrawal_id = withdrawal_id.to_string();
        let provider_ref = provider_ref.to_string();
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let withdrawal =
                load_withdrawal(&tx, &withdrawal_id)?.ok_or(CommerceError::NotFound)?;
            if matches!(
                withdrawal.status,
                WithdrawalStatus::Paid | WithdrawalStatus::Failed
            ) {
                return Ok(withdrawal);
            }
            match status {
                crate::ports::ProviderPayoutStatus::Paid => {
                    capture_payout(&tx, &ctx, &withdrawal, &provider_ref, now)?;
                }
                crate::ports::ProviderPayoutStatus::Failed => {
                    wxlike_ledger::release_hold_in(
                        &tx,
                        &format!("withdrawal:{withdrawal_id}:hold"),
                        now,
                    )?;
                    let changed = tx.execute(
                        "UPDATE commerce_withdrawals
                         SET status = 'failed', provider_ref = ?1, updated_at = ?2
                         WHERE id = ?3 AND status IN ('pending', 'processing')",
                        params![&provider_ref, now, &withdrawal_id],
                    )?;
                    if changed != 1 {
                        return Err(CommerceError::Conflict(
                            "withdrawal is no longer pending/processing".into(),
                        ));
                    }
                }
                crate::ports::ProviderPayoutStatus::Submitted => {
                    let changed = tx.execute(
                        "UPDATE commerce_withdrawals
                         SET status = 'processing', provider_ref = ?1, updated_at = ?2
                         WHERE id = ?3 AND status IN ('pending', 'processing')",
                        params![&provider_ref, now, &withdrawal_id],
                    )?;
                    if changed != 1 {
                        return Err(CommerceError::Conflict(
                            "withdrawal is no longer pending/processing".into(),
                        ));
                    }
                }
            }
            let updated = load_withdrawal(&tx, &withdrawal_id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok(updated)
        })
        .await
    }
}

/// 出款到账：capture hold 成正式分录（借记钱包、贷记外部世界）。
fn capture_payout(
    tx: &rusqlite::Transaction<'_>,
    ctx: &store::SqliteCtx,
    withdrawal: &Withdrawal,
    provider_ref: &str,
    now: i64,
) -> Result<()> {
    let withdrawal_id = &withdrawal.id;
    let external = store::ensure_external(
        tx,
        ctx.provider,
        withdrawal.amount.currency(),
        ctx.fund_class,
        now,
    )?;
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
    wxlike_ledger::capture_hold_in(tx, &hold_key, &request, now).map_err(store::map_ledger)?;
    let changed = tx.execute(
        "UPDATE commerce_withdrawals
         SET status = 'paid', provider_ref = ?1, updated_at = ?2
         WHERE id = ?3 AND status IN ('pending', 'processing')",
        params![provider_ref, now, withdrawal_id],
    )?;
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "withdrawal is no longer pending/processing".into(),
        ));
    }
    store::emit(
        tx,
        ctx.entropy(),
        "withdrawal.paid",
        withdrawal_id,
        &serde_json::json!({
            "withdrawal_id": withdrawal_id,
            "amount_minor": withdrawal.amount.minor().to_string(),
        }),
        now,
    )?;
    Ok(())
}

/// 提现单幂等摘要：写入与重放读取共用同一套字段与顺序，避免同键重放误判。
fn withdrawal_digest(actor: &str, account_ref: &str, amount_minor: i64, currency: &str) -> String {
    store::digest_hex(&[actor, account_ref, &amount_minor.to_string(), currency])
}

fn load_withdrawal(conn: &Connection, id: &str) -> Result<Option<Withdrawal>> {
    let raw = conn
        .query_row(
            "SELECT id, actor_id, amount_minor, currency, status, account_ref, provider_ref,
                    created_at, updated_at
             FROM commerce_withdrawals WHERE id = ?1",
            params![id],
            scan_withdrawal,
        )
        .optional()?;
    raw.map(build_withdrawal).transpose()
}

fn load_withdrawal_by_key(conn: &Connection, key: &str) -> Result<Option<(String, Withdrawal)>> {
    let raw = conn
        .query_row(
            "SELECT id, actor_id, amount_minor, currency, status, account_ref, provider_ref,
                    created_at, updated_at
             FROM commerce_withdrawals WHERE business_key = ?1",
            params![key],
            scan_withdrawal,
        )
        .optional()?;
    raw.map(|raw| {
        let digest = withdrawal_digest(
            &raw.actor_id,
            &raw.account_ref,
            raw.amount_minor,
            &raw.currency,
        );
        Ok((digest, build_withdrawal(raw)?))
    })
    .transpose()
}

struct RawWithdrawal {
    id: String,
    actor_id: String,
    amount_minor: i64,
    currency: String,
    status: String,
    account_ref: String,
    provider_ref: Option<String>,
    created_at: i64,
    updated_at: i64,
}

fn scan_withdrawal(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawWithdrawal> {
    Ok(RawWithdrawal {
        id: r.get(0)?,
        actor_id: r.get(1)?,
        amount_minor: r.get(2)?,
        currency: r.get(3)?,
        status: r.get(4)?,
        account_ref: r.get(5)?,
        provider_ref: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

fn build_withdrawal(raw: RawWithdrawal) -> Result<Withdrawal> {
    Ok(Withdrawal {
        id: raw.id,
        actor_id: raw.actor_id,
        amount: Money::from_minor(raw.amount_minor, Currency::parse(&raw.currency)?),
        status: WithdrawalStatus::parse(&raw.status)?,
        account_ref: raw.account_ref,
        provider_ref: raw.provider_ref,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::error::CommerceError;
    use crate::infrastructure::sandbox::SandboxProvider;
    use crate::testkit::{FixedEntropy, ManualClock, StaticMembership};
    use crate::{Commerce, CommerceConfig, Ports};

    use super::*;

    fn commerce() -> Commerce {
        let ports = Ports::new(
            Arc::new(SandboxProvider::new()),
            Arc::new(StaticMembership::new()),
        )
        .with_clock_entropy(
            Arc::new(ManualClock::new(1_700_000_000_000)),
            Arc::new(FixedEntropy::default()),
        );
        Commerce::in_memory(CommerceConfig::sandbox(b"secret".to_vec()), ports).expect("commerce")
    }

    /// #654 CRITICAL 3：供应商 Rejected 回调与并发到账竞争时，`payout_rejected`
    /// 必须在事务内识别已 Paid 的终态，绝不释放已捕获冻结或用 failed 覆盖 paid。
    #[tokio::test]
    async fn rejected_payout_does_not_overwrite_concurrent_paid_withdrawal() {
        let commerce = commerce();
        commerce
            .sandbox_credit(
                "alice",
                Money::from_minor(10_000, Currency::CNY),
                "fund:alice:10000",
            )
            .await
            .expect("fund");
        let withdrawal = commerce
            .request_withdrawal(
                "alice",
                Money::from_minor(1_000, Currency::CNY),
                "acct-1",
                "wd-race",
            )
            .await
            .expect("withdrawal");
        assert_eq!(withdrawal.status, WithdrawalStatus::Paid);

        // 模拟并发的 Rejected 供应商错误到达（旧实现会无条件 release + 覆盖 failed）。
        let result = commerce
            .payout_rejected(&withdrawal, crate::ports::ProviderError::Rejected)
            .await;
        assert!(
            matches!(result, Err(CommerceError::ProviderRejected)),
            "拒绝错误仍应向上传播"
        );

        let reloaded = commerce
            .withdrawal("alice", &withdrawal.id)
            .await
            .expect("read");
        assert_eq!(
            reloaded.status,
            WithdrawalStatus::Paid,
            "已到账提现不得被迟到的拒绝回调覆盖"
        );
        commerce.verify_books().await.expect("balanced");
    }
}
