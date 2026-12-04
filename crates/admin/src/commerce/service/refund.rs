//! 商户资金服务的职责子模块（由 `commerce/service.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl CommerceService {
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
            idem: idem.to_string(),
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
    pub(in crate::commerce) fn reserve_refund(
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
}
