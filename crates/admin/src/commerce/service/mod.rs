use crate::audit::AuditLog;
use crate::audit::Draft;
use crate::auth::Role;
use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::read::{page_limit, Paged};
use crate::store::Store;

use super::helpers::domain;
use super::*;

impl CommerceService {
    pub fn domain(&self) -> &std::sync::Arc<wxlike_commerce::Commerce> {
        &self.domain
    }

    pub fn new(
        _store: Store,
        audit: AuditLog,
        domain: std::sync::Arc<wxlike_commerce::Commerce>,
        stepup: crate::auth::StepUp,
    ) -> Self {
        Self {
            audit,
            domain,
            stepup,
        }
    }
}

// 职责子模块：商户商品、退款审批、对账、导出。
mod export;
mod merchant;
mod reconcile;
pub(super) mod refund;
pub(crate) use refund::RequestRefundInput;

impl CommerceService {
    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    /// 健康面计数：直接查询 commerce 域公开读面（admin 不再持有 g14_* 表）。
    pub fn health_counts(&self) -> Result<(i64, i64)> {
        let refunds = domain(self.domain.merchant_refunds())?.len() as i64;
        let diffs = domain(self.domain.recon_exceptions_for_admin(None))?
            .into_iter()
            .filter(|e| e.status == "open")
            .count() as i64;
        Ok((refunds, diffs))
    }
}
