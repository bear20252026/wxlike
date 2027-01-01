//! 账户注销资金闸的 server 组合根实现（#684 Stage 3B-1「三账本彻底合一」）。
//!
//! `wxlike-platform` 不能依赖 `wxlike-commerce`（`wallet_layering_guard` 分层约束），
//! 故在此把唯一账本 `wxlike-commerce` / `wxlike-ledger` 适配成 platform 定义的
//! [`wxlike_platform::AccountFundsGate`]。commerce 句柄已异步化，实现内直接
//! `.await` 域方法，不使用 `block_on` 或独立 runtime（见 `adr28_async_db_guard`）。
//!
//! 语义：可用余额非零 → `wallet not empty`；锁定/托管非零 → `redpacket escrow not
//! settled`。查询错误经 `?` 传播为注销作业失败，绝不映射成 0 静默放行。

use std::sync::Arc;

use wxlike_commerce::{Commerce, Currency};
use wxlike_platform::{AccountFundsGate, PlatformError, Result};

pub(crate) struct CommerceFundsGate {
    commerce: Arc<Commerce>,
}

impl CommerceFundsGate {
    pub(crate) fn new(commerce: Arc<Commerce>) -> Self {
        Self { commerce }
    }
}

#[async_trait::async_trait]
impl AccountFundsGate for CommerceFundsGate {
    async fn available_minor(&self, user_id: &str) -> Result<i64> {
        let balance = self
            .commerce
            .wallet_balance(user_id, Currency::CNY)
            .await
            .map_err(|e| PlatformError::Internal(format!("commerce wallet balance failed: {e}")))?;
        Ok(balance.available_minor)
    }

    async fn locked_minor(&self, user_id: &str) -> Result<i64> {
        let balance = self
            .commerce
            .wallet_balance(user_id, Currency::CNY)
            .await
            .map_err(|e| PlatformError::Internal(format!("commerce wallet balance failed: {e}")))?;
        Ok(balance.locked_minor)
    }
}
