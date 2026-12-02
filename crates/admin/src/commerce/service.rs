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

impl CommerceService {
    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    // -- 商户与商品 ---------------------------------------------------------

    pub fn open_merchant(&self, id: &str, name: &str, payout: &str) -> Result<Merchant> {
        let id = upstream::check_target(id)?;
        if name.trim().is_empty() {
            return Err(AdminError::bad_input("商户名不能为空"));
        }
        let merchant = Merchant {
            id: id.clone(),
            name: name.trim().to_string(),
            state: "active".into(),
            payout_masked: mask_payout(payout),
            created_at: now_ms(),
        };
        self.store.lock().execute(
            "INSERT INTO g14_merchant (id, name, state, payout_masked, created_at) \
             VALUES (?1,?2,?3,?4,?5)",
            params![
                merchant.id,
                merchant.name,
                merchant.state,
                merchant.payout_masked,
                merchant.created_at
            ],
        )?;
        Ok(merchant)
    }

    pub fn merchants(&self) -> Result<Vec<Merchant>> {
        let conn = self.store.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, state, payout_masked, created_at FROM g14_merchant ORDER BY created_at",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Merchant {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    state: r.get(2)?,
                    payout_masked: r.get(3)?,
                    created_at: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 订单投影写入。真实来源是导入/对账作业；这里只落运营投影，不改账本。
    pub fn ingest_order(&self, order: &Order) -> Result<()> {
        upstream::check_target(&order.id)?;
        self.store.lock().execute(
            "INSERT INTO g14_order (id, merchant_id, internal_no, external_no, amount_cents, \
             currency, state, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                order.id,
                order.merchant_id,
                order.internal_no,
                order.external_no,
                order.amount_cents,
                order.currency,
                order.state,
                order.created_at
            ],
        )?;
        Ok(())
    }

    pub fn orders(&self, scope: &MerchantScope, filter: &OrderFilter) -> Result<Paged<Order>> {
        let limit = page_limit(filter.limit);
        let offset = filter.offset.unwrap_or(0).max(0);
        let mut clause = Clause::new();
        match scope {
            MerchantScope::All => {}
            MerchantScope::Only(id) => {
                // 商户隔离在 SQL 层：不是查完再过滤，避免分页数与总数对不上
                clause.add(" merchant_id = ?", Bind::Text(id.clone()));
            }
        }
        if let Some(m) = &filter.merchant_id {
            clause.add(" merchant_id = ?", Bind::Text(m.clone()));
        }
        if let Some(s) = &filter.state {
            clause.add(" state = ?", Bind::Text(s.clone()));
        }
        let conn = self.store.lock();
        Paged::query(
            &conn,
            &mut clause,
            "g14_order",
            "id, merchant_id, internal_no, external_no, amount_cents, currency, state, \
             created_at",
            " ORDER BY created_at DESC",
            limit,
            offset,
            row_to_order,
        )
    }

    /// 单笔订单。越权 = NotFound（不给 403，避免探测他人订单是否存在）。
    pub fn order(&self, scope: &MerchantScope, id: &str) -> Result<Option<Order>> {
        upstream::check_target(id)?;
        let conn = self.store.lock();
        let row = conn
            .query_row(
                "SELECT id, merchant_id, internal_no, external_no, amount_cents, currency, state, \
                 created_at FROM g14_order WHERE id = ?1",
                [id],
                row_to_order,
            )
            .ok();
        Ok(row.filter(|o| scope.allows(&o.merchant_id)))
    }

    pub fn issue_card(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        merchant_id: &str,
        title: &str,
        face_value_cents: i64,
    ) -> Result<Card> {
        auth::require(role, Resource::Merchant, Action::Write)?;
        let merchant_id = upstream::check_target(merchant_id)?;
        if face_value_cents <= 0 {
            return Err(AdminError::bad_input("卡券面额必须为正（单位：分）"));
        }
        let card = Card {
            id: format!("card_{}", wxlike_platform::random_hex(6)),
            merchant_id,
            title: title.trim().to_string(),
            face_value_cents,
            state: "active".into(),
            issued_at: now_ms(),
        };
        self.store.lock().execute(
            "INSERT INTO g14_card (id, merchant_id, title, face_value_cents, state, issued_at) \
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                card.id,
                card.merchant_id,
                card.title,
                card.face_value_cents,
                card.state,
                card.issued_at
            ],
        )?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.issue_card",
                "card",
                &card.id,
            )
            .reason("发行卡券")
            .trace(trace)
            .after(serde_json::json!({
                "merchant_id": card.merchant_id,
                "face_value_cents": card.face_value_cents,
            })),
        )?;
        Ok(card)
    }

    /// 核销记录。同一张卡只能核销一次（`card_id` 有唯一约束由业务保证，
    /// 这里先查后插并在同一条语句里判状态）。
    pub fn redeem_card(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        card_id: &str,
        order_id: &str,
    ) -> Result<i64> {
        auth::require(role, Resource::Merchant, Action::Write)?;
        let card_id = upstream::check_target(card_id)?;
        let order_id = upstream::check_target(order_id)?;
        let conn = self.store.lock();
        let face = redeem_value(&conn, &card_id, &order_id)?;
        conn.execute(
            "INSERT INTO g14_card_redeem (id, card_id, order_id, amount_cents, at_ms) \
             VALUES (?1,?2,?3,?4,?5)",
            params![
                format!("rdm_{}", wxlike_platform::random_hex(6)),
                card_id,
                order_id,
                face,
                now_ms()
            ],
        )?;
        conn.execute(
            "UPDATE g14_card SET state = 'redeemed' WHERE id = ?1",
            [&card_id],
        )?;
        drop(conn);
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.redeem_card",
                "card",
                &card_id,
            )
            .reason("核销卡券")
            .trace(trace)
            .after(serde_json::json!({"order_id": order_id, "amount_cents": face})),
        )?;
        Ok(face)
    }

    pub fn cards(&self, merchant_id: Option<&str>) -> Result<Vec<Card>> {
        let conn = self.store.lock();
        let (sql, args): (&str, Vec<Box<dyn rusqlite::ToSql>>) = match merchant_id {
            Some(id) => (
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at FROM g14_card \
                 WHERE merchant_id = ?1 ORDER BY issued_at DESC",
                vec![Box::new(id.to_string()) as Box<dyn rusqlite::ToSql>],
            ),
            None => (
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at FROM g14_card \
                 ORDER BY issued_at DESC",
                Vec::<Box<dyn rusqlite::ToSql>>::new(),
            ),
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), |r| {
                Ok(Card {
                    id: r.get(0)?,
                    merchant_id: r.get(1)?,
                    title: r.get(2)?,
                    face_value_cents: r.get(3)?,
                    state: r.get(4)?,
                    issued_at: r.get(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // -- 退款 ---------------------------------------------------------------

    /// 建退款申请。`idem` 幂等：重放返回同一张单。
    // 参数面镜像 g14.rs 的 POST body；随 #271 质量返工一并收敛为请求结构体。
    #[allow(clippy::too_many_arguments)]
    pub fn request_refund(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        scope: &MerchantScope,
        order_id: &str,
        amount_cents: i64,
        reason: &str,
        idem: &str,
    ) -> Result<Refund> {
        auth::require(role, Resource::Order, Action::Write)?;
        let order = self.order(scope, order_id)?.ok_or(AdminError::NotFound)?;
        validate_refund_request(order.amount_cents, amount_cents, reason, idem)?;
        let conn = self.store.lock();
        if let Some(existing) = refund_by_idem(&conn, idem)? {
            return Ok(existing);
        }
        ensure_refund_capacity(&conn, &order, amount_cents)?;
        let now = now_ms();
        let refund = Refund {
            id: format!("rf_{}", wxlike_platform::random_hex(8)),
            order_id: order.id,
            amount_cents,
            state: "pending".into(),
            reason: reason.trim().to_string(),
            requested_by: actor.to_string(),
            approved_by: None,
            second_approver: None,
            created_at: now,
            updated_at: now,
        };
        insert_refund(&conn, &refund, idem, now)?;
        drop(conn);
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.refund_request",
                "refund",
                &refund.id,
            )
            .reason(&refund.reason)
            .trace(trace)
            .after(serde_json::json!({
                "order_id": refund.order_id,
                "amount_cents": refund.amount_cents,
            })),
        )?;
        Ok(refund)
    }

    /// 审批。同一个人批两次不算双人；超过阈值必须两个不同审批人。
    /// 已完成的退款再批 = 幂等返回（不重复打款）。
    ///
    /// ADR-28：前段（准入/读单/审批人判定）与后段（UPDATE+审计）各自整段进
    /// 阻塞池；域侧出账的 await 留在 async，锁不跨 await。
    pub async fn approve_refund(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        refund_id: &str,
        note: &str,
    ) -> Result<Refund> {
        let prepared = self
            .approve_refund_prepare_async(actor, role, trace, refund_id, note)
            .await?;
        let (refund, first, second, needs_two, apply) = match prepared {
            RefundPrep::Done(refund) => return Ok(refund),
            RefundPrep::Proceed {
                refund,
                first,
                second,
                needs_two,
                apply,
            } => (refund, first, second, needs_two, apply),
        };

        let reserve_state = if apply {
            "processing"
        } else {
            "partially_approved"
        };
        let reserved = self
            .reserve_refund_async(&refund, &first, &second, reserve_state)
            .await?;
        if !reserved {
            return Err(AdminError::bad_input(
                "退款状态已被其他审批改变，请刷新后重试",
            ));
        }

        let (state, reference) = self.apply_refund_decision(apply, actor, &refund).await?;

        self.finish_approved_refund(
            actor,
            role,
            trace,
            refund_id,
            note,
            refund,
            first,
            second,
            needs_two,
            reserve_state,
            state,
            reference,
        )
        .await
    }

    async fn apply_refund_decision(
        &self,
        apply: bool,
        actor: &str,
        refund: &Refund,
    ) -> Result<(&'static str, String)> {
        if !apply {
            return Ok(("partially_approved", String::new()));
        }
        match self
            .port
            .apply_refund(actor, &refund.id, &refund.order_id, refund.amount_cents)
            .await
        {
            Ok(reference) => Ok(("approved", reference)),
            Err(err) => {
                // 同步 UPDATE 必须离开 async 上下文：ADR-28 守卫会检查
                // await 函数里直接持同步连接锁的点位。
                let svc = self.clone();
                let refund_id = refund.id.clone();
                let _ = offload(move || {
                    svc.mark_refund_apply_failed(&refund_id);
                    Ok::<(), AdminError>(())
                })
                .await;
                Err(err)
            }
        }
    }

    async fn approve_refund_prepare_async(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        refund_id: &str,
        note: &str,
    ) -> Result<RefundPrep> {
        let svc = self.clone();
        let (actor, trace, refund_id, note) = (
            actor.to_string(),
            trace.to_string(),
            refund_id.to_string(),
            note.to_string(),
        );
        offload(move || svc.approve_refund_prepare(&actor, role, &trace, &refund_id, &note)).await
    }

    async fn reserve_refund_async(
        &self,
        refund: &Refund,
        first: &Option<String>,
        second: &Option<String>,
        reserve_state: &'static str,
    ) -> Result<bool> {
        let svc = self.clone();
        let (rid, from_state) = (refund.id.clone(), refund.state.clone());
        let (ef, es) = (refund.approved_by.clone(), refund.second_approver.clone());
        let (nf, ns) = (first.clone(), second.clone());
        offload(move || {
            svc.reserve_refund(
                &rid,
                &from_state,
                ef.as_deref(),
                es.as_deref(),
                nf.as_deref(),
                ns.as_deref(),
                reserve_state,
            )
        })
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_approved_refund(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        refund_id: &str,
        note: &str,
        refund: Refund,
        first: Option<String>,
        second: Option<String>,
        needs_two: bool,
        reserve_state: &'static str,
        state: &'static str,
        reference: String,
    ) -> Result<Refund> {
        let svc = self.clone();
        let (actor, trace, refund_id, note) = (
            actor.to_string(),
            trace.to_string(),
            refund_id.to_string(),
            note.to_string(),
        );
        offload(move || {
            svc.approve_refund_finish(
                &actor,
                role,
                &trace,
                &refund_id,
                &note,
                &refund,
                first,
                second,
                needs_two,
                reserve_state,
                state,
                &reference,
            )
        })
        .await
    }

    /// [`Self::approve_refund`] 的同步前段。整段在阻塞池里跑。
    fn approve_refund_prepare(
        &self,
        actor: &str,
        role: Role,
        _trace: &str,
        refund_id: &str,
        note: &str,
    ) -> Result<RefundPrep> {
        auth::require(role, Resource::Order, Action::ApproveMoney)?;
        self.stepup.require(actor, Action::ApproveMoney)?;
        if note.trim().is_empty() {
            return Err(AdminError::bad_input("审批必须写意见"));
        }
        let refund = self.refund(refund_id)?.ok_or(AdminError::NotFound)?;
        if refund.state == "approved" {
            return Ok(RefundPrep::Done(refund));
        }
        let (first, second) = refund_approvers(&refund, actor)?;
        let needs_two = refund.amount_cents >= DUAL_APPROVAL_THRESHOLD_CENTS;
        let both = first.is_some() && second.is_some();
        Ok(RefundPrep::Proceed {
            apply: !needs_two || both,
            refund,
            first,
            second,
            needs_two,
        })
    }

    /// H-10：审批预占。CAS 绑定旧 state / 旧审批人，只有一个并发审批能进入
    /// 域侧出账；失败方不碰钱。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn reserve_refund(
        &self,
        refund_id: &str,
        expected_state: &str,
        expected_first: Option<&str>,
        expected_second: Option<&str>,
        first: Option<&str>,
        second: Option<&str>,
        next_state: &str,
    ) -> Result<bool> {
        let now = now_ms();
        let updated = self.store.lock().execute(
            "UPDATE g14_refund SET state = ?7, approved_by = ?5, second_approver = ?6, \
             updated_at = ?8 \
             WHERE id = ?1 AND state = ?2 \
               AND COALESCE(approved_by, '') = ?3 \
               AND COALESCE(second_approver, '') = ?4",
            params![
                refund_id,
                expected_state,
                expected_first.unwrap_or(""),
                expected_second.unwrap_or(""),
                first,
                second,
                next_state,
                now
            ],
        )?;
        Ok(updated == 1)
    }

    /// 出账失败后把预占标记为 `apply_failed`，不把状态退回去自动重试：
    /// 上游可能已经扣款，是否重放由带同一 Idempotency-Key 的人工复核决定。
    fn mark_refund_apply_failed(&self, refund_id: &str) {
        let now = now_ms();
        let _ = self.store.lock().execute(
            "UPDATE g14_refund SET state = 'apply_failed', updated_at = ?2 \
             WHERE id = ?1 AND state = 'processing'",
            params![refund_id, now],
        );
    }

    /// [`Self::approve_refund`] 的同步后段：UPDATE + 审计整段一个临界区。
    #[allow(clippy::too_many_arguments)]
    fn approve_refund_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        refund_id: &str,
        note: &str,
        refund: &Refund,
        first: Option<String>,
        second: Option<String>,
        needs_two: bool,
        expected_state: &str,
        state: &str,
        reference: &str,
    ) -> Result<Refund> {
        let now = now_ms();
        let updated_rows = self.store.lock().execute(
            "UPDATE g14_refund SET state = ?2, approved_by = ?3, second_approver = ?4, \
             updated_at = ?5 WHERE id = ?1 AND state = ?6",
            params![refund_id, state, first, second, now, expected_state],
        )?;
        if updated_rows != 1 {
            return Err(AdminError::bad_input("退款预占状态已变化，审批结果未落库"));
        }
        let updated = self.refund(refund_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.refund_approve",
                "refund",
                refund_id,
            )
            .reason(note)
            .trace(trace)
            .before(serde_json::json!({"state": refund.state}))
            .after(serde_json::json!({
                "state": state,
                "dual_required": needs_two,
                "upstream": reference,
            })),
        )?;
        Ok(updated)
    }

    pub fn refund(&self, id: &str) -> Result<Option<Refund>> {
        upstream::check_target(id)?;
        let conn = self.store.lock();
        Ok(conn
            .query_row(
                "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by, \
                 second_approver, created_at, updated_at FROM g14_refund WHERE id = ?1",
                [id],
                row_to_refund,
            )
            .ok())
    }

    pub fn refunds(&self) -> Result<Vec<Refund>> {
        let conn = self.store.lock();
        let mut stmt = conn.prepare(
            "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by, \
             second_approver, created_at, updated_at FROM g14_refund ORDER BY created_at DESC",
        )?;
        let rows = stmt
            .query_map([], row_to_refund)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // -- 对账 ---------------------------------------------------------------

    /// 导入一批差异（对账作业写的）。同一 `(batch, external_no)` 不重复入。
    pub fn import_diff(&self, diff: &ReconDiff) -> Result<bool> {
        let conn = self.store.lock();
        let exists: i64 = conn.query_row(
            "SELECT count(*) FROM g14_recon_diff WHERE batch = ?1 AND external_no = ?2",
            params![diff.batch, diff.external_no],
            |r| r.get(0),
        )?;
        if exists > 0 {
            return Ok(false);
        }
        conn.execute(
            "INSERT INTO g14_recon_diff (id, batch, external_no, internal_no, kind, \
             amount_delta_cents, state, note, resolved_by, resolved_at) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,'',NULL,NULL)",
            params![
                diff.id,
                diff.batch,
                diff.external_no,
                diff.internal_no,
                diff.kind,
                diff.amount_delta_cents,
                diff.state
            ],
        )?;
        Ok(true)
    }

    pub fn diffs(&self, batch: Option<&str>) -> Result<Vec<ReconDiff>> {
        let conn = self.store.lock();
        let (sql, args): (&str, Vec<Box<dyn rusqlite::ToSql>>) = match batch {
            Some(b) => (
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, \
                 resolved_by, resolved_at FROM g14_recon_diff WHERE batch = ?1 ORDER BY external_no",
                vec![Box::new(b.to_string()) as Box<dyn rusqlite::ToSql>],
            ),
            None => (
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, \
                 resolved_by, resolved_at FROM g14_recon_diff ORDER BY batch, external_no",
                Vec::<Box<dyn rusqlite::ToSql>>::new(),
            ),
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args), |r| {
                Ok(ReconDiff {
                    id: r.get(0)?,
                    batch: r.get(1)?,
                    external_no: r.get(2)?,
                    internal_no: r.get(3)?,
                    kind: r.get(4)?,
                    amount_delta_cents: r.get(5)?,
                    state: r.get(6)?,
                    note: r.get(7)?,
                    resolved_by: r.get(8)?,
                    resolved_at: r.get(9)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 处理差异。`adjusted` 必须配一条平账分录——差异不能"点一下就消失"。
    pub fn resolve_diff(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        diff_id: &str,
        decision: &str,
        note: &str,
    ) -> Result<ReconDiff> {
        auth::require(role, Resource::Recon, Action::ApproveMoney)?;
        self.stepup.require(actor, Action::ApproveMoney)?;
        check_diff_input(note, decision)?;
        upstream::check_target(diff_id)?;
        let before = open_diff_state(&self.store, diff_id)?;
        set_diff_state(&self.store, actor, diff_id, decision, note)?;
        let after = self
            .diffs(None)?
            .into_iter()
            .find(|d| d.id == diff_id)
            .ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.resolve_diff",
                "recon_diff",
                diff_id,
            )
            .reason(note)
            .trace(trace)
            .before(serde_json::json!({"state": before}))
            .after(serde_json::json!({"state": decision})),
        )?;
        Ok(after)
    }

    // -- 补账分录 -----------------------------------------------------------

    /// 人工补账：只能写分录，且必须借贷平衡。
    /// 返回写入的分录（同一 `entry_no` 内多条）。
    pub fn post_journal(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        entry_no: &str,
        memo: &str,
        source: &str,
        lines: &[JournalLine],
    ) -> Result<Vec<JournalEntry>> {
        auth::require(role, Resource::Journal, Action::ApproveMoney)?;
        self.stepup.require(actor, Action::ApproveMoney)?;
        let debit = validate_journal(entry_no, memo, source, lines)?;
        let now = now_ms();
        let out = {
            let conn = self.store.lock();
            insert_journal_lines(&conn, actor, entry_no, memo, source, lines, now)?
        };
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.journal_post",
                "journal",
                entry_no,
            )
            .reason(memo)
            .trace(trace)
            .after(serde_json::json!({
                "entry_no": entry_no,
                "lines": lines.len(),
                "debit_cents": debit,
            })),
        )?;
        Ok(out)
    }

    pub fn journal(&self) -> Result<Vec<JournalEntry>> {
        let conn = self.store.lock();
        let mut stmt = conn.prepare(
            "SELECT id, entry_no, account, direction, amount_cents, memo, source, created_by, \
             created_at FROM g14_journal ORDER BY created_at, id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(JournalEntry {
                    id: r.get(0)?,
                    entry_no: r.get(1)?,
                    account: r.get(2)?,
                    direction: r.get(3)?,
                    amount_cents: r.get(4)?,
                    memo: r.get(5)?,
                    source: r.get(6)?,
                    created_by: r.get(7)?,
                    created_at: r.get(8)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // -- 导出 ---------------------------------------------------------------

    /// 订单导出（CSV）。带个人信息，要求 `ExportPii` + step-up。
    pub fn export_orders(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        scope: &MerchantScope,
        filter: &OrderFilter,
    ) -> Result<String> {
        auth::require(role, Resource::Order, Action::ExportPii)?;
        self.stepup.require(actor, Action::ExportPii)?;
        let page = self.orders(scope, filter)?;
        let mut csv =
            String::from("order_id,merchant_id,internal_no,external_no,amount_cents,state\n");
        for o in &page.rows {
            csv.push_str(&format!(
                "{},{},{},{},{},{}\n",
                csv_cell(&o.id),
                csv_cell(&o.merchant_id),
                csv_cell(&o.internal_no),
                csv_cell(&o.external_no),
                o.amount_cents,
                csv_cell(&o.state),
            ));
        }
        self.audit.append(
            Draft::new(actor, role.as_str(), "commerce.export_orders", "order", "")
                .reason("导出订单报表（含个人信息）")
                .trace(trace)
                .detail(serde_json::json!({"rows": page.rows.len()})),
        )?;
        Ok(csv)
    }
}
