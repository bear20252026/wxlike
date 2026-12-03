//! 支付意图、二维码与供应商回调。
//!
//! 关键约束：
//! * 供应商网络调用永远在数据库事务之外；
//! * 成功入账只在收到"成功"证据时发生，未知状态不本地写已支付；
//! * 业务键 + 请求摘要保证重复提交只产生一笔；
//! * 回调按原始 body 验签、校验时间窗、事件 ID 去重，状态只向前走。
//!
//! 拆分说明：意图生命周期与付款/票据（[`intents`]）、回调验签与台账
//! （[`webhook`]）、成功入账分录（[`capture`]）与行映射（[`store`]）分在兄弟
//! 子模块；公开类型仍由 `payments` 根模块暴露，`crate::payments::PaymentIntent`
//! 等路径保持不变。

use serde::Deserialize;
use wxlike_ledger::Money;

mod capture;
mod intents;
mod store;
mod webhook;

/// 支付意图状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentStatus {
    Created,
    Pending,
    Succeeded,
    Failed,
    Expired,
    PartiallyRefunded,
    Refunded,
}

impl IntentStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Pending => "pending",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Expired => "expired",
            Self::PartiallyRefunded => "partially_refunded",
            Self::Refunded => "refunded",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "created" => Some(Self::Created),
            "pending" => Some(Self::Pending),
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "expired" => Some(Self::Expired),
            "partially_refunded" => Some(Self::PartiallyRefunded),
            "refunded" => Some(Self::Refunded),
            _ => None,
        }
    }
}

/// 资金方向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentDirection {
    /// 用户充值。
    Topup,
    /// 订单收款。
    Order,
}

impl IntentDirection {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Topup => "topup",
            Self::Order => "order",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "topup" => Some(Self::Topup),
            "order" => Some(Self::Order),
            _ => None,
        }
    }
}

/// 支付意图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaymentIntent {
    pub id: String,
    pub direction: IntentDirection,
    pub actor_id: String,
    pub payee_id: String,
    pub amount: Money,
    pub status: IntentStatus,
    pub provider_ref: Option<String>,
    pub refunded_minor: i64,
    pub expires_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

impl PaymentIntent {
    /// 可退金额。
    #[must_use]
    pub fn refundable(&self) -> Money {
        Money::from_minor(
            (self.amount.minor() - self.refunded_minor).max(0),
            self.amount.currency(),
        )
    }
}

/// 二维码票据：明文只返回一次，库存只保存签名所需的摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaymentTicket {
    pub intent_id: String,
    pub token: String,
    pub expires_at: i64,
}

/// 回调处理结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookOutcome {
    pub event_id: String,
    pub applied: bool,
    pub status: IntentStatus,
}

/// 带 `operation_id` 的供应商回调信封。
///
/// `operation_id` 是平台统一的长操作把手（见
/// `docs/full-platform-delivery/01_contracts_and_data.md` 与 G15-05）：
/// 供应商对同一次业务结果的所有重试都必须复用同一个 `operation_id`，
/// 换 `operation_id` 再投同一 `event_id` 会被事件去重拒绝。
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CallbackEnvelope {
    pub operation_id: String,
    pub event_id: String,
    pub intent_id: String,
    pub kind: String,
    pub provider_ref: String,
    /// 整数最小单位；本契约不接受浮点金额。
    pub amount_minor: i64,
    pub currency: String,
    pub timestamp_ms: i64,
}

impl CallbackEnvelope {
    /// 业务内容摘要：绑定操作与业务字段。
    ///
    /// 刻意不含 `timestamp_ms`——那是投递元数据而非业务内容；供应商用新
    /// 时间戳重签同一次结果仍算重放（返回首次结果），而金额/类别/事件号
    /// 任一变化都会触发 [`crate::CommerceError::IdempotencyConflict`]。
    #[must_use]
    pub fn digest(&self) -> String {
        crate::store::digest_hex(&[
            CALLBACK_DIGEST_VERSION,
            &self.operation_id,
            &self.event_id,
            &self.intent_id,
            &self.kind,
            &self.provider_ref,
            &self.amount_minor.to_string(),
            &self.currency,
        ])
    }

    /// 幂等键：`operation_id` 全库唯一，作用域前缀避免与其它命令撞键。
    #[must_use]
    pub fn business_key(&self) -> String {
        format!("callback:{}", self.operation_id)
    }

    /// 事件去重用的载荷摘要，与不带 `operation_id` 的旧回调同一规范，
    /// 保证两条入口共享一套事件表去重语义。
    #[must_use]
    pub fn event_digest(&self) -> String {
        crate::store::digest_hex(&[
            &self.event_id,
            &self.intent_id,
            &self.kind,
            &self.provider_ref,
            &self.amount_minor.to_string(),
            &self.currency,
        ])
    }

    fn payload(&self) -> WebhookPayload {
        WebhookPayload {
            event_id: self.event_id.clone(),
            intent_id: self.intent_id.clone(),
            kind: self.kind.clone(),
            provider_ref: self.provider_ref.clone(),
            amount_minor: self.amount_minor,
            currency: self.currency.clone(),
            timestamp_ms: self.timestamp_ms,
        }
    }
}

/// 回调端点的处理结果；`replayed` 为真表示本次没有产生任何副作用。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CallbackOutcome {
    pub operation_id: String,
    pub event_id: String,
    pub intent_id: String,
    pub kind: String,
    pub applied: bool,
    pub replayed: bool,
    pub status: String,
    pub reason: String,
}

impl CallbackOutcome {
    /// 供重放路径回填：库里存的是首次结果，本次是重复投递。
    #[must_use]
    fn mark_replayed(self) -> Self {
        Self {
            replayed: true,
            ..self
        }
    }
}

/// 操作台账里一行回调记录（值对象的只读视图）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallbackRecord {
    pub outcome: CallbackOutcome,
    pub received_at: i64,
}

#[derive(Clone, Debug)]
pub(super) struct IntentRow {
    pub(super) intent: PaymentIntent,
    pub(super) nonce_hash: String,
}

const CALLBACK_DIGEST_VERSION: &str = "callback-v1";

#[derive(Deserialize)]
pub(super) struct WebhookPayload {
    pub(super) event_id: String,
    pub(super) intent_id: String,
    pub(super) kind: String,
    pub(super) provider_ref: String,
    pub(super) amount_minor: i64,
    pub(super) currency: String,
    pub(super) timestamp_ms: i64,
}
