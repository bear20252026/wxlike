//! 记账、转账、红包与总量核对（WalletLedger）。

use crate::error::Result;
use crate::domain::wallet::WalletIdemOutcome;
use crate::Platform;

/// Wallet 门面：记账、转账、红包与总量核对。
///
/// `fund` / `transfer` / `wallet_balance` 有真实平台外调用（commerce HTTP、
/// ledger 守恒测试）；红包与总量只有验收用例在用，但归同一张账，一并切。
pub trait WalletLedger {
    fn wallet_balance(&self, user_id: &str) -> Result<i64>;
    fn fund(&self, user_id: &str, amount: i64, memo: &str) -> Result<()>;
    fn transfer(&self, from: &str, to: &str, amount: i64, memo: &str) -> Result<String>;
    /// 带幂等键的转账：占位与扣款同一事务；`Replay` 表示命中首次响应。
    fn transfer_idem(
        &self,
        from: &str,
        to: &str,
        amount: i64,
        memo: &str,
        key: &str,
        request_hash: &str,
    ) -> Result<WalletIdemOutcome>;
    fn create_redpacket(
        &self,
        from: &str,
        amount: i64,
        count: i64,
        memo: &str,
        conv_id: Option<&str>,
    ) -> Result<String>;
    /// 带幂等键的红包创建：占位与冻结扣款同一事务。
    fn create_redpacket_idem(
        &self,
        from: &str,
        amount: i64,
        count: i64,
        memo: &str,
        conv_id: Option<&str>,
        key: &str,
        request_hash: &str,
    ) -> Result<WalletIdemOutcome>;
    fn redpacket(&self, id: &str) -> Result<Option<crate::RedpacketRow>>;
    fn claim_redpacket(&self, id: &str, by: &str) -> Result<i64>;
    fn sweep_expired_redpackets(&self) -> Result<usize>;
    fn total_money(&self) -> Result<i64>;
    fn money_supply(&self) -> Result<i64>;
}

impl WalletLedger for Platform {
    fn wallet_balance(&self, user_id: &str) -> Result<i64> {
        Platform::wallet_balance(self, user_id)
    }

    fn fund(&self, user_id: &str, amount: i64, memo: &str) -> Result<()> {
        Platform::fund(self, user_id, amount, memo)
    }

    fn transfer(&self, from: &str, to: &str, amount: i64, memo: &str) -> Result<String> {
        Platform::transfer(self, from, to, amount, memo)
    }

    fn transfer_idem(
        &self,
        from: &str,
        to: &str,
        amount: i64,
        memo: &str,
        key: &str,
        request_hash: &str,
    ) -> Result<WalletIdemOutcome> {
        Platform::transfer_idem(self, from, to, amount, memo, key, request_hash)
    }

    fn create_redpacket(
        &self,
        from: &str,
        amount: i64,
        count: i64,
        memo: &str,
        conv_id: Option<&str>,
    ) -> Result<String> {
        Platform::create_redpacket(self, from, amount, count, memo, conv_id)
    }

    fn create_redpacket_idem(
        &self,
        from: &str,
        amount: i64,
        count: i64,
        memo: &str,
        conv_id: Option<&str>,
        key: &str,
        request_hash: &str,
    ) -> Result<WalletIdemOutcome> {
        Platform::create_redpacket_idem(
            self, from, amount, count, memo, conv_id, key, request_hash,
        )
    }

    fn redpacket(&self, id: &str) -> Result<Option<crate::RedpacketRow>> {
        Platform::redpacket(self, id)
    }

    fn claim_redpacket(&self, id: &str, by: &str) -> Result<i64> {
        Platform::claim_redpacket(self, id, by)
    }

    fn sweep_expired_redpackets(&self) -> Result<usize> {
        Platform::sweep_expired_redpackets(self)
    }

    fn total_money(&self) -> Result<i64> {
        Platform::total_money(self)
    }

    fn money_supply(&self) -> Result<i64> {
        Platform::money_supply(self)
    }
}
