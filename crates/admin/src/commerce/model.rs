use std::sync::Arc;

use crate::audit::AuditLog;
use crate::auth::StepUp;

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
// 域模型（商户隔离）
// ---------------------------------------------------------------------------

/// 调用方能看哪些商户。`All` 只给财务/超管；商户自助账号拿到的是 `Only`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MerchantScope {
    All,
    Only(String),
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
    pub(super) audit: AuditLog,
    pub(super) domain: Arc<wxlike_commerce::Commerce>,
    pub(super) stepup: StepUp,
}
