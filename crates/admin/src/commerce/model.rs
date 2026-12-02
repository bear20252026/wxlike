use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::audit::AuditLog;
use crate::auth::StepUp;
use crate::error::{AdminError, Result};
use crate::store::Store;
use crate::upstream::{self, Upstream};

/// 超过这个金额（分）要两个不同审批人。50 万分 = ¥5000。
pub(super) const DUAL_APPROVAL_THRESHOLD_CENTS: i64 = 500_000;

pub(super) fn mask_payout(raw: &str) -> String {
    let digits: Vec<char> = raw.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if digits.len() <= 4 {
        return "*".repeat(digits.len());
    }
    let tail: String = digits[digits.len() - 4..].iter().collect();
    format!("****{tail}")
}

// ---------------------------------------------------------------------------
// 域侧端口（资金动作）
// ---------------------------------------------------------------------------

#[async_trait]
pub trait MoneyPort: Send + Sync {
    /// 放行一笔退款。返回域侧回执号。`actor` 进上游的 `x-admin-actor`，
    /// 归因必须落在真正批准的人身上（M-11）。
    async fn apply_refund(
        &self,
        actor: &str,
        refund_id: &str,
        order_id: &str,
        amount_cents: i64,
    ) -> Result<String>;
}

pub struct HttpMoneyPort {
    upstream: Upstream,
}

impl HttpMoneyPort {
    pub fn new(upstream: Upstream) -> Self {
        Self { upstream }
    }
}

#[async_trait]
impl MoneyPort for HttpMoneyPort {
    async fn apply_refund(
        &self,
        actor: &str,
        refund_id: &str,
        order_id: &str,
        amount_cents: i64,
    ) -> Result<String> {
        upstream::check_target(order_id)?;
        let idempotency_key = format!("refund:{refund_id}");
        let reply = self
            .upstream
            .call_with_idempotency(
                "POST",
                &format!("/api/admin/commerce/refunds/{refund_id}/apply"),
                actor,
                Some(serde_json::json!({"order_id": order_id, "amount_cents": amount_cents})),
                Some(&idempotency_key),
            )
            .await?;
        Ok(reply.reference())
    }
}

#[derive(Default)]
pub struct FixtureMoneyPort {
    pub calls: std::sync::Mutex<Vec<(String, i64)>>,
    /// 每次出账带的操作者，供测试断言 actor 真的透到了域侧（M-11）。
    pub actors: std::sync::Mutex<Vec<String>>,
    pub fail_next: std::sync::Mutex<Option<AdminError>>,
}

impl FixtureMoneyPort {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn fail_next(&self, err: AdminError) {
        *self.fail_next.lock().unwrap() = Some(err);
    }

    pub fn actors(&self) -> Vec<String> {
        self.actors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn calls(&self) -> Vec<(String, i64)> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl MoneyPort for FixtureMoneyPort {
    async fn apply_refund(
        &self,
        actor: &str,
        refund_id: &str,
        _order_id: &str,
        amount_cents: i64,
    ) -> Result<String> {
        if let Some(err) = self.fail_next.lock().unwrap().take() {
            return Err(err);
        }
        self.actors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(actor.to_string());
        self.calls
            .lock()
            .unwrap()
            .push((refund_id.to_string(), amount_cents));
        Ok(format!("fixture:refund:{refund_id}"))
    }
}

// ---------------------------------------------------------------------------
// 模型
// ---------------------------------------------------------------------------

/// 调用方能看哪些商户。`All` 只给财务/超管；商户自助账号拿到的是 `Only`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MerchantScope {
    All,
    Only(String),
}

impl MerchantScope {
    pub(super) fn allows(&self, merchant_id: &str) -> bool {
        match self {
            MerchantScope::All => true,
            MerchantScope::Only(id) => id == merchant_id,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Merchant {
    pub id: String,
    pub name: String,
    pub state: String,
    pub payout_masked: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Order {
    pub id: String,
    pub merchant_id: String,
    pub internal_no: String,
    pub external_no: String,
    pub amount_cents: i64,
    pub currency: String,
    pub state: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Refund {
    pub id: String,
    pub order_id: String,
    pub amount_cents: i64,
    pub state: String,
    pub reason: String,
    pub requested_by: String,
    pub approved_by: Option<String>,
    pub second_approver: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ReconDiff {
    pub id: String,
    pub batch: String,
    pub external_no: String,
    pub internal_no: String,
    pub kind: String,
    pub amount_delta_cents: i64,
    pub state: String,
    pub note: String,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct JournalEntry {
    pub id: String,
    pub entry_no: String,
    pub account: String,
    pub direction: String,
    pub amount_cents: i64,
    pub memo: String,
    pub source: String,
    pub created_by: String,
    pub created_at: i64,
}

/// 一条分录的输入。
#[derive(Clone, Debug, Deserialize)]
pub struct JournalLine {
    pub account: String,
    /// `debit` 或 `credit`。
    pub direction: String,
    pub amount_cents: i64,
}

#[derive(Clone, Debug, Default)]
pub struct OrderFilter {
    pub merchant_id: Option<String>,
    pub state: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Card {
    pub id: String,
    pub merchant_id: String,
    pub title: String,
    pub face_value_cents: i64,
    pub state: String,
    pub issued_at: i64,
}

// ---------------------------------------------------------------------------
// 服务
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct CommerceService {
    pub(super) store: Store,
    pub(super) audit: AuditLog,
    pub(super) port: Arc<dyn MoneyPort>,
    pub(super) stepup: StepUp,
}
