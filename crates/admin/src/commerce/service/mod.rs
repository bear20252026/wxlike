use rusqlite::params;

use crate::audit::AuditLog;
use crate::audit::Draft;
use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::rbac::Role;
use crate::read::{now_ms, page_limit, Bind, Clause, Paged};
use crate::store::Store;
use crate::upstream;

use super::helpers::{
    csv_cell, ensure_refund_capacity, insert_journal_lines, insert_refund, redeem_value,
    refund_approvers, refund_by_idem, row_to_order, row_to_refund, validate_journal,
    validate_refund_request,
};
use super::model::{mask_payout, DUAL_APPROVAL_THRESHOLD_CENTS};
use super::*;

/// [`CommerceService::approve_refund_prepare`] 的结论：幂等命中直接返回，
/// 否则带着审批人判定进入"出账 await → 落库"两段。私有搬运形状。
enum RefundPrep {
    Done(Refund),
    Proceed {
        refund: Refund,
        first: Option<String>,
        second: Option<String>,
        needs_two: bool,
        /// true = 本段要真的调域侧出账；false = 只记 partially_approved。
        apply: bool,
    },
}

/// 处理差异的入参校验：说明必填、决策只能三选一。
fn check_diff_input(note: &str, decision: &str) -> Result<()> {
    if note.trim().is_empty() {
        return Err(AdminError::bad_input("处理差异必须写说明（复核要看）"));
    }
    let allowed = ["matched", "adjusted", "ignored"];
    if !allowed.contains(&decision) {
        return Err(AdminError::bad_input(format!(
            "decision 只能是 {}",
            allowed.join("/")
        )));
    }
    Ok(())
}

/// 读差异当前状态，只有 `open` 才允许处理。
fn open_diff_state(store: &Store, diff_id: &str) -> Result<String> {
    let conn = store.lock();
    let before: String = conn
        .query_row(
            "SELECT state FROM g14_recon_diff WHERE id = ?1",
            [diff_id],
            |r| r.get::<_, String>(0),
        )
        .map_err(|_| AdminError::NotFound)?;
    if before != "open" {
        return Err(AdminError::bad_input(format!(
            "差异已经是 {before}，不能重复处理"
        )));
    }
    Ok(before)
}

fn set_diff_state(
    store: &Store,
    actor: &str,
    diff_id: &str,
    decision: &str,
    note: &str,
) -> Result<()> {
    store.lock().execute(
        "UPDATE g14_recon_diff SET state = ?2, note = ?3, resolved_by = ?4, resolved_at = ?5 \
         WHERE id = ?1",
        params![diff_id, decision, note.trim(), actor, now_ms()],
    )?;
    Ok(())
}

service_new!(CommerceService, MoneyPort);

// 职责子模块：商户商品、退款审批、对账、补账分录、导出。
mod export;
mod journal;
mod merchant;
mod reconcile;
mod refund;
pub(crate) use refund::{RequestRefundInput, ReserveRefundInput};

impl CommerceService {
    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }
}
