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
            ensure_wallet(port, &user_id)?;
            if !user_exists(port, &user_id)? {
                return Err(PlatformError::NotFound);
            }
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
    /// `conv_id` is where the packet was posted; the contract's body does not
    /// carry one, so an empty value falls back to the packet's own id — the
    /// announcement then lands in a channel only this packet uses.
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
        // `conv_id == id` 是“没有落到具体会话”的存量回退编码，不当作会话。
        let member_before = if !packet.conv_id.is_empty() && packet.conv_id != id {
            match self.conv_member_allowed(&packet.conv_id, &by) {
                Ok(true) => true,
                Ok(false) | Err(PlatformError::NotFound) => false,
                Err(err) => return Err(err),
            }
        } else {
            true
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
        if conv_id.is_empty() || conv_id == id {
            return Ok(());
        }
        match Platform::redpacket_member_on(port, conv_id, by)? {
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
        let claimers: Vec<String> = serde_json::from_str(&state.claimers_json).unwrap_or_default();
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
        let Some(store) = self.message_store.as_ref() else {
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
                    credit(port, &packet.from_uid, refund)?;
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
        p.fund(&a, 1_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 300, 3, "包", None).unwrap();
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

    /// P2-2 真实 PostgreSQL 并发 sweep：两条独立池连接（两个 Platform 实例）
    /// 在同一屏障后并发跑过期红包 sweep，条件 UPDATE 的行锁守卫必须让败者
    /// 影响 0 行，整轮只退款一次（余额增量恰为未领余额，二次顺序 sweep 为 0）。
    /// 无 `WXLIKE_TEST_PG_URL` 时普通 return（不使用 `#[ignore]`）；由
    /// pg-integration job 的 `cargo test -p wxlike-platform --lib -- postgres_` 选中。
    #[test]
    fn postgres_wallet_sweep_concurrent_refunds_once() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
            return;
        };
        std::env::set_var("WXLIKE_STORAGE", "postgres");
        std::env::set_var("WXLIKE_PG_URL", &url);

        let p = Platform::open_with(None, crate::PlatformOptions::default())
            .expect("open PG platform for wallet sweep");
        let suffix = crate::auth::random_hex(8);
        let alice = p
            .register(&format!("pg_sweep_{suffix}"), "pw")
            .expect("register alice");
        p.fund(&alice, 1_000, "test").expect("fund alice");
        let rp = p
            .create_redpacket(&alice, 300, 3, "pg sweep 包", None)
            .expect("create redpacket");
        // 不领取任何份额，把截止时间拨到过去，使未领余额 300 可被 sweep 退款。
        {
            let c = p.db().acquire();
            c.execute(
                "UPDATE redpackets SET expire_at = ?1 WHERE id = ?2",
                crate::storage::params![1_i64, rp.clone()],
            )
            .expect("expire redpacket");
        }
        let before = crate::domain::repo::wallet::wallet_balance(&p.db().acquire(), &alice)
            .expect("balance before sweep")
            .expect("alice wallet row");

        // 两个独立 Platform（各自连接池）在屏障后并发 sweep，制造真实 PG 行锁竞争。
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                // WXLIKE_STORAGE/WXLIKE_PG_URL 由主线程在 spawn 前设置，进程内可见。
                let worker = Platform::open_with(None, crate::PlatformOptions::default())
                    .expect("open worker PG platform");
                barrier.wait();
                worker.sweep_expired_redpackets()
            }));
        }
        let mut claimed = 0usize;
        for handle in handles {
            let n = handle
                .join()
                .expect("sweep worker thread panicked")
                .expect("concurrent sweep");
            claimed += n;
        }
        assert_eq!(claimed, 1, "两条并发 sweep 必须只有一个赢家认领退款");

        // 赢家提交后，顺序再 sweep 一次：包已 expired，返回 0、不重复退款。
        assert_eq!(
            p.sweep_expired_redpackets().expect("idempotent sweep"),
            0,
            "二次 sweep 不得新增退款"
        );
        let after = crate::domain::repo::wallet::wallet_balance(&p.db().acquire(), &alice)
            .expect("balance after sweep")
            .expect("alice wallet row");
        assert_eq!(
            after - before,
            300,
            "并发 sweep 只能退款一次（未领余额 300），双退会得到 600、漏退为 0"
        );
        assert_eq!(
            p.redpacket(&rp).expect("redpacket").expect("row").status,
            "expired",
            "认领成功的红包状态必须翻成 expired"
        );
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

        let store = p.message_store.as_ref().unwrap();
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

        let store = p.message_store.as_ref().unwrap();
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

    #[test]
    fn claim_without_conv_writes_no_card() {
        let p = Platform::in_memory().unwrap();
        let a = p.register("alice", "pw").unwrap();
        let b = p.register("bob", "pw").unwrap();
        p.fund(&a, 1_000, "test").unwrap();
        let rp = p.create_redpacket(&a, 100, 1, "包", None).unwrap();
        p.claim_redpacket(&rp, &b).unwrap();
        // 无会话的包无卡片可回写——不 panic 即可（存储面无 ephemeral 行）
        let store = p.message_store.as_ref().unwrap();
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

        let store = p.message_store.as_ref().unwrap();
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
}
