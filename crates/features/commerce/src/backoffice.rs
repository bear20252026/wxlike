//! G14 管理后台使用的 commerce 域公开面（#683 R2）。
//!
//! 这里不复制一套资金规则：商户目录/退款审批请求是 commerce 自己的表，
//! 订单、券、退款与对账复用 `commerce_orders` / `commerce_entitlements` /
//! `commerce_refunds`（及 `ledger_*`）、`commerce_reconciliation_exceptions`。
//! admin 通过本模块调用，不再直接 CRUD `admin.g14_*`，也不再用 503 端口冒充完成。

use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::Value;
use sqlx::Row;
use wxlike_ledger::{Currency, Money};

use crate::entitlements::{EntitlementKind, Redemption};
use crate::error::{CommerceError, Result};
use crate::settlement::ReconciliationException;
use crate::{store, Commerce};

/// 商户（后台目录；支付/退款主体仍是 commerce 中的 payee/issuer id）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Merchant {
    pub id: String,
    pub name: String,
    pub state: String,
    pub payout_masked: String,
    pub created_at: i64,
}

/// 订单投影（来自 `commerce_orders`，`internal_no` 即订单 id）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MerchantOrder {
    pub id: String,
    pub merchant_id: String,
    pub internal_no: String,
    pub external_no: String,
    pub amount_cents: i64,
    pub currency: String,
    pub state: String,
    pub created_at: i64,
}

/// 订单分页。
#[derive(Clone, Debug, Serialize)]
pub struct OrderPage {
    pub total: usize,
    pub limit: usize,
    pub offset: i64,
    pub rows: Vec<MerchantOrder>,
}

/// 订单查询入参（scope 为 `None` 表示全部；否则只允许该商户）。
#[derive(Clone, Debug, Default)]
pub struct OrderQuery {
    pub scope_merchant: Option<String>,
    pub merchant_id: Option<String>,
    pub state: Option<String>,
    pub limit: usize,
    pub offset: i64,
}

/// 商户卡券（复用 `commerce_entitlements` coupon，issuer=merchant_id）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MerchantCard {
    pub id: String,
    pub merchant_id: String,
    pub title: String,
    pub face_value_cents: i64,
    pub state: String,
    pub issued_at: i64,
}

/// 退款审批请求（对应 `commerce_refund_requests`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RefundRequest {
    pub id: String,
    pub order_id: String,
    pub amount_cents: i64,
    pub state: String,
    pub reason: String,
    pub requested_by: String,
    pub approved_by: Option<String>,
    pub second_approver: Option<String>,
    pub idem: String,
    pub apply_ref: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 双人审批阈值（分）：超过 50 万分 = ¥5000 必须两个不同审批人。
/// 规则属于 commerce 域，由域按退款金额判定；admin 不得传布尔绕过。
pub const DUAL_APPROVAL_THRESHOLD_CENTS: i64 = 500_000;

/// 审批结果：更新后的请求与域侧退款回执（未到出账门槛时为空）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefundApproval {
    pub request: RefundRequest,
    pub reference: String,
    /// 域按金额判定的双人审批要求（供审计回执，不接受调用方覆盖）。
    pub dual_required: bool,
}

#[derive(Clone)]
struct OrderRow {
    order: MerchantOrder,
    actor_id: String,
    payment_intent_id: Option<String>,
}

impl Commerce {
    /// 注册/读取商户目录（幂等 upsert）。
    pub async fn open_merchant(
        &self,
        id: &str,
        name: &str,
        payout_masked: &str,
    ) -> Result<Merchant> {
        store::validate_id("merchant", id)?;
        if name.trim().is_empty() {
            return Err(CommerceError::BadInput("商户名不能为空".into()));
        }
        let now = self.now();
        if let Some(pg) = &self.pg {
            return {
                sqlx::query("INSERT INTO commerce_merchants (id,name,state,payout_masked,created_at) VALUES($1,$2,'active',$3,$4) ON CONFLICT(id) DO UPDATE SET name=excluded.name,payout_masked=excluded.payout_masked")
                    .bind(id).bind(name.trim()).bind(payout_masked).bind(now).execute(&pg.pool).await?;
                load_merchant_pg(&pg.pool, id)
                    .await?
                    .ok_or(CommerceError::NotFound)
            };
        }
        let id = id.to_string();
        let name = name.trim().to_string();
        let payout_masked = payout_masked.to_string();
        self.with_sqlite(move |conn| {
            conn.execute(
                "INSERT INTO commerce_merchants (id,name,state,payout_masked,created_at) VALUES(?1,?2,'active',?3,?4) ON CONFLICT(id) DO UPDATE SET name=excluded.name,payout_masked=excluded.payout_masked",
                params![&id, &name, &payout_masked, now],
            )?;
            Ok(Merchant {
                id,
                name,
                state: "active".into(),
                payout_masked,
                created_at: now,
            })
        })
        .await
    }

    /// 商户列表（按创建时间）。
    pub async fn merchants(&self) -> Result<Vec<Merchant>> {
        if let Some(pg) = &self.pg {
            return {
                let rows = sqlx::query("SELECT id,name,state,payout_masked,created_at FROM commerce_merchants ORDER BY created_at,id")
                    .fetch_all(&pg.pool).await?;
                rows.iter().map(merchant_from_pg).collect()
            };
        }
        self.with_sqlite(|conn| {
            let mut stmt = conn.prepare("SELECT id,name,state,payout_masked,created_at FROM commerce_merchants ORDER BY created_at,id")?;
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
        })
        .await
    }

    /// 后台订单分页（真实读 `commerce_orders`；商户隔离在 SQL 层）。
    pub async fn merchant_orders(&self, query: &OrderQuery) -> Result<OrderPage> {
        let limit = query.limit.clamp(1, 200);
        let offset = query.offset.max(0);
        if let Some(pg) = &self.pg {
            return {
                let total: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM commerce_orders WHERE ($1::text IS NULL OR payee_id=$1) AND ($2::text IS NULL OR payee_id=$2) AND ($3::text IS NULL OR status=$3)",
                ).bind(query.scope_merchant.as_deref()).bind(query.merchant_id.as_deref()).bind(query.state.as_deref()).fetch_one(&pg.pool).await?;
                let rows = sqlx::query(
                    "SELECT id,payee_id,provider_order_ref,quote_ref,amount_minor,currency,status,created_at FROM commerce_orders WHERE ($1::text IS NULL OR payee_id=$1) AND ($2::text IS NULL OR payee_id=$2) AND ($3::text IS NULL OR status=$3) ORDER BY created_at DESC,id DESC LIMIT $4 OFFSET $5",
                ).bind(query.scope_merchant.as_deref()).bind(query.merchant_id.as_deref()).bind(query.state.as_deref()).bind(limit as i64).bind(offset).fetch_all(&pg.pool).await?;
                let rows = rows.iter().map(order_from_pg).collect::<Result<Vec<_>>>()?;
                Ok(OrderPage {
                    total: total as usize,
                    limit,
                    offset,
                    rows,
                })
            };
        }
        let bind_scope = query.scope_merchant.clone();
        let bind_filter = query.merchant_id.clone();
        let bind_state = query.state.clone();
        self.with_sqlite(move |conn| {
            let scope = bind_scope.as_deref();
            let filter = bind_filter.as_deref();
            let state = bind_state.as_deref();
            let total: i64 = conn.query_row(
                "SELECT COUNT(*) FROM commerce_orders WHERE (?1 IS NULL OR payee_id=?1) AND (?2 IS NULL OR payee_id=?2) AND (?3 IS NULL OR status=?3)",
                params![scope, filter, state], |r| r.get(0),
            )?;
            let mut stmt = conn.prepare(
                "SELECT id,payee_id,provider_order_ref,quote_ref,amount_minor,currency,status,created_at FROM commerce_orders WHERE (?1 IS NULL OR payee_id=?1) AND (?2 IS NULL OR payee_id=?2) AND (?3 IS NULL OR status=?3) ORDER BY created_at DESC,id DESC LIMIT ?4 OFFSET ?5",
            )?;
            let rows = stmt
                .query_map(
                    params![scope, filter, state, limit as i64, offset],
                    |r| {
                        Ok(MerchantOrder {
                            id: r.get(0)?,
                            merchant_id: r.get(1)?,
                            internal_no: r.get::<_, String>(0)?,
                            external_no: r.get::<_, String>(3).unwrap_or_default(),
                            amount_cents: r.get(4)?,
                            currency: r.get(5)?,
                            state: r.get(6)?,
                            created_at: r.get(7)?,
                        })
                    },
                )?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(OrderPage {
                total: total as usize,
                limit,
                offset,
                rows,
            })
        })
        .await
    }

    /// 单笔后台订单（scope 越权返回 None；不调用方泄露存在性）。
    pub async fn merchant_order(
        &self,
        scope_merchant: Option<&str>,
        id: &str,
    ) -> Result<Option<MerchantOrder>> {
        let row = self.load_merchant_order(id).await?;
        Ok(row
            .map(|r| r.order)
            .filter(|o| scope_merchant.is_none_or(|m| o.merchant_id == m)))
    }

    async fn load_merchant_order(&self, id: &str) -> Result<Option<OrderRow>> {
        if let Some(pg) = &self.pg {
            return {
                let row = sqlx::query("SELECT id,actor_id,payee_id,provider_order_ref,quote_ref,amount_minor,currency,status,payment_intent_id,created_at FROM commerce_orders WHERE id=$1")
                    .bind(id).fetch_optional(&pg.pool).await?;
                row.as_ref().map(order_row_from_pg).transpose()
            };
        }
        let id = id.to_string();
        self.with_sqlite(move |conn| {
            let row = conn.query_row(
                "SELECT id,actor_id,payee_id,provider_order_ref,quote_ref,amount_minor,currency,status,payment_intent_id,created_at FROM commerce_orders WHERE id=?1",
                [id], |r| Ok(OrderRow {
                    order: MerchantOrder {
                        id: r.get(0)?, merchant_id: r.get(2)?, internal_no: r.get::<_,String>(0)?,
                        external_no: r.get::<_,String>(4).unwrap_or_default(),
                        amount_cents: r.get(5)?, currency: r.get(6)?, state: r.get(7)?, created_at: r.get(9)?,
                    },
                    actor_id: r.get(1)?, payment_intent_id: r.get(8)?,
                }),
            ).optional()?;
            Ok(row)
        })
        .await
    }

    /// 发行商户卡券（复用 entitlements 规则+发放；不走 admin 表）。
    pub async fn issue_merchant_card(
        &self,
        merchant_id: &str,
        title: &str,
        face_value_cents: i64,
    ) -> Result<MerchantCard> {
        if face_value_cents <= 0 {
            return Err(CommerceError::BadInput(
                "卡券面额必须为正（单位：分）".into(),
            ));
        }
        if self.merchants().await?.iter().all(|m| m.id != merchant_id) {
            return Err(CommerceError::NotFound);
        }
        let _ = self.publish_entitlement_rule(
            merchant_id,
            EntitlementKind::Coupon,
            &serde_json::json!({"validity_days": 3650, "title": title.trim(), "face_value_cents": face_value_cents}),
        )
        .await?;
        let payload =
            serde_json::json!({"title": title.trim(), "face_value_cents": face_value_cents});
        let key = format!("merchant-card:{}", store::random_hex(self.entropy(), 8));
        let ent = self
            .issue_entitlement(merchant_id, None, EntitlementKind::Coupon, &payload, &key)
            .await?;
        Ok(MerchantCard {
            id: ent.id,
            merchant_id: ent.issuer_id,
            title: title.trim().to_string(),
            face_value_cents,
            state: ent.status.as_str().to_string(),
            issued_at: ent.issued_at,
        })
    }

    /// 商户卡券列表。
    pub async fn merchant_cards(&self, merchant_id: Option<&str>) -> Result<Vec<MerchantCard>> {
        if let Some(pg) = &self.pg {
            return {
                let rows = sqlx::query("SELECT id,issuer_id,payload_json,status,issued_at FROM commerce_entitlements WHERE kind='coupon' AND ($1::text IS NULL OR issuer_id=$1) ORDER BY issued_at DESC,id DESC")
                    .bind(merchant_id).fetch_all(&pg.pool).await?;
                Ok(rows.iter().map(card_from_pg).collect::<Vec<_>>())
            };
        }
        let merchant_id = merchant_id.map(str::to_string);
        self.with_sqlite(move |conn| {
            let mut stmt = conn.prepare("SELECT id,issuer_id,payload_json,status,issued_at FROM commerce_entitlements WHERE kind='coupon' AND (?1 IS NULL OR issuer_id=?1) ORDER BY issued_at DESC,id DESC")?;
            let rows = stmt
                .query_map([merchant_id.as_deref()], |r| {
                    Ok(card_from_parts(
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
    }

    /// 按卡券 ID 读出商户归属/面额/状态（供核销）。
    async fn load_merchant_card(&self, card_id: &str) -> Result<Option<MerchantCard>> {
        if let Some(pg) = &self.pg {
            return {
                let row = sqlx::query("SELECT id,issuer_id,payload_json,status,issued_at FROM commerce_entitlements WHERE id=$1 AND kind='coupon'")
                    .bind(card_id).fetch_optional(&pg.pool).await?;
                Ok(row.as_ref().map(card_from_pg))
            };
        }
        let card_id = card_id.to_string();
        self.with_sqlite(move |conn| {
            let row = conn.query_row("SELECT id,issuer_id,payload_json,status,issued_at FROM commerce_entitlements WHERE id=?1 AND kind='coupon'", [card_id], |r| Ok(card_from_parts(r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).optional()?;
            Ok(row)
        })
        .await
    }

    /// 核销卡券到订单：必须同商户；复用一次性核销令牌与 `commerce_redemptions`。
    pub async fn redeem_merchant_card(&self, card_id: &str, order_id: &str) -> Result<Redemption> {
        let card = self
            .load_merchant_card(card_id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        if card.state != "active" {
            return Err(CommerceError::BadInput(format!(
                "卡券状态是 {}，不能核销",
                card.state
            )));
        }
        let order = self
            .load_merchant_order(order_id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        if order.order.merchant_id != card.merchant_id {
            return Err(CommerceError::BadInput(
                "卡券与订单不属于同一个商户：跨商户核销是资金事故，直接拒".into(),
            ));
        }
        // 券先发给买家再由买家核销，保持 entitlements 的所有权/令牌约束。
        let _ = self.claim_entitlement(&order.actor_id, card_id).await?;
        let token = self
            .request_redemption_token(&order.actor_id, card_id)
            .await?;
        self.redeem_entitlement(
            &order.actor_id,
            &token.token,
            &format!("merchant-card:{card_id}:{order_id}"),
        )
        .await
    }

    /// 创建后台退款审批请求（幂等 idem，受订单金额累计上限约束）。
    pub async fn request_merchant_refund(
        &self,
        actor: &str,
        order_id: &str,
        amount_cents: i64,
        reason: &str,
        idem: &str,
    ) -> Result<RefundRequest> {
        if reason.trim().is_empty() {
            return Err(CommerceError::BadInput("退款申请必须写理由".into()));
        }
        if idem.trim().is_empty() {
            return Err(CommerceError::BadInput("退款申请必须有幂等键 idem".into()));
        }
        let order = self
            .load_merchant_order(order_id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        if amount_cents <= 0 || amount_cents > order.order.amount_cents {
            return Err(CommerceError::BadInput(format!(
                "退款金额必须在 1..={} 分之间",
                order.order.amount_cents
            )));
        }
        let now = self.now();
        let req = RefundRequestParams {
            actor,
            order_id,
            amount_cents,
            reason,
            idem,
            order_amount: order.order.amount_cents,
            now,
        };
        if self.pg.is_some() {
            return self.request_merchant_refund_pg(&req).await;
        }
        self.request_merchant_refund_sqlite(&req).await
    }

    async fn request_merchant_refund_pg(
        &self,
        req: &RefundRequestParams<'_>,
    ) -> Result<RefundRequest> {
        let RefundRequestParams {
            actor,
            order_id,
            amount_cents,
            reason,
            idem,
            order_amount,
            now,
        } = *req;
        let pg = self.pg.as_ref().ok_or(CommerceError::NotFound)?;
        {
            let mut tx = pg.pool.begin().await?;
            if let Some(existing) = load_refund_by_idem_pg(&mut *tx, idem).await? {
                tx.commit().await?;
                return Ok(existing);
            }
            let sum: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(amount_cents),0)::bigint FROM commerce_refund_requests WHERE order_id=$1 AND state IN ('pending','partially_approved','processing','approved')").bind(order_id).fetch_one(&mut *tx).await?;
            if sum.saturating_add(amount_cents) > order_amount {
                return Err(commerce_over_cap(sum, amount_cents, order_amount));
            }
            let id = format!("rf_{}", store::random_hex(self.entropy(), 8));
            sqlx::query("INSERT INTO commerce_refund_requests (id,order_id,amount_cents,state,reason,requested_by,idem,created_at,updated_at) VALUES($1,$2,$3,'pending',$4,$5,$6,$7,$7)")
                .bind(&id).bind(order_id).bind(amount_cents).bind(reason.trim()).bind(actor).bind(idem).bind(now).execute(&mut *tx).await?;
            let out = load_refund_pg(&mut *tx, &id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(out)
        }
    }

    async fn request_merchant_refund_sqlite(
        &self,
        req: &RefundRequestParams<'_>,
    ) -> Result<RefundRequest> {
        let RefundRequestParams {
            actor,
            order_id,
            amount_cents,
            reason,
            idem,
            order_amount,
            now,
        } = *req;
        let actor = actor.to_string();
        let order_id = order_id.to_string();
        let reason = reason.trim().to_string();
        let idem = idem.to_string();
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(existing) = load_refund_by_idem_sqlite(&tx, &idem)? {
                tx.commit()?;
                return Ok(existing);
            }
            let sum: i64 = tx.query_row("SELECT COALESCE(SUM(amount_cents),0) FROM commerce_refund_requests WHERE order_id=?1 AND state IN ('pending','partially_approved','processing','approved')", [&order_id], |r| r.get(0))?;
            if sum.saturating_add(amount_cents) > order_amount {
                return Err(commerce_over_cap(sum, amount_cents, order_amount));
            }
            let id = format!("rf_{}", store::random_hex(ctx.entropy(), 8));
            tx.execute("INSERT INTO commerce_refund_requests (id,order_id,amount_cents,state,reason,requested_by,idem,created_at,updated_at) VALUES(?1,?2,?3,'pending',?4,?5,?6,?7,?7)",
                params![id, &order_id, amount_cents, &reason, &actor, &idem, now])?;
            let out = load_refund_sqlite(&tx, &id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok(out)
        })
        .await
    }

    /// 读取单条退款审批请求。
    pub async fn merchant_refund(&self, id: &str) -> Result<Option<RefundRequest>> {
        if let Some(pg) = &self.pg {
            return load_refund_pg(&pg.pool, id).await;
        }
        let id = id.to_string();
        self.with_sqlite(move |conn| load_refund_sqlite(conn, &id))
            .await
    }

    /// 列出退款审批请求。
    pub async fn merchant_refunds(&self) -> Result<Vec<RefundRequest>> {
        if let Some(pg) = &self.pg {
            return {
                let rows = sqlx::query("SELECT id,order_id,amount_cents,state,reason,requested_by,approved_by,second_approver,idem,apply_ref,created_at,updated_at FROM commerce_refund_requests ORDER BY created_at DESC,id DESC").fetch_all(&pg.pool).await?;
                rows.iter().map(refund_from_pg).collect()
            };
        }
        self.with_sqlite(|conn| {
            let mut stmt = conn.prepare("SELECT id,order_id,amount_cents,state,reason,requested_by,approved_by,second_approver,idem,apply_ref,created_at,updated_at FROM commerce_refund_requests ORDER BY created_at DESC,id DESC")?;
            let rows = stmt
                .query_map([], refund_from_sqlite)?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
    }

    /// 审批退款请求；超过阈值需两个不同审批人。达到出账条件时调用真实
    /// `request_refund`（provider + commerce_refunds + ledger 冻结/入账），
    /// 不伪造回执。已完成再批幂等返回。
    pub async fn approve_merchant_refund(
        &self,
        actor: &str,
        refund_id: &str,
        note: &str,
    ) -> Result<RefundApproval> {
        if note.trim().is_empty() {
            return Err(CommerceError::BadInput("审批必须写意见".into()));
        }
        let current = self
            .merchant_refund(refund_id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        let requires_two = current.amount_cents >= DUAL_APPROVAL_THRESHOLD_CENTS;
        if current.state == "approved" {
            return Ok(RefundApproval {
                request: current.clone(),
                reference: current.apply_ref.clone(),
                dual_required: requires_two,
            });
        }
        validate_approvable(&current, actor)?;
        let (first, second) = next_approvers(&current, actor);
        let apply = !requires_two || (first.is_some() && second.is_some());
        let next_state = if apply {
            "processing"
        } else {
            "partially_approved"
        };
        self.cas_approval(
            refund_id,
            &current,
            next_state,
            first.as_deref(),
            second.as_deref(),
        )
        .await?;
        if !apply {
            return self.pending_approval(refund_id).await;
        }
        self.apply_refund_payout(refund_id, &current).await
    }

    async fn pending_approval(&self, refund_id: &str) -> Result<RefundApproval> {
        let request = self
            .merchant_refund(refund_id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        let dual_required = request.amount_cents >= DUAL_APPROVAL_THRESHOLD_CENTS;
        Ok(RefundApproval {
            request,
            reference: String::new(),
            dual_required,
        })
    }

    async fn cas_approval(
        &self,
        refund_id: &str,
        current: &RefundRequest,
        next_state: &str,
        first: Option<&str>,
        second: Option<&str>,
    ) -> Result<()> {
        let now = self.now();
        let ok = match &self.pg {
            Some(pg) => {
                let changed = sqlx::query("UPDATE commerce_refund_requests SET state=$1,approved_by=$2,second_approver=$3,updated_at=$4 WHERE id=$5 AND state=$6 AND COALESCE(approved_by,'')=$7 AND COALESCE(second_approver,'')=$8")
                    .bind(next_state).bind(first).bind(second).bind(now).bind(refund_id)
                    .bind(&current.state).bind(current.approved_by.as_deref().unwrap_or("")).bind(current.second_approver.as_deref().unwrap_or(""))
                    .execute(&pg.pool).await?.rows_affected() == 1;
                Ok::<bool, CommerceError>(changed)
            }?,
            None => {
                let refund_id = refund_id.to_string();
                let next_state = next_state.to_string();
                let first = first.map(str::to_string);
                let second = second.map(str::to_string);
                let current_state = current.state.clone();
                let approved_by = current.approved_by.clone().unwrap_or_default();
                let second_approver = current.second_approver.clone().unwrap_or_default();
                self.with_sqlite(move |conn| {
                    let changed = conn.execute("UPDATE commerce_refund_requests SET state=?1,approved_by=?2,second_approver=?3,updated_at=?4 WHERE id=?5 AND state=?6 AND COALESCE(approved_by,'')=?7 AND COALESCE(second_approver,'')=?8",
                        params![next_state, first, second, now, refund_id, current_state, approved_by, second_approver])?;
                    Ok(changed == 1)
                })
                .await?
            }
        };
        if ok {
            Ok(())
        } else {
            Err(CommerceError::BadInput(
                "退款状态已被其他审批改变，请刷新后重试".into(),
            ))
        }
    }

    async fn apply_refund_payout(
        &self,
        refund_id: &str,
        current: &RefundRequest,
    ) -> Result<RefundApproval> {
        let order = self
            .load_merchant_order(&current.order_id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        let intent_id = order
            .payment_intent_id
            .ok_or_else(|| CommerceError::BadInput("订单未支付，无法通过 commerce 退款".into()))?;
        let currency = Currency::parse(&order.order.currency)?;
        let amount = Money::from_minor(current.amount_cents, currency);
        match self
            .request_refund(
                &order.order.merchant_id,
                &intent_id,
                amount,
                &format!("merchant-refund:{}", current.id),
            )
            .await
        {
            Ok(refund) => {
                self.mark_approved(refund_id, &refund.id).await?;
                let request = self
                    .merchant_refund(refund_id)
                    .await?
                    .ok_or(CommerceError::NotFound)?;
                let dual_required = request.amount_cents >= DUAL_APPROVAL_THRESHOLD_CENTS;
                Ok(RefundApproval {
                    request,
                    reference: refund.id,
                    dual_required,
                })
            }
            Err(err) => {
                self.mark_apply_failed(refund_id).await;
                Err(err)
            }
        }
    }

    async fn mark_approved(&self, refund_id: &str, reference: &str) -> Result<()> {
        let now = self.now();
        if let Some(pg) = &self.pg {
            {
                sqlx::query("UPDATE commerce_refund_requests SET state='approved',apply_ref=$1,updated_at=$2 WHERE id=$3")
                    .bind(reference).bind(now).bind(refund_id).execute(&pg.pool).await?;
                Ok::<(), CommerceError>(())
            }?;
            return Ok(());
        }
        let reference = reference.to_string();
        let refund_id = refund_id.to_string();
        self.with_sqlite(move |conn| {
            conn.execute(
                "UPDATE commerce_refund_requests SET state='approved',apply_ref=?1,updated_at=?2 WHERE id=?3",
                params![reference, now, refund_id],
            )?;
            Ok(())
        })
        .await
    }

    async fn mark_apply_failed(&self, refund_id: &str) {
        let now = self.now();
        if let Some(pg) = &self.pg {
            let _ = sqlx::query("UPDATE commerce_refund_requests SET state='apply_failed',updated_at=$1 WHERE id=$2 AND state='processing'")
                .bind(now)
                .bind(refund_id)
                .execute(&pg.pool)
                .await;
            return;
        }
        let refund_id = refund_id.to_string();
        let _ = self
            .with_sqlite(move |conn| {
                conn.execute(
                    "UPDATE commerce_refund_requests SET state='apply_failed',updated_at=?1 WHERE id=?2 AND state='processing'",
                    params![now, refund_id],
                )?;
                Ok::<_, CommerceError>(())
            })
            .await;
    }

    /// 列出真实对账差异（按 run/batch 过滤）。admin 仅做视图映射。
    pub async fn recon_exceptions_for_admin(
        &self,
        run_id: Option<&str>,
    ) -> Result<Vec<ReconciliationException>> {
        if let Some(pg) = &self.pg {
            return {
                let rows = sqlx::query("SELECT id,run_id,provider_ref,local_kind,local_id,amount_minor,currency,reason,status,resolved_by,approval_ref,journal_key,created_at FROM commerce_reconciliation_exceptions WHERE ($1::text IS NULL OR run_id=$1) ORDER BY run_id,provider_ref,id")
                    .bind(run_id).fetch_all(&pg.pool).await?;
                rows.iter().map(recon_from_pg).collect()
            };
        }
        let run_id = run_id.map(str::to_string);
        self.with_sqlite(move |conn| {
            let mut stmt = conn.prepare("SELECT id,run_id,provider_ref,local_kind,local_id,amount_minor,currency,reason,status,resolved_by,approval_ref,journal_key,created_at FROM commerce_reconciliation_exceptions WHERE (?1 IS NULL OR run_id=?1) ORDER BY run_id,provider_ref,id")?;
            let rows = stmt
                .query_map([run_id.as_deref()], recon_from_sqlite)?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
    }

    /// 处理差异：adjusted 走真实 `resolve_exception`（落平账分录）；ignored/matched 只更新差异状态。
    pub async fn resolve_recon_for_admin(
        &self,
        actor: &str,
        diff_id: &str,
        decision: &str,
        note: &str,
    ) -> Result<ReconciliationException> {
        if !matches!(decision, "matched" | "adjusted" | "ignored") {
            return Err(CommerceError::BadInput(
                "decision 只能是 matched/adjusted/ignored".to_string(),
            ));
        }
        if note.trim().is_empty() {
            return Err(CommerceError::BadInput(
                "处理差异必须写说明（复核要看）".into(),
            ));
        }
        let current = self
            .recon_exceptions_for_admin(None)
            .await?
            .into_iter()
            .find(|e| e.id == diff_id)
            .ok_or(CommerceError::NotFound)?;
        if current.status != "open" {
            return Err(CommerceError::BadInput(format!(
                "差异已经是 {}，不能重复处理",
                current.status
            )));
        }
        if decision == "adjusted" {
            return self
                .resolve_exception(
                    actor,
                    diff_id,
                    &format!("admin:adjusted:{actor}"),
                    &format!("admin-recon:{diff_id}"),
                )
                .await;
        }
        let now = self.now();
        if let Some(pg) = &self.pg {
            return {
                sqlx::query("UPDATE commerce_reconciliation_exceptions SET status=$1,resolved_by=$2,approval_ref=$3 WHERE id=$4 AND status='open'")
                    .bind(decision).bind(actor).bind(format!("admin:{decision}:{now}")).bind(diff_id).execute(&pg.pool).await?;
                let row = sqlx::query("SELECT id,run_id,provider_ref,local_kind,local_id,amount_minor,currency,reason,status,resolved_by,approval_ref,journal_key,created_at FROM commerce_reconciliation_exceptions WHERE id=$1").bind(diff_id).fetch_optional(&pg.pool).await?.ok_or(CommerceError::NotFound)?;
                recon_from_pg(&row)
            };
        }
        let actor = actor.to_string();
        let diff_id = diff_id.to_string();
        let decision = decision.to_string();
        let approval_ref = format!("admin:{decision}:{now}");
        self.with_sqlite(move |conn| {
            let changed = conn.execute("UPDATE commerce_reconciliation_exceptions SET status=?1,resolved_by=?2,approval_ref=?3 WHERE id=?4 AND status='open'", params![&decision, &actor, approval_ref, &diff_id])?;
            if changed != 1 {
                return Err(CommerceError::BadInput("差异不能重复处理".into()));
            }
            conn.query_row("SELECT id,run_id,provider_ref,local_kind,local_id,amount_minor,currency,reason,status,resolved_by,approval_ref,journal_key,created_at FROM commerce_reconciliation_exceptions WHERE id=?1", [&diff_id], recon_from_sqlite).map_err(Into::into)
        })
        .await
    }
}

struct RefundRequestParams<'a> {
    actor: &'a str,
    order_id: &'a str,
    amount_cents: i64,
    reason: &'a str,
    idem: &'a str,
    order_amount: i64,
    now: i64,
}

fn commerce_over_cap(sum: i64, amount: i64, order_amount: i64) -> CommerceError {
    CommerceError::BadInput(format!(
        "累计退款 {sum} + 本笔 {amount} 超过订单金额 {order_amount} 分"
    ))
}

fn validate_approvable(current: &RefundRequest, actor: &str) -> Result<()> {
    if current.state != "pending" && current.state != "partially_approved" {
        return Err(CommerceError::BadInput(format!(
            "退款状态是 {}，不能再审批",
            current.state
        )));
    }
    if current.approved_by.as_deref() == Some(actor)
        || current.second_approver.as_deref() == Some(actor)
    {
        return Err(CommerceError::BadInput(
            "同一审批人不能重复计数：超过阈值的退款需要两个不同的人批准".into(),
        ));
    }
    Ok(())
}

fn next_approvers(current: &RefundRequest, actor: &str) -> (Option<String>, Option<String>) {
    let mut first = current.approved_by.clone();
    let mut second = current.second_approver.clone();
    if first.is_none() {
        first = Some(actor.to_string());
    } else {
        second = Some(actor.to_string());
    }
    (first, second)
}

fn card_from_parts(
    id: String,
    merchant_id: String,
    payload_json: String,
    state: String,
    issued_at: i64,
) -> MerchantCard {
    let payload: Value = serde_json::from_str(&payload_json).unwrap_or(Value::Null);
    MerchantCard {
        id,
        merchant_id,
        title: payload
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        face_value_cents: payload
            .get("face_value_cents")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        state,
        issued_at,
    }
}
fn card_from_pg(row: &sqlx::postgres::PgRow) -> MerchantCard {
    card_from_parts(
        row.get("id"),
        row.get("issuer_id"),
        row.get("payload_json"),
        row.get("status"),
        row.get("issued_at"),
    )
}
fn order_from_pg(row: &sqlx::postgres::PgRow) -> Result<MerchantOrder> {
    Ok(MerchantOrder {
        id: row.get("id"),
        merchant_id: row.get("payee_id"),
        internal_no: row.get("id"),
        external_no: row.try_get("quote_ref")?,
        amount_cents: row.get("amount_minor"),
        currency: row.get("currency"),
        state: row.get("status"),
        created_at: row.get("created_at"),
    })
}
fn order_row_from_pg(row: &sqlx::postgres::PgRow) -> Result<OrderRow> {
    Ok(OrderRow {
        order: order_from_pg(row)?,
        actor_id: row.get("actor_id"),
        payment_intent_id: row.get("payment_intent_id"),
    })
}
async fn load_merchant_pg(pool: &sqlx::postgres::PgPool, id: &str) -> Result<Option<Merchant>> {
    let row = sqlx::query(
        "SELECT id,name,state,payout_masked,created_at FROM commerce_merchants WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    row.as_ref().map(merchant_from_pg).transpose()
}
fn merchant_from_pg(row: &sqlx::postgres::PgRow) -> Result<Merchant> {
    Ok(Merchant {
        id: row.get("id"),
        name: row.get("name"),
        state: row.get("state"),
        payout_masked: row.get("payout_masked"),
        created_at: row.get("created_at"),
    })
}
fn refund_from_sqlite(r: &rusqlite::Row<'_>) -> rusqlite::Result<RefundRequest> {
    Ok(RefundRequest {
        id: r.get(0)?,
        order_id: r.get(1)?,
        amount_cents: r.get(2)?,
        state: r.get(3)?,
        reason: r.get(4)?,
        requested_by: r.get(5)?,
        approved_by: r.get(6)?,
        second_approver: r.get(7)?,
        idem: r.get(8)?,
        apply_ref: r.get(9)?,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
    })
}
fn refund_from_pg(row: &sqlx::postgres::PgRow) -> Result<RefundRequest> {
    Ok(RefundRequest {
        id: row.get("id"),
        order_id: row.get("order_id"),
        amount_cents: row.get("amount_cents"),
        state: row.get("state"),
        reason: row.get("reason"),
        requested_by: row.get("requested_by"),
        approved_by: row.get("approved_by"),
        second_approver: row.get("second_approver"),
        idem: row.get("idem"),
        apply_ref: row.get("apply_ref"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
}
fn load_refund_sqlite(conn: &rusqlite::Connection, id: &str) -> Result<Option<RefundRequest>> {
    Ok(conn.query_row("SELECT id,order_id,amount_cents,state,reason,requested_by,approved_by,second_approver,idem,apply_ref,created_at,updated_at FROM commerce_refund_requests WHERE id=?1", [id], refund_from_sqlite).optional()?)
}
fn load_refund_by_idem_sqlite(
    conn: &rusqlite::Connection,
    idem: &str,
) -> Result<Option<RefundRequest>> {
    Ok(conn.query_row("SELECT id,order_id,amount_cents,state,reason,requested_by,approved_by,second_approver,idem,apply_ref,created_at,updated_at FROM commerce_refund_requests WHERE idem=?1", [idem], refund_from_sqlite).optional()?)
}
async fn load_refund_pg<'e, E>(executor: E, id: &str) -> Result<Option<RefundRequest>>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    let row = sqlx::query("SELECT id,order_id,amount_cents,state,reason,requested_by,approved_by,second_approver,idem,apply_ref,created_at,updated_at FROM commerce_refund_requests WHERE id=$1").bind(id).fetch_optional(executor).await?;
    row.as_ref().map(refund_from_pg).transpose()
}
async fn load_refund_by_idem_pg<'e, E>(executor: E, idem: &str) -> Result<Option<RefundRequest>>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    let row = sqlx::query("SELECT id,order_id,amount_cents,state,reason,requested_by,approved_by,second_approver,idem,apply_ref,created_at,updated_at FROM commerce_refund_requests WHERE idem=$1").bind(idem).fetch_optional(executor).await?;
    row.as_ref().map(refund_from_pg).transpose()
}
fn recon_from_sqlite(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReconciliationException> {
    let amount: i64 = r.get(5)?;
    let currency: String = r.get(6)?;
    Ok(ReconciliationException {
        id: r.get(0)?,
        run_id: r.get(1)?,
        provider_ref: r.get(2)?,
        local_kind: r.get(3)?,
        local_id: r.get(4)?,
        amount: Money::from_minor(amount, Currency::parse(&currency).unwrap_or(Currency::CNY)),
        reason: r.get(7)?,
        status: r.get(8)?,
        resolved_by: r.get(9)?,
        approval_ref: r.get(10)?,
        journal_key: r.get(11)?,
        created_at: r.get(12)?,
    })
}
fn recon_from_pg(row: &sqlx::postgres::PgRow) -> Result<ReconciliationException> {
    let amount: i64 = row.get("amount_minor");
    let currency: String = row.get("currency");
    Ok(ReconciliationException {
        id: row.get("id"),
        run_id: row.get("run_id"),
        provider_ref: row.get("provider_ref"),
        local_kind: row.get("local_kind"),
        local_id: row.get("local_id"),
        amount: Money::from_minor(amount, Currency::parse(&currency)?),
        reason: row.get("reason"),
        status: row.get("status"),
        resolved_by: row.get("resolved_by"),
        approval_ref: row.get("approval_ref"),
        journal_key: row.get("journal_key"),
        created_at: row.get("created_at"),
    })
}
