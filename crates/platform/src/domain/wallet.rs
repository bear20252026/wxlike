//! WP-09 wallet / red packet / transfer — **a virtual ledger**.
//!
//! Scope boundary, stated first as the task book requires: this is a bookkeeping
//! closed loop only. No real payment channel is wired in; acquiring real money
//! is a licensed-compliance question and is explicitly out of this repository.
//!
//! Money conservation is the property under test, so:
//! * amounts are integer minor units (分) — never floats;
//! * a transfer is **one transaction**: both balances and both ledger rows, or none;
//! * `wallets.balance` carries `CHECK (balance >= 0)`, so a negative balance is
//!   refused by SQLite itself even if application logic were wrong;
//! * a red packet freezes its full total at creation and refunds whatever was
//!   not claimed after `expire_at`, leaving a ledger row for the refund.
//!
//! Funding seam: `Platform::fund` is the only way balance enters the ledger.
//! There is no HTTP endpoint for it — that is precisely the seam a licensed
//! channel would plug into later.
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::wallet`]。

use crate::error::{ApiError, PlatformError, Result};
use crate::validate;
use crate::Platform;
use axum::http::HeaderMap;
use rand::Rng as _;
use serde::Serialize;

use super::idem::{idem_complete, idem_guard, IdemCtx, IDEM_TABLE_WALLET};
use super::repo::wallet::{
    credit, debit_if_sufficient, ensure_wallet, expired_packets, insert_redpacket,
    ledger_head as repo_ledger_head, ledger_of as repo_ledger_of, log_ledger, mark_expired,
    open_escrow, record_claim, redpacket as repo_redpacket, redpacket_state, total_wallets,
    update_claim, user_exists, wallet_balance as repo_wallet_balance, LedgerEntryInput,
    RedpacketInsertInput, RedpacketState,
};
// 幂等结果类型留在 wallet_idem 模块，这里 re-export 保持
// `crate::domain::wallet::WalletIdemOutcome` 既有路径（facade/lib/handler 在用）。
pub use super::wallet_idem::WalletIdemOutcome;

/// Ledger kinds (contract names them explicitly).
pub mod kind {
    pub const TRANSFER_IN: &str = "transfer_in";
    pub const TRANSFER_OUT: &str = "transfer_out";
    pub const REDPACKET_OUT: &str = "redpacket_out";
    pub const REDPACKET_IN: &str = "redpacket_in";
    pub const REDPACKET_REFUND: &str = "redpacket_refund";
    pub const FUND_IN: &str = "fund_in";
}

/// Red packets expire after 24 h (contract).
pub const REDPACKET_TTL_MS: u64 = 24 * 60 * 60 * 1000;

/// 幂等键长度上限（`Idempotency-Key` 头）。
const IDEM_KEY_MAX: usize = 128;

#[derive(Serialize, Clone, Debug)]
pub struct LedgerRow {
    pub id: i64,
    pub kind: String,
    pub amount: i64,
    pub counterparty: String,
    pub ref_id: String,
    pub memo: String,
    pub created_at: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct RedpacketRow {
    pub id: String,
    pub from_uid: String,
    pub conv_id: String,
    pub total: i64,
    pub count: i64,
    pub claimed: i64,
    pub claimed_total: i64,
    pub memo: String,
    pub status: String,
    pub created_at: i64,
    pub expire_at: i64,
}

/// A feature message (`MsgBody::Custom`) addressed to `to` inside `conv_id`.
pub(crate) fn wallet_message(
    conv_id: &str,
    sender: &str,
    to: Vec<String>,
    kind: &str,
    payload: serde_json::Value,
) -> wxlike_core::Envelope {
    let mut env = crate::system_envelope(conv_id, sender, to, "");
    env.body = wxlike_core::MsgBody::Custom {
        kind: kind.to_string(),
        payload,
    };
    env
}

fn check_amount(amount: i64) -> Result<()> {
    if amount <= 0 {
        return Err(PlatformError::BadInput("amount must be positive"));
    }
    if amount > i64::from(i32::MAX) * 100 {
        // an absurd ceiling beats none: it keeps sums far from overflow
        return Err(PlatformError::BadInput(
            "amount exceeds the allowed maximum",
        ));
    }
    Ok(())
}

impl Platform {
    /// Reads a balance, treating a wallet-less user as holding zero.
    pub(crate) fn wallet_balance(&self, user_id: &str) -> Result<i64> {
        let c = self.db().acquire();
        Ok(repo_wallet_balance(&c, user_id)?.unwrap_or(0))
    }

    /// The only way balance enters the system: a virtual funding entry.
    /// A licensed channel would call this on settlement; nothing here speaks to
    /// a payment provider.
    pub(crate) fn fund(&self, user_id: &str, amount: i64, memo: &str) -> Result<()> {
        check_amount(amount)?;
        let user_id = validate::id(user_id)?.to_string();
        self.db().with_tx(|port| -> Result<()> {
            // 先校验用户存在再建钱包：否则 PG 下 wallets.user_id 外键会让
            // ensure_wallet 直接报 500，而不是干净的 404（#635 P1-4）。
            if !user_exists(port, &user_id)? {
                return Err(PlatformError::NotFound);
            }
            ensure_wallet(port, &user_id)?;
            credit(port, &user_id, amount)?;
            log_ledger(
                port,
                &LedgerEntryInput {
                    user_id: &user_id,
                    kind: kind::FUND_IN,
                    amount,
                    counterparty: "",
                    ref_id: "",
                    memo,
                    now: wxlike_core::types::now_ms() as i64,
                },
            )?;
            Ok(())
        })
    }

    /// Moves `amount` from `from` to `to` in **one transaction**: both balance
    /// updates plus both ledger rows, committed together or not at all.
    /// Returns the transfer id used as the ledger `ref_id`.
    ///
    /// 无幂等键的内部/测试入口；HTTP 转账走 [`Self::transfer_idem`]，幂等占位
    /// 与扣款在同一事务内。
    pub(crate) fn transfer(&self, from: &str, to: &str, amount: i64, memo: &str) -> Result<String> {
        match self.transfer_with_idem(from, to, amount, memo, None)? {
            WalletIdemOutcome::Done(id) => Ok(id),
            WalletIdemOutcome::Replay(_) => {
                unreachable!("无幂等键的转账不可能产生 Replay")
            }
        }
    }

    /// 带 `Idempotency-Key` 的转账：占位（Fresh/Replay/Conflict/InFlight）、
    /// 扣款、记账、`done` 回写全部在**同一个事务**里提交或回滚。
    pub(crate) fn transfer_idem(
        &self,
        from: &str,
        to: &str,
        amount: i64,
        memo: &str,
        key: &str,
        request_hash: &str,
    ) -> Result<WalletIdemOutcome> {
        self.transfer_with_idem(from, to, amount, memo, Some(IdemCtx { key, request_hash }))
    }

    fn transfer_with_idem(
        &self,
        from: &str,
        to: &str,
        amount: i64,
        memo: &str,
        idem: Option<IdemCtx<'_>>,
    ) -> Result<WalletIdemOutcome> {
        let from = validate::id(from)?.to_string();
        let to = validate::id(to)?.to_string();
        let memo = validate::note(memo)?.to_string();
        check_amount(amount)?;
        if from == to {
            return Err(PlatformError::BadInput("cannot transfer to yourself"));
        }
        let key = idem.as_ref().map(|c| c.key.to_string());

        let ref_id = crate::auth::random_hex(8);
        self.db().with_tx(|port| -> Result<WalletIdemOutcome> {
            let now = wxlike_core::types::now_ms() as i64;
            if let Some(replay) = idem_guard(port, IDEM_TABLE_WALLET, &from, idem.as_ref(), now)? {
                return Ok(WalletIdemOutcome::Replay(replay));
            }

            for user in [&from, &to] {
                if !user_exists(port, user)? {
                    return Err(PlatformError::NotFound);
                }
                ensure_wallet(port, user)?;
            }

            // The whole exchange runs under one connection guard, so no other
            // transfer can read a half-applied balance. The CHECK constraint is the
            // backstop if this guard were ever removed.
            let updated = debit_if_sufficient(port, &from, amount)?;
            if updated == 0 {
                // roll the whole transaction back, including the ensure_wallet
                // rows and the idempotency placeholder
                return Err(PlatformError::BadInput("insufficient balance"));
            }
            // 测试故障点：扣款后、提交前注入失败。事务回滚 → 余额/占位/账本
            // 全部回到扣款前，模拟进程在 commit 前崩溃。
            if self
                .fault_after_debit
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(PlatformError::Internal(
                    "fault injection: crash after debit before commit".into(),
                ));
            }
            credit(port, &to, amount)?;
            log_ledger(
                port,
                &LedgerEntryInput {
                    user_id: &from,
                    kind: kind::TRANSFER_OUT,
                    amount,
                    counterparty: &to,
                    ref_id: &ref_id,
                    memo: &memo,
                    now,
                },
            )?;
            log_ledger(
                port,
                &LedgerEntryInput {
                    user_id: &to,
                    kind: kind::TRANSFER_IN,
                    amount,
                    counterparty: &from,
                    ref_id: &ref_id,
                    memo: &memo,
                    now,
                },
            )?;
            if let Some(key) = &key {
                let response = serde_json::json!({ "transfer_id": ref_id });
                idem_complete(port, IDEM_TABLE_WALLET, &from, key, &response.to_string())?;
            }
            Ok(WalletIdemOutcome::Done(ref_id))
        })
    }

    /// Ledger rows, oldest first: `since` is the last id already seen, so the
    /// cursor advances the same way as the contact-change log (WP-02) rather
    /// than mixing a newest-first sort with an ascending cursor.
    pub(crate) fn ledger_of(
        &self,
        user_id: &str,
        since: i64,
        limit: i64,
    ) -> Result<Vec<LedgerRow>> {
        let c = self.db().acquire();
        repo_ledger_of(&c, user_id, since, limit.clamp(1, 200))
    }

    pub(crate) fn ledger_head(&self, user_id: &str) -> Result<i64> {
        let c = self.db().acquire();
        repo_ledger_head(&c, user_id)
    }
    /// Creates a red packet: the full total leaves the sender's balance here,
    /// so the money is frozen before anybody can claim it.
    ///
    /// `conv_id` is where the packet was posted. The contract's body does not
    /// carry one, so an empty value historically fell back to the packet's own
    /// id as a "standalone" marker. **#636 P1 起该回退包不再对第三方开放领取**：
    /// 领取侧 [`redpacket_claim_scope`] 把空/等于自身 id 的 `conv_id` 判为
    /// `Standalone` 并 fail-closed（发送者自领本就被 `claimable` 禁止），未领余额
    /// 由过期 sweep 退回。保留无 `conv_id` 创建仅为兼容旧请求体与存量行，避免
    /// 创建即报错；新客户端应显式传真实会话 id。
    pub(crate) fn create_redpacket(
        &self,
        from: &str,
        amount: i64,
        count: i64,
        memo: &str,
        conv_id: Option<&str>,
    ) -> Result<String> {
        match self.create_redpacket_with_idem(from, amount, count, memo, conv_id, None)? {
            WalletIdemOutcome::Done(id) => Ok(id),
            WalletIdemOutcome::Replay(_) => {
                unreachable!("无幂等键的红包创建不可能产生 Replay")
            }
        }
    }

    /// 带 `Idempotency-Key` 的红包创建：占位、冻结扣款、建红包、记账、
    /// `done` 回写在**同一事务**内提交或回滚。
    pub(crate) fn create_redpacket_idem(
        &self,
        from: &str,
        amount: i64,
        count: i64,
        memo: &str,
        conv_id: Option<&str>,
        key: &str,
        request_hash: &str,
    ) -> Result<WalletIdemOutcome> {
        self.create_redpacket_with_idem(
            from,
            amount,
            count,
            memo,
            conv_id,
            Some(IdemCtx { key, request_hash }),
        )
    }

    fn create_redpacket_with_idem(
        &self,
        from: &str,
        amount: i64,
        count: i64,
        memo: &str,
        conv_id: Option<&str>,
        idem: Option<IdemCtx<'_>>,
    ) -> Result<WalletIdemOutcome> {
        let (from, memo, id, conv_id, now, expire_at) =
            validate_redpacket_input(from, amount, count, memo, conv_id)?;
        let key = idem.as_ref().map(|c| c.key.to_string());

        self.db().with_tx(|port| -> Result<WalletIdemOutcome> {
            if let Some(replay) = idem_guard(port, IDEM_TABLE_WALLET, &from, idem.as_ref(), now)? {
                return Ok(WalletIdemOutcome::Replay(replay));
            }

            if !user_exists(port, &from)? {
                return Err(PlatformError::NotFound);
            }
            ensure_wallet(port, &from)?;
            if debit_if_sufficient(port, &from, amount)? == 0 {
                return Err(PlatformError::BadInput("insufficient balance"));
            }
            // 测试故障点：冻结扣款后、提交前注入失败，整笔事务回滚。
            if self
                .fault_after_debit
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(PlatformError::Internal(
                    "fault injection: crash after debit before commit".into(),
                ));
            }
            insert_redpacket(
                port,
                &RedpacketInsertInput {
                    id: &id,
                    from: &from,
                    conv_id: &conv_id,
                    total: amount,
                    count,
                    memo: &memo,
                    now,
                    expire_at,
                },
            )?;
            log_ledger(
                port,
                &LedgerEntryInput {
                    user_id: &from,
                    kind: kind::REDPACKET_OUT,
                    amount,
                    counterparty: "",
                    ref_id: &id,
                    memo: &memo,
                    now,
                },
            )?;
            if let Some(key) = &key {
                let response = serde_json::json!({ "redpacket_id": id });
                idem_complete(port, IDEM_TABLE_WALLET, &from, key, &response.to_string())?;
            }
            Ok(WalletIdemOutcome::Done(id))
        })
    }

    pub(crate) fn redpacket(&self, id: &str) -> Result<Option<RedpacketRow>> {
        let c = self.db().acquire();
        repo_redpacket(&c, id)
    }

    /// Claims one share. Exactly `count` claims can succeed; the shares are
    /// random but the sum is conserved by construction (the last claimer takes
    /// the whole remainder).
    pub(crate) fn claim_redpacket(&self, id: &str, by: &str) -> Result<i64> {
        let id = validate::id(id)?.to_string();
        let by = validate::id(by)?.to_string();
        // 先按红包落点校验领取人：红包 id 可被枚举，成员资格不能靠客户端。
        // 这一步在资金事务前完成；事务里再对直聊/群复核一次，然后才处理钱与
        // 名额。不属于该会话的人连资金事务都不会进入。
        let Some(packet) = self.redpacket(&id)? else {
            return Err(PlatformError::NotFound);
        };
        // #636 P1：旧无会话回退（`conv_id` 为空或等于红包自身 id）没有可校验的
        // 会话成员集合，不能再 fail-open 成“任意持 id 者可领”。这里 fail-closed：
        // 第三方一律 403；发送者自领另由 `claimable` 的自领禁令拦截，未领余额走
        // 过期退款（`sweep_expired_redpackets`），存量行不崩、资金守恒。
        let member_before = match redpacket_claim_scope(&packet.conv_id, &id) {
            RedpacketClaimScope::Bound(conv) => match self.conv_member_allowed(conv, &by) {
                Ok(true) => true,
                Ok(false) | Err(PlatformError::NotFound) => false,
                Err(err) => return Err(err),
            },
            RedpacketClaimScope::Standalone => false,
        };
        if !member_before {
            return Err(PlatformError::Forbidden);
        }
        let (share, claimed, count, conv) = self
            .db()
            .with_tx(|port| Self::claim_redpacket_tx(port, &id, &by, member_before))?;

        if !conv.is_empty() {
            self.notify_redpacket_claim(
                &id,
                &conv,
                &by,
                share,
                status_now_finished(claimed, count),
            );
        }
        Ok(share)
    }

    /// 红包领取的唯一事务边界：快照、校验、分钱、记账、写领取人。
    ///
    /// 返回的是**领取前**的 `(share, claimed, count, conv)`：`claimed/count`
    /// 供事务外的卡片回写判断“最后一手”，`conv` 为空表示无需回写。
    fn claim_redpacket_tx(
        port: &crate::storage::StorageConnection<'_>,
        id: &str,
        by: &str,
        member_before: bool,
    ) -> Result<(i64, i64, i64, String)> {
        {
            let Some(state) = redpacket_state(port, id, true)? else {
                return Err(PlatformError::NotFound);
            };
            // 直聊/群在资金事务内用同一连接再判一次成员，关掉“校验后被踢”
            // 的窗口；频道没有群成员表，沿用事务前的平台判定。
            Self::ensure_claim_member(port, &state.conv_id, id, by, member_before)?;
            let claimers = Self::claimable(&state, by)?;
            let share = draw_share(
                state.total - state.claimed_total,
                state.count - state.claimed,
            );
            Self::pay_claim(port, id, by, share, claimers)?;
            Ok((share, state.claimed, state.count, state.conv_id))
        }
    }

    fn ensure_claim_member(
        port: &crate::storage::StorageConnection<'_>,
        conv_id: &str,
        id: &str,
        by: &str,
        member_before: bool,
    ) -> Result<()> {
        // 事务内复核与事务外同一口径：无会话回退包 fail-closed（#636 P1），
        // 不再 `Ok(())` 放行；直聊/群在同一连接复核，频道沿用事务外判定。
        let RedpacketClaimScope::Bound(conv) = redpacket_claim_scope(conv_id, id) else {
            return Err(PlatformError::Forbidden);
        };
        match Platform::redpacket_member_on(port, conv, by)? {
            Some(true) => Ok(()),
            Some(false) => Err(PlatformError::Forbidden),
            None if !member_before => Err(PlatformError::Forbidden),
            None => Ok(()),
        }
    }

    /// 事务连接上的成员判定：直聊与群给出明确答案，频道返回 `None`
    /// （频道成员要跨社区表，事务外已判过）。
    fn redpacket_member_on(
        port: &crate::storage::StorageConnection<'_>,
        conv: &str,
        user: &str,
    ) -> Result<Option<bool>> {
        if let Some(rest) = conv.strip_prefix("d-") {
            let (a, b) = rest
                .split_once('~')
                .ok_or(PlatformError::BadInput("malformed direct conversation"))?;
            return Ok(Some(a == user || b == user));
        }
        if crate::domain::repo::groups::group_header(port, conv)?.is_some() {
            let members = crate::domain::repo::groups::member_ids(port, conv)?;
            return Ok(Some(members.iter().any(|m| m == user)));
        }
        Ok(None)
    }

    /// 领取前的全部拒绝条件：状态、自领、领完、重复领取。
    fn claimable(state: &RedpacketState, by: &str) -> Result<Vec<String>> {
        if state.status != "open" {
            return Err(PlatformError::Conflict("redpacket".into()));
        }
        if state.from_uid == by {
            // the sender already paid; grabbing their own packet would just move
            // money from escrow back into their wallet early
            return Err(PlatformError::Forbidden);
        }
        if state.claimed >= state.count {
            return Err(PlatformError::Conflict("redpacket is empty".into()));
        }
        // 领取人名单损坏必须报错回滚，不能 fail-open 成空列表——否则重复领取
        // 判定被绕过，可能双领（#635 P1-4）。
        let claimers: Vec<String> = serde_json::from_str(&state.claimers_json).map_err(|e| {
            PlatformError::Internal(format!("redpacket claimers record corrupt: {e}"))
        })?;
        if claimers.iter().any(|claimer| claimer == by) {
            // one share per person; a second grab is refused without touching money
            return Err(PlatformError::Conflict("already claimed".into()));
        }
        Ok(claimers)
    }

    /// 分钱、记账、写领取人。
    fn pay_claim(
        port: &crate::storage::StorageConnection<'_>,
        id: &str,
        by: &str,
        share: i64,
        mut claimers: Vec<String>,
    ) -> Result<()> {
        let now = wxlike_core::types::now_ms() as i64;
        if record_claim(port, id, by, share, now)? != 1 {
            return Err(PlatformError::Conflict("already claimed".into()));
        }
        ensure_wallet(port, by)?;
        credit(port, by, share)?;
        claimers.push(by.to_string());
        let claimers_json = serde_json::to_string(&claimers)
            .map_err(|_| PlatformError::BadInput("claimers record is corrupt"))?;
        if update_claim(port, id, share, &claimers_json, now)? != 1 {
            // 事务内状态已经变了（过期/领完/被关），整笔领取回滚。
            return Err(PlatformError::Conflict("redpacket changed".into()));
        }
        log_ledger(
            port,
            &LedgerEntryInput {
                user_id: by,
                kind: kind::REDPACKET_IN,
                amount: share,
                counterparty: "",
                ref_id: id,
                memo: "",
                now: wxlike_core::types::now_ms() as i64,
            },
        )?;
        Ok(())
    }

    /// P4 ADR-5 红包卡片回写：领取事实走 ephemeral 通道更新原卡片（不占
    /// 时间线、不占序列号——不变式 3）。发红包时未带 conv 的包没有卡片可
    /// 回写，跳过。属主类型按会话 id 前缀推导（与 server 的 one_message
    /// 同一条规则）——原来硬编码 Direct，群红包的卡片更新落进了永不存在的信箱。
    fn notify_redpacket_claim(&self, id: &str, conv: &str, by: &str, share: i64, finished: bool) {
        // W1c：append_ephemeral 尚未进入 MessageStorePort，红包卡片回写暂走具体
        // SQLite 句柄（见 lib.rs `sqlite_mailbox` 过渡桥与报告缺方法清单）。
        let Some(store) = self.message_store() else {
            return;
        };
        let owner = if conv.starts_with("d-") {
            wxlike_message::OwnerType::Direct
        } else {
            wxlike_message::OwnerType::Group
        };
        let _ = store.append_ephemeral(
            (owner, conv),
            by,
            "wallet.redpacket.claim",
            &format!("claim-{id}-{}", crate::auth::random_hex(4)),
            id,
            &serde_json::json!({
                "claimer": by, "amount": share, "finished": finished,
            })
            .to_string(),
        );
    }

    /// Refunds whatever is unclaimed on expired packets. Idempotent: the status
    /// flip is part of the same transaction, so a second sweep changes nothing.
    pub(crate) fn sweep_expired_redpackets(&self) -> Result<usize> {
        let now = wxlike_core::types::now_ms() as i64;
        self.db().with_tx(|port| -> Result<usize> {
            let expired = expired_packets(port, now)?;
            let mut refunded = 0usize;
            for packet in expired {
                // 条件认领先于退款：只有 status='open' 的行能被翻成 expired（影响 1 行）。
                // PG 下并发 sweep 的行锁 + 该守卫让败者影响 0 行；SQLite 写锁同理。
                // 败者必须跳过退款，否则两个 worker 会对同一红包双退。
                let claimed = mark_expired(port, &packet.id)?;
                if claimed == 0 {
                    continue;
                }
                refunded += 1;
                let refund = packet.total - packet.claimed_total;
                if refund > 0 {
                    // 退款必须真正落到钱包行：credit 影响 0 行说明钱包缺失/异常，
                    // 此时仍写退款流水会造成"账上退了、余额没加"的资金凭空消失，
                    // 整笔 sweep 事务回滚（#635 P1-4）。
                    if credit(port, &packet.from_uid, refund)? != 1 {
                        return Err(PlatformError::Internal(format!(
                            "redpacket refund credit affected 0 rows: {}",
                            packet.id
                        )));
                    }
                    log_ledger(
                        port,
                        &LedgerEntryInput {
                            user_id: &packet.from_uid,
                            kind: kind::REDPACKET_REFUND,
                            amount: refund,
                            counterparty: "",
                            ref_id: &packet.id,
                            memo: "",
                            now,
                        },
                    )?;
                }
            }
            Ok(refunded)
        })
    }

    /// Sum of every balance in the system. Excludes money sitting in an open
    /// red packet, which is why the conservation tests use
    /// `Platform::money_supply` instead.
    pub(crate) fn total_money(&self) -> Result<i64> {
        let c = self.db().acquire();
        total_wallets(&c)
    }

    /// The invariant that must never move except through `Platform::fund`:
    /// every wallet plus the unclaimed remainder of every open packet. Frozen
    /// money has left the sender but is still in the system, so a supply check
    /// that ignores escrow would "lose" money on every red packet.
    pub(crate) fn money_supply(&self) -> Result<i64> {
        let c = self.db().acquire();
        Ok(total_wallets(&c)? + open_escrow(&c)?)
    }
}

/// A random share that keeps every remaining slot fundable: at least 1 unit now,
/// and enough left for the others to also get >= 1.
fn draw_share(remaining_money: i64, remaining_slots: i64) -> i64 {
    if remaining_slots <= 1 {
        return remaining_money.max(1);
    }
    // double-mean style draw, bounded so the tail stays feasible
    let max = remaining_money - (remaining_slots - 1);
    if max <= 1 {
        return 1;
    }
    let mut rng = rand::thread_rng();
    let mean = (2 * remaining_money) / remaining_slots;
    let cap = mean.min(max).max(1);
    let drawn = rng.gen_range(1..=cap);
    drawn.min(max).max(1)
}

/// `Idempotency-Key` 头：非空、去空白、有长度上限才算带了键。
pub(crate) fn idem_key(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get("idempotency-key")?.to_str().ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > IDEM_KEY_MAX {
        return None;
    }
    Some(trimmed.to_string())
}

/// 请求指纹：把会影响结果的参数串起来做一次 SHA-256（风格与
/// `server` 的幂等 msg_id 派生一致）。
pub(crate) fn request_hash(parts: &[&str]) -> String {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        // NUL 分隔：字段值里出现分隔符也不能拼出同一指纹
        hasher.update([0]);
    }
    hex::encode(hasher.finalize())
}

/// 红包领取落点分类（#636 P1 收紧旧无会话回退）。
enum RedpacketClaimScope<'a> {
    /// `conv_id` 是真实会话（直聊 `d-a~b`、群、频道）：领取人必须是会话成员。
    Bound(&'a str),
    /// 旧版“无会话”编码：`conv_id` 为空或等于红包自身 id（未传 `conv_id` 时的
    /// 回退）。没有可校验的成员集合，领取一律 fail-closed，不能靠红包 id 保密。
    Standalone,
}

/// 按 `conv_id` 与红包自身 id 判定领取落点。真实会话 id 不会等于随机红包 id
/// （直聊含 `~`、群/频道有独立前缀/形态），故 `conv_id == packet_id` 是可靠的
/// “无会话存量标记”，与 H-01 引入的既有约定一致。
fn redpacket_claim_scope<'a>(conv_id: &'a str, packet_id: &str) -> RedpacketClaimScope<'a> {
    if conv_id.is_empty() || conv_id == packet_id {
        RedpacketClaimScope::Standalone
    } else {
        RedpacketClaimScope::Bound(conv_id)
    }
}

/// 红包入参校验 + 标识生成：`(from, memo, id, conv_id, now, expire_at)`。
/// 直聊会话 id 含 `~`，必须走 conv 校验（id 校验会拒真会话——存量 bug）。
fn validate_redpacket_input(
    from: &str,
    amount: i64,
    count: i64,
    memo: &str,
    conv_id: Option<&str>,
) -> Result<(String, String, String, String, i64, i64)> {
    let from = validate::id(from)?.to_string();
    let memo = validate::note(memo)?.to_string();
    check_amount(amount)?;
    if !(1..=1_000).contains(&count) {
        return Err(PlatformError::BadInput("count must be between 1 and 1000"));
    }
    if amount < count {
        // every share must be at least one minor unit
        return Err(PlatformError::BadInput("amount is too small to split"));
    }
    let id = crate::auth::random_hex(8);
    // 未传/空 conv_id 时沿用红包自身 id 作为“无会话”存量标记（#636 P1：领取侧
    // 据此 fail-closed，不再放行第三方；见 [`redpacket_claim_scope`]）。
    let conv_id = match conv_id {
        Some(c) if !c.is_empty() => validate::conv(c)?.to_string(),
        _ => id.clone(),
    };
    let now = wxlike_core::types::now_ms() as i64;
    let expire_at = now + REDPACKET_TTL_MS as i64;
    Ok((from, memo, id, conv_id, now, expire_at))
}

/// 资金写进哪个会话，就要求发红包的人能读那个会话（与媒体/历史的
/// `may_read_conv` 同一条规则）：否则任何人都能往任意群的卡片流里
/// 塞自己的红包公告。
pub(crate) fn ensure_conv_postable(
    platform: &Platform,
    user_id: &str,
    conv_id: Option<&str>,
) -> std::result::Result<(), ApiError> {
    let Some(conv) = conv_id.map(str::trim).filter(|c| !c.is_empty()) else {
        return Ok(());
    };
    if !platform.may_read_conv(user_id, conv) {
        return Err(ApiError::forbidden(
            "you cannot post into that conversation",
        ));
    }
    Ok(())
}

/// 账本查询的默认条数上限。
pub(crate) const LEDGER_DEFAULT_LIMIT: i64 = 50;

/// 领取后是否已领完（纯函数便于测试）。
/// `claimed_before` = 本笔领取前的已领**笔数**；与同事务 SQL 的
/// `claimed + 1 >= count` 同口径。
fn status_now_finished(claimed_before: i64, count: i64) -> bool {
    claimed_before + 1 >= count
}
#[cfg(test)]
mod ephemeral_tests {
    use crate::domain::repo::wallet::{mark_expired, update_claim};
    use crate::Platform;

    /// H-05 回归：领满后的条件 UPDATE 必须影响 0 行，调用方据此回滚。
    #[test]
    fn conditional_claim_update_refuses_a_finished_packet() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        p.fund(&a, 1_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 100, 1, "包", None).unwrap();
        let c = p.db().acquire();
        let now = wxlike_core::types::now_ms() as i64;
        let claimers = format!("[\"{b}\"]");
        assert_eq!(update_claim(&c, &rp, 100, &claimers, now).unwrap(), 1);
        assert_eq!(
            update_claim(&c, &rp, 100, &claimers, now).unwrap(),
            0,
            "finished packet must not accept a second conditional update"
        );
    }

    /// P2-2：过期红包 sweep 的认领必须是条件 UPDATE——open→expired 只成功一次，
    /// 重复认领（含 PG 并发败者）影响 0 行；sweep 只对认领成功的红包退款，杜绝双退。
    #[test]
    fn expired_sweep_claim_is_conditional_and_refunds_once() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        let conv = crate::direct_conv_id(&a, &b);
        p.fund(&a, 1_000, "test").unwrap();
        // 会话红包：bob 是直聊成员，可领一份（无 conv 的旧回退包现已 fail-closed）。
        let rp = p.create_redpacket(&a, 300, 3, "包", Some(&conv)).unwrap();
        // bob 领一份，留下未领余额；再把截止时间拨到过去。
        p.claim_redpacket(&rp, &b).unwrap();
        let claimed = p.redpacket(&rp).unwrap().unwrap().claimed_total;
        assert!(claimed > 0 && claimed < 300);
        {
            let c = p.db().acquire();
            c.execute(
                "UPDATE redpackets SET expire_at = ?1 WHERE id = ?2",
                crate::storage::params![1i64, rp],
            )
            .unwrap();
        }

        // 条件认领原语：首次 1 行，重复认领 0 行（杀掉去掉 AND status='open' 的变异）。
        let c = p.db().acquire();
        assert_eq!(mark_expired(&c, &rp).unwrap(), 1);
        assert_eq!(mark_expired(&c, &rp).unwrap(), 0);
        drop(c);

        // 已被直接认领为 expired 的包不再被 sweep 选中：sweep 返回 0、不重复退款。
        assert_eq!(p.sweep_expired_redpackets().unwrap(), 0);

        // 另一个未被直接认领的过期包走完整 sweep：恰好认领/退款一次，二次 sweep 为 0。
        let rp2 = p.create_redpacket(&a, 100, 2, "包2", None).unwrap();
        {
            let c = p.db().acquire();
            c.execute(
                "UPDATE redpackets SET expire_at = ?1 WHERE id = ?2",
                crate::storage::params![1i64, rp2],
            )
            .unwrap();
        }
        assert_eq!(p.sweep_expired_redpackets().unwrap(), 1);
        assert_eq!(
            p.sweep_expired_redpackets().unwrap(),
            0,
            "二次 sweep 无新增退款"
        );
        assert_eq!(p.redpacket(&rp2).unwrap().unwrap().status, "expired");
    }

    #[test]
    fn claim_writes_ephemeral_card_update() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        let conv = crate::direct_conv_id(&a, &b);
        p.fund(&a, 10_000, "test").unwrap();

        // 带会话发红包 → bob 领取 → ephemeral 回写进该会话
        let rp = p.create_redpacket(&a, 300, 2, "包", Some(&conv)).unwrap();
        let _ = p.claim_redpacket(&rp, &b).unwrap();

        let store = p.message_store().unwrap();
        let (updates, _) = store
            .fetch_ephemeral((wxlike_message::OwnerType::Direct, conv.as_str()), 0, 10)
            .unwrap();
        assert_eq!(updates.len(), 1, "claim 写了一条卡片更新");
        assert_eq!(updates[0].target_msg_id, rp);
        assert!(updates[0].payload.contains(&b));
        // 频道主时间线不受影响（不变式 3）
        let (timeline, _) = store
            .fetch((wxlike_message::OwnerType::Direct, conv.as_str()), 0, 10)
            .unwrap();
        assert!(timeline.is_empty(), "ephemeral 不占时间线");
    }

    #[test]
    fn non_member_cannot_claim_a_packet_bound_to_a_conversation() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        let c = p.register("carol", "pw").unwrap();
        let conv = crate::direct_conv_id(&a, &b);
        p.fund(&a, 1_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 100, 1, "包", Some(&conv)).unwrap();

        assert!(matches!(
            p.claim_redpacket(&rp, &c),
            Err(crate::PlatformError::Forbidden)
        ));
        let packet = p.redpacket(&rp).unwrap().unwrap();
        assert_eq!(packet.claimed, 0, "非成员不能占名额");
        assert_eq!(packet.claimed_total, 0, "非成员不能拿钱");
        assert!(p.claim_redpacket(&rp, &b).is_ok(), "会话成员仍可领");
    }

    #[test]
    fn finished_flag_uses_claim_count_not_amount() {
        // 回归：300 分 2 份，第 1 人领 150 分后 finished 必须仍为 false
        // （量纲 = 笔数 vs 份数，不能拿金额比份数）
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        let c = p.register("carol", "pw").unwrap();
        let conv = p
            .create_group(&a, "计数群", &[b.clone(), c.clone()])
            .unwrap();
        p.fund(&a, 10_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 300, 2, "包", Some(&conv)).unwrap();

        let store = p.message_store().unwrap();
        let last_finished = |after: i64| -> bool {
            let (updates, _) = store
                .fetch_ephemeral((wxlike_message::OwnerType::Group, conv.as_str()), after, 10)
                .unwrap();
            let last = updates.last().unwrap();
            last.target_msg_id == rp && last.payload.contains("\"finished\":true")
        };

        p.claim_redpacket(&rp, &b).unwrap();
        let (updates, _) = store
            .fetch_ephemeral((wxlike_message::OwnerType::Group, conv.as_str()), 0, 10)
            .unwrap();
        assert_eq!(updates.len(), 1);
        assert!(
            !updates[0].payload.contains("\"finished\":true"),
            "第 1 笔领取后未领完: {}",
            updates[0].payload
        );
        let cursor = updates[0].rowid; // 从首条 rowid 之后取增量

        p.claim_redpacket(&rp, &c).unwrap();
        let (updates, _) = store
            .fetch_ephemeral(
                (wxlike_message::OwnerType::Group, conv.as_str()),
                cursor,
                10,
            )
            .unwrap();
        assert_eq!(updates.len(), 1);
        assert!(
            updates[0].payload.contains("\"finished\":true"),
            "第 2 笔领取后领完: {}",
            updates[0].payload
        );
        let _ = last_finished(0);
    }

    /// #636 P1：无 `conv_id` 的旧回退包（`conv_id` 落为红包自身 id）没有可校验的
    /// 会话成员集合，第三方领取必须 fail-closed（旧实现直接放行）；被拒后不进资金
    /// 事务、不写卡片回写。
    #[test]
    fn standalone_packet_rejects_third_party_claim_and_writes_no_card() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        p.fund(&a, 1_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 100, 1, "包", None).unwrap();

        assert!(
            matches!(
                p.claim_redpacket(&rp, &b),
                Err(crate::PlatformError::Forbidden)
            ),
            "无会话回退包不得对第三方开放领取"
        );
        let packet = p.redpacket(&rp).unwrap().unwrap();
        assert_eq!(packet.claimed, 0, "被拒后名额不变");
        assert_eq!(packet.claimed_total, 0, "被拒后金额不变");

        // 领取被拒、未进资金事务：存储面没有 ephemeral 卡片更新。
        let store = p.message_store().unwrap();
        let (updates, _) = store
            .fetch_ephemeral((wxlike_message::OwnerType::Direct, "d-a~b"), 0, 10)
            .unwrap();
        assert!(updates.is_empty());
    }

    /// R5 #62：群红包（conv 非 `d-` 前缀）的卡片更新必须落 Group 信箱。
    /// 原来硬编码 Direct，群红包卡片更新落进了永不存在的信箱——这里钉住
    /// 前缀推导：群会话走 Group，直聊信箱里不应有这条更新。
    #[test]
    fn group_redpacket_card_update_lands_in_group_owner() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        p.fund(&a, 10_000, "test").unwrap();

        // 真群：领取人必须是成员；群会话 id 不带 d- 前缀 → 属主类型推导为 Group
        let conv = p
            .create_group(&a, "红包群", std::slice::from_ref(&b))
            .unwrap();
        let rp = p.create_redpacket(&a, 300, 2, "包", Some(&conv)).unwrap();
        let _ = p.claim_redpacket(&rp, &b).unwrap();

        let store = p.message_store().unwrap();
        let (updates, _) = store
            .fetch_ephemeral((wxlike_message::OwnerType::Group, conv.as_str()), 0, 10)
            .unwrap();
        assert_eq!(updates.len(), 1, "群红包 claim 写了一条 Group 卡片更新");
        assert_eq!(updates[0].target_msg_id, rp);
        assert!(updates[0].payload.contains(&b));

        // 不能落进 Direct 信箱（原 bug 的形状）
        let (wrong, _) = store
            .fetch_ephemeral((wxlike_message::OwnerType::Direct, conv.as_str()), 0, 10)
            .unwrap();
        assert!(wrong.is_empty(), "群红包卡片更新不应落进 Direct 信箱");

        // 频道主时间线不受影响（不变式 3）
        let (timeline, _) = store
            .fetch((wxlike_message::OwnerType::Group, conv.as_str()), 0, 10)
            .unwrap();
        assert!(timeline.is_empty(), "ephemeral 不占时间线");
    }

    #[test]
    fn corrupt_claimers_record_fails_closed_instead_of_allow_duplicate_claim() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        let conv = crate::direct_conv_id(&a, &b);
        p.fund(&a, 1_000, "test").unwrap();
        // 绑定直聊会话：bob 通过事务外成员校验后进入资金事务，才会撞到损坏的
        // claimers 记录（若用无 conv 回退包，会在事务外就被 fail-closed 拒绝）。
        let rp = p.create_redpacket(&a, 100, 1, "包", Some(&conv)).unwrap();
        {
            let c = p.db().acquire();
            c.execute(
                "UPDATE redpackets SET claimers = 'not-json' WHERE id = ?1",
                crate::storage::params![&rp],
            )
            .unwrap();
        }
        assert!(
            matches!(
                p.claim_redpacket(&rp, &b),
                Err(crate::PlatformError::Internal(_))
            ),
            "损坏领取人名单必须报错回滚，不能按空名单放行"
        );
        assert_eq!(p.redpacket(&rp).unwrap().unwrap().claimed, 0);
    }

    #[test]
    fn refund_with_missing_sender_wallet_rolls_back_sweep() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        p.fund(&a, 1_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 100, 1, "包", None).unwrap();
        {
            let c = p.db().acquire();
            c.execute(
                "DELETE FROM wallets WHERE user_id = ?1",
                crate::storage::params![&a],
            )
            .unwrap();
            c.execute(
                "UPDATE redpackets SET expire_at = ?1 WHERE id = ?2",
                crate::storage::params![1i64, &rp],
            )
            .unwrap();
        }
        assert!(
            matches!(
                p.sweep_expired_redpackets(),
                Err(crate::PlatformError::Internal(_))
            ),
            "退款入账影响 0 行必须整笔回滚"
        );
        assert_eq!(
            p.redpacket(&rp).unwrap().unwrap().status,
            "open",
            "回滚后红包不应停在 expired 且漏退款"
        );
    }

    /// 存量数据兼容（一）：旧版无 conv 红包的 `conv_id == 红包 id` 标记行，
    /// 第三方领取一律 403，名额/金额不动。
    #[test]
    fn legacy_self_id_marker_packet_rejects_third_party_claim() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        p.fund(&a, 1_000, "test").unwrap();
        // create_redpacket(None) 即把 conv_id 存成红包自身 id（旧回退编码）。
        let rp = p.create_redpacket(&a, 100, 1, "旧包", None).unwrap();
        let stored = p.redpacket(&rp).unwrap().unwrap();
        assert_eq!(stored.conv_id, rp, "前置：conv_id 落为自身 id 标记");

        assert!(matches!(
            p.claim_redpacket(&rp, &b),
            Err(crate::PlatformError::Forbidden)
        ));
        let after = p.redpacket(&rp).unwrap().unwrap();
        assert_eq!(after.claimed, 0);
        assert_eq!(after.claimed_total, 0);
    }

    /// 存量数据兼容（二）：更老的行可能是 `conv_id = ''`（表默认值），同样 fail-closed。
    #[test]
    fn legacy_empty_conv_packet_rejects_third_party_claim() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        p.fund(&a, 1_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 100, 1, "旧包", None).unwrap();
        {
            let c = p.db().acquire();
            c.execute(
                "UPDATE redpackets SET conv_id = '' WHERE id = ?1",
                crate::storage::params![&rp],
            )
            .unwrap();
        }
        assert!(matches!(
            p.claim_redpacket(&rp, &b),
            Err(crate::PlatformError::Forbidden)
        ));
        assert_eq!(p.redpacket(&rp).unwrap().unwrap().claimed, 0);
    }

    /// 存量数据兼容（三）：无会话包收紧领取后，未领余额仍由过期 sweep 全额退回
    /// 发送者，资金守恒、不崩、不丢钱——收紧的是“领取入口”，不是退款路径。
    #[test]
    fn legacy_standalone_packet_expiry_refunds_full_total() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        p.fund(&a, 1_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 200, 2, "旧包", None).unwrap();
        {
            let c = p.db().acquire();
            c.execute(
                "UPDATE redpackets SET expire_at = ?1 WHERE id = ?2",
                crate::storage::params![1i64, rp],
            )
            .unwrap();
        }
        assert_eq!(p.sweep_expired_redpackets().unwrap(), 1);
        let packet = p.redpacket(&rp).unwrap().unwrap();
        assert_eq!(packet.status, "expired");
        assert_eq!(packet.claimed_total, 0);
        assert_eq!(p.wallet_balance(&a).unwrap(), 1_000, "全额退回发送者");
        assert_eq!(p.money_supply().unwrap(), 1_000, "资金守恒");
    }
}
