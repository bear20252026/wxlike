//! 充值、提现、退款与对账。
//!
//! 出款类动作统一"先冻结、再调供应商、成功才转正式分录"：供应商超时
//! 时资金保持冻结且状态为处理中，重试使用同一幂等键，绝不重复出款。
//!
//! 拆分说明：充值（`topup`）、提现（`withdrawal`）、退款（`refund`）与
//! 对账（`reconciliation`）的 `impl Commerce` 方法分在兄弟子模块；公开数据
//! 类型仍定义在本根模块，`crate::settlement::Topup` 等路径保持不变。

use wxlike_ledger::Money;

use crate::error::{CommerceError, Result};
use crate::payments::IntentStatus;

mod reconciliation;
mod record;
mod refund;
mod topup;
mod withdrawal;

/// 充值单状态：与支付意图同一套状态机（充值单是对本人收款的意图）。
pub type TopupStatus = IntentStatus;

/// 充值单。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topup {
    pub id: String,
    pub actor_id: String,
    pub intent_id: String,
    pub amount: Money,
    pub status: TopupStatus,
    pub provider_ref: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 提现单状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WithdrawalStatus {
    Pending,
    Processing,
    Paid,
    Failed,
}

impl WithdrawalStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Processing => "processing",
            Self::Paid => "paid",
            Self::Failed => "failed",
        }
    }

    pub(crate) fn parse(raw: &str) -> Result<Self> {
        match raw {
            "pending" => Ok(Self::Pending),
            "processing" => Ok(Self::Processing),
            "paid" => Ok(Self::Paid),
            "failed" => Ok(Self::Failed),
            _ => Err(CommerceError::BadInput("stored withdrawal status".into())),
        }
    }
}

/// 提现单。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Withdrawal {
    pub id: String,
    pub actor_id: String,
    pub amount: Money,
    pub status: WithdrawalStatus,
    pub account_ref: String,
    pub provider_ref: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 退款状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefundStatus {
    Processing,
    Succeeded,
    Failed,
}

impl RefundStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Processing => "processing",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }

    pub(crate) fn parse(raw: &str) -> Result<Self> {
        match raw {
            "processing" => Ok(Self::Processing),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            _ => Err(CommerceError::BadInput("stored refund status".into())),
        }
    }
}

/// 退款单。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refund {
    pub id: String,
    pub intent_id: String,
    pub actor_id: String,
    pub amount: Money,
    pub status: RefundStatus,
    pub provider_ref: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 对账差异。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReconciliationException {
    pub id: String,
    pub run_id: String,
    pub provider_ref: String,
    pub local_kind: String,
    pub local_id: String,
    pub amount: Money,
    pub reason: String,
    pub status: String,
    pub resolved_by: Option<String>,
    pub approval_ref: Option<String>,
    pub journal_key: Option<String>,
    pub created_at: i64,
}

/// 对账结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReconciliationReport {
    pub run_id: String,
    pub checked: usize,
    pub exceptions: Vec<ReconciliationException>,
}
