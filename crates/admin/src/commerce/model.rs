use std::sync::Arc;

use async_trait::async_trait;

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
        *crate::lock_or_recover(&self.fail_next) = Some(err);
    }

    pub fn actors(&self) -> Vec<String> {
        crate::lock_or_recover(&self.actors).clone()
    }

    pub fn calls(&self) -> Vec<(String, i64)> {
        crate::lock_or_recover(&self.calls).clone()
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
        if let Some(err) = crate::lock_or_recover(&self.fail_next).take() {
            return Err(err);
        }
        crate::lock_or_recover(&self.actors).push(actor.to_string());
        crate::lock_or_recover(&self.calls).push((refund_id.to_string(), amount_cents));
        Ok(format!("fixture:refund:{refund_id}"))
    }
}

// ---------------------------------------------------------------------------
// 域模型（商户隔离）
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

/// 订单列表查询入参（非持久化行，端口层无对应结构，保留在 admin 侧）。
#[derive(Clone, Debug, Default)]
pub struct OrderFilter {
    pub merchant_id: Option<String>,
    pub state: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<i64>,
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
