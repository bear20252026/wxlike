//! PG 域实现（#684 3B-1d）：支付意图、扫码票据与供应商回调。
//!
//! 与 SQLite 版 `crate::payments` 逐方法等价：
//! * `commerce_payment_intents` / `commerce_payment_events` /
//!   `commerce_provider_callbacks` / `commerce_outbox` 全部走 sqlx；
//! * 成功入账与 `wxlike_ledger::pg_tx` 共用同一个 `sqlx::Transaction`，
//!   commerce 业务表与 ledger 分录原子提交；
//! * 供应商网络调用（`create_intent` / `pay` / `query_payment`）一律在
//!   数据库事务之外，绝不持 tx 调 provider；
//! * 幂等、CAS 状态机、事件去重、重放腿判定与错误分类与 SQLite 路径一致。

use sqlx::PgConnection;
use sqlx::Row;
use wxlike_ledger::{AccountType, Currency, Money};

use crate::payments::{
    CallbackEnvelope, CallbackOutcome, CallbackRecord, IntentDirection, IntentStatus,
    PaymentIntent, PaymentTicket, WebhookOutcome, WebhookPayload,
};
use crate::ports::{map_provider, ProviderIntentRequest, ProviderPaymentStatus};
use crate::Commerce;

/// PG 行映射：意图领域对象 + 票据签名用 nonce 哈希。
struct PgIntentRow {
    intent: PaymentIntent,
    nonce_hash: String,
}

struct PgRawIntent {
    id: String,
    direction: String,
    actor_id: String,
    payee_id: String,
    amount_minor: i64,
    currency: String,
    status: String,
    provider_ref: Option<String>,
    nonce_hash: String,
    refunded_minor: i64,
    expires_at: i64,
    created_at: i64,
    updated_at: i64,
    digest: String,
}

use super::*;

impl PgBackend {
    /// 创建支付意图并返回二维码票据（对应 SQLite `Commerce::create_payment_intent`）。
    pub(crate) fn pay_create_intent(
        &self,
        commerce: &Commerce,
        direction: IntentDirection,
        actor: &str,
        payee: &str,
        amount: Money,
        business_key: &str,
        now: i64,
    ) -> Result<(PaymentIntent, PaymentTicket)> {
        let row = self.block_on(async {
            self.pg_prepare_intent(commerce, direction, actor, payee, amount, business_key, now)
                .await
        })?;
        let ticket = pg_ticket(commerce, &row)?;
        let intent = self.pay_advance_provider(commerce, &row)?;
        Ok((intent, ticket))
    }

    /// 读取支付意图（下单方或收款方可见）。
    pub(crate) fn pay_intent(
        &self,
        _commerce: &Commerce,
        viewer: &str,
        intent_id: &str,
    ) -> Result<PaymentIntent> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let row = pg_load_intent(&mut conn, intent_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if row.intent.actor_id != viewer && row.intent.payee_id != viewer {
                return Err(CommerceError::Forbidden);
            }
            Ok(row.intent)
        })
    }

    /// 付款（沙箱按钮或钱包确认）。
    pub(crate) fn pay_pay_intent(
        &self,
        commerce: &Commerce,
        payer: &str,
        intent_id: &str,
    ) -> Result<PaymentIntent> {
        let now = commerce.now();
        let row = self.pay_load_intent_pg(intent_id)?;
        // 只有意图创建方（Order 的买家 / Topup 的本人）能发起付款；收款方与
        // 陌生人都不得代付。与 SQLite 路径同一道鉴权。
        if row.intent.payee_id == payer && row.intent.direction == IntentDirection::Order {
            return Err(CommerceError::Forbidden);
        }
        if payer != row.intent.actor_id {
            return Err(CommerceError::Forbidden);
        }
        if let Some(settled) = pg_pay_status_gate(row.intent.status, &row.intent)? {
            return Ok(settled);
        }
        if now >= row.intent.expires_at {
            self.pay_expire_intent(commerce, intent_id)?;
            return Err(CommerceError::Expired);
        }
        let provider_ref = self.pay_ensure_provider_ref(commerce, &row)?;
        let payment = commerce
            .ports
            .provider
            .pay(&provider_ref)
            .map_err(map_provider)?;
        if payment.amount != row.intent.amount {
            return Err(CommerceError::BadInput(
                "provider amount does not match the intent".into(),
            ));
        }
        self.pay_settle_status(commerce, intent_id, &provider_ref, payment.status)
    }

    fn pay_load_intent_pg(&self, intent_id: &str) -> Result<PgIntentRow> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            pg_load_intent(&mut conn, intent_id)
                .await?
                .ok_or(CommerceError::NotFound)
        })
    }

    fn pay_ensure_provider_ref(&self, commerce: &Commerce, row: &PgIntentRow) -> Result<String> {
        if let Some(reference) = row.intent.provider_ref.clone() {
            return Ok(reference);
        }
        let updated = self.pay_advance_provider(commerce, row)?;
        updated
            .provider_ref
            .clone()
            .ok_or(CommerceError::ProviderUnavailable)
    }

    fn pay_settle_status(
        &self,
        commerce: &Commerce,
        intent_id: &str,
        provider_ref: &str,
        status: ProviderPaymentStatus,
    ) -> Result<PaymentIntent> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            match status {
                ProviderPaymentStatus::Succeeded => {
                    let now = commerce.now();
                    pg_apply_success(&mut *tx, commerce, intent_id, provider_ref, now).await?;
                }
                ProviderPaymentStatus::Failed => {
                    let now = commerce.now();
                    pg_mark_intent_failed_conn(&mut *tx, intent_id, now).await?;
                }
                ProviderPaymentStatus::Pending => {}
            }
            let row = pg_load_intent(&mut *tx, intent_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(row.intent)
        })
    }

    /// 扫码付款：票据绑定意图 ID、金额、币种、收款方与过期时间。
    pub(crate) fn pay_with_ticket(
        &self,
        commerce: &Commerce,
        payer: &str,
        ticket: &str,
    ) -> Result<PaymentIntent> {
        let intent_id = self.pay_verify_ticket(commerce, ticket)?;
        self.pay_pay_intent(commerce, payer, &intent_id)
    }

    /// 校验票据并返回意图 ID。
    pub(crate) fn pay_verify_ticket(&self, commerce: &Commerce, ticket: &str) -> Result<String> {
        let parts: Vec<&str> = ticket.split('.').collect();
        if parts.len() != 7 || parts[0] != "v1" {
            return Err(CommerceError::InvalidSignature);
        }
        let intent_id = parts[1];
        let amount: i64 = parts[2]
            .parse()
            .map_err(|_| CommerceError::InvalidSignature)?;
        let currency = Currency::parse(parts[3]).map_err(|_| CommerceError::InvalidSignature)?;
        let payee_hash = parts[4];
        let expires: i64 = parts[5]
            .parse()
            .map_err(|_| CommerceError::InvalidSignature)?;
        let signature = parts[6];
        let row = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            pg_load_intent(&mut conn, intent_id)
                .await?
                .ok_or(CommerceError::NotFound)
        })?;
        let now = commerce.now();
        if expires != row.intent.expires_at
            || amount != row.intent.amount.minor()
            || currency != row.intent.amount.currency()
            || payee_hash != pg_payee_tag(&row.intent.payee_id)
        {
            return Err(CommerceError::InvalidSignature);
        }
        let expected = pg_ticket_signature(commerce, &row);
        if !store::constant_time_eq(&expected, signature) {
            return Err(CommerceError::InvalidSignature);
        }
        if now >= expires {
            return Err(CommerceError::Expired);
        }
        Ok(intent_id.to_string())
    }

    /// 过期未支付的意图标记为过期（不发供应商请求）。
    pub(crate) fn pay_expire_intents(&self, now: i64) -> Result<usize> {
        self.block_on(async {
            let result = sqlx::query(
                "UPDATE commerce_payment_intents
                 SET status = 'expired', updated_at = $1, version = version + 1
                 WHERE status IN ('created', 'pending') AND expires_at <= $1",
            )
            .bind(now)
            .execute(&self.pool)
            .await?;
            Ok(result.rows_affected() as usize)
        })
    }

    /// 用供应商查询解决"未知状态"。
    pub(crate) fn pay_refresh_intent(
        &self,
        commerce: &Commerce,
        viewer: &str,
        intent_id: &str,
    ) -> Result<PaymentIntent> {
        let row = self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            pg_load_intent(&mut conn, intent_id)
                .await?
                .ok_or(CommerceError::NotFound)
        })?;
        if row.intent.actor_id != viewer && row.intent.payee_id != viewer {
            return Err(CommerceError::Forbidden);
        }
        if pg_is_terminal_status(row.intent.status) {
            return Ok(row.intent);
        }
        let Some(provider_ref) = row.intent.provider_ref.clone() else {
            // 创建时就超时的单：先幂等补建，再按本地状态回读（鉴权已在上一步做过）。
            self.pay_advance_provider(commerce, &row)?;
            let updated = self.block_on(async {
                let mut conn = self.pool.acquire().await?;
                pg_load_intent(&mut conn, intent_id)
                    .await?
                    .ok_or(CommerceError::NotFound)
            })?;
            return Ok(updated.intent);
        };
        let payment = commerce
            .ports
            .provider
            .query_payment(&provider_ref)
            .map_err(map_provider)?;
        if payment.amount != row.intent.amount {
            return Err(CommerceError::BadInput(
                "provider query amount does not match the intent".into(),
            ));
        }
        match payment.status {
            ProviderPaymentStatus::Pending => Ok(row.intent),
            ProviderPaymentStatus::Succeeded => {
                let now = commerce.now();
                let updated = self.block_on(async {
                    let mut tx = self.pool.begin().await?;
                    pg_apply_success(&mut *tx, commerce, intent_id, &provider_ref, now).await?;
                    let updated = pg_load_intent(&mut *tx, intent_id)
                        .await?
                        .ok_or(CommerceError::NotFound)?;
                    tx.commit().await?;
                    Ok(updated.intent)
                })?;
                Ok(updated)
            }
            ProviderPaymentStatus::Failed => {
                self.pay_mark_intent_failed(commerce, intent_id)?;
                self.pay_intent(commerce, viewer, intent_id)
            }
        }
    }

    /// 处理供应商回调（旧入口：只按 `event_id` 去重）。
    pub(crate) fn pay_handle_webhook(
        &self,
        commerce: &Commerce,
        payload: &WebhookPayload,
        digest: &str,
        now: i64,
    ) -> Result<WebhookOutcome> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let (applied, _reason, status) =
                pg_apply_webhook_effect(&mut *tx, commerce, payload, digest, now).await?;
            tx.commit().await?;
            Ok(WebhookOutcome {
                event_id: payload.event_id.clone(),
                applied,
                status,
            })
        })
    }

    /// 处理带 `operation_id` 的供应商回调端点入口。
    pub(crate) fn pay_handle_provider_callback(
        &self,
        commerce: &Commerce,
        envelope: &CallbackEnvelope,
        payload: &WebhookPayload,
        digest: &str,
        event_digest: &str,
        now: i64,
    ) -> Result<CallbackOutcome> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let scoped_key = envelope.business_key();
            let stored_callback = pg_load_callback(&mut *tx, &scoped_key).await?;
            let stored_event = pg_stored_event_digest(&mut *tx, &payload.event_id).await?;
            let replayed = store::replay_legs(&[
                store::Leg {
                    name: "provider callback",
                    stored: stored_callback.as_ref().map(|(d, _)| d.as_str()),
                    digest,
                },
                store::Leg {
                    name: "provider event",
                    stored: stored_event.as_deref(),
                    digest: event_digest,
                },
            ])?;
            if replayed {
                let previous = store::replay(stored_callback, digest)?.ok_or_else(|| {
                    CommerceError::BadInput("callback ledger row vanished".into())
                })?;
                tx.commit().await?;
                let mut previous = previous;
                previous.replayed = true;
                return Ok(previous);
            }
            // 时间窗只约束"新效果"那一次：重试可能发生在很久以后，此时命中重放
            // 应当原样返回首次结果，而不是把合法重试误判成伪造。
            if pg_skew_abs_ms(now, envelope.timestamp_ms)? > commerce.config.callback_skew_ms {
                return Err(CommerceError::InvalidSignature);
            }
            let (applied, reason, status) =
                pg_apply_webhook_effect(&mut *tx, commerce, payload, event_digest, now).await?;
            let outcome = CallbackOutcome {
                operation_id: envelope.operation_id.clone(),
                event_id: envelope.event_id.clone(),
                intent_id: envelope.intent_id.clone(),
                kind: envelope.kind.clone(),
                applied,
                replayed: false,
                status: status.as_str().to_string(),
                reason,
            };
            pg_insert_callback(&mut *tx, commerce, envelope, digest, &outcome, now).await?;
            tx.commit().await?;
            Ok(outcome)
        })
    }

    /// 按 `operation_id` 读回回调台账。
    pub(crate) fn pay_provider_callback(
        &self,
        operation_id: &str,
    ) -> Result<Option<CallbackRecord>> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            pg_load_callback_by_operation(&mut conn, operation_id).await
        })
    }

    /// 推进供应商侧状态（网络调用在事务外），对应 SQLite `advance_provider`。
    fn pay_advance_provider(
        &self,
        commerce: &Commerce,
        row: &PgIntentRow,
    ) -> Result<PaymentIntent> {
        if row.intent.provider_ref.is_some() || row.intent.status != IntentStatus::Created {
            return Ok(row.intent.clone());
        }
        let request = ProviderIntentRequest {
            idempotency_key: format!("intent:{}", row.intent.id),
            amount: row.intent.amount,
            payee: row.intent.payee_id.clone(),
            metadata_ref: row.intent.id.clone(),
        };
        match commerce.ports.provider.create_intent(&request) {
            Ok(created) => {
                if created.status == ProviderPaymentStatus::Succeeded {
                    let now = commerce.now();
                    self.block_on(async {
                        let mut tx = self.pool.begin().await?;
                        pg_apply_success(
                            &mut *tx,
                            commerce,
                            &row.intent.id,
                            &created.provider_ref,
                            now,
                        )
                        .await?;
                        tx.commit().await?;
                        Ok::<_, CommerceError>(())
                    })?;
                } else {
                    let now = commerce.now();
                    self.block_on(async {
                        let mut tx = self.pool.begin().await?;
                        sqlx::query(
                            "UPDATE commerce_payment_intents
                             SET status = 'pending', provider_ref = $1, updated_at = $2,
                                 version = version + 1
                             WHERE id = $3 AND status = 'created'",
                        )
                        .bind(&created.provider_ref)
                        .bind(now)
                        .bind(&row.intent.id)
                        .execute(&mut *tx)
                        .await?;
                        tx.commit().await?;
                        Ok::<_, CommerceError>(())
                    })?;
                }
                self.pay_intent(commerce, &row.intent.actor_id, &row.intent.id)
            }
            Err(error) => {
                if error == crate::ProviderError::Rejected {
                    let now = commerce.now();
                    self.block_on(async {
                        sqlx::query(
                            "UPDATE commerce_payment_intents
                             SET status = 'failed', updated_at = $1, version = version + 1
                             WHERE id = $2 AND status = 'created'",
                        )
                        .bind(now)
                        .bind(&row.intent.id)
                        .execute(&self.pool)
                        .await?;
                        Ok::<_, CommerceError>(())
                    })?;
                }
                Err(map_provider(error))
            }
        }
    }

    /// 过期单个意图（连接级自动提交，对应 SQLite `expire_intent`）。
    fn pay_expire_intent(&self, commerce: &Commerce, intent_id: &str) -> Result<()> {
        let now = commerce.now();
        self.block_on(async {
            sqlx::query(
                "UPDATE commerce_payment_intents
                 SET status = 'expired', updated_at = $1, version = version + 1
                 WHERE id = $2 AND status IN ('created', 'pending')",
            )
            .bind(now)
            .bind(intent_id)
            .execute(&self.pool)
            .await?;
            Ok(())
        })
    }

    /// 供应商证据确认失败时前进为失败态（对应 SQLite `mark_intent_failed`）。
    fn pay_mark_intent_failed(&self, commerce: &Commerce, intent_id: &str) -> Result<()> {
        let now = commerce.now();
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            pg_mark_intent_failed_conn(&mut conn, intent_id, now).await
        })
    }

    /// 创建意图的事务体：幂等命中直接回读，否则建钱包、插意图并回读。
    async fn pg_prepare_intent(
        &self,
        commerce: &Commerce,
        direction: IntentDirection,
        actor: &str,
        payee: &str,
        amount: Money,
        business_key: &str,
        now: i64,
    ) -> Result<PgIntentRow> {
        let scoped_key = format!("intent:{business_key}");
        let digest = store::digest_hex(&[
            direction.as_str(),
            actor,
            payee,
            &amount.minor().to_string(),
            amount.currency().as_str(),
        ]);
        let mut tx = self.pool.begin().await?;
        if let Some(existing) = pg_load_by_business_key(&mut *tx, &scoped_key).await? {
            if existing.0 != digest {
                return Err(CommerceError::IdempotencyConflict);
            }
            // 与 SQLite 一致：只读命中不 commit，事务随 drop 回滚。
            return Ok(existing.1);
        }
        let id = store::new_id(commerce.entropy());
        let mut nonce = [0u8; 16];
        commerce.entropy().fill(&mut nonce);
        let nonce_hash = store::digest_hex(&["nonce", &hex::encode(nonce)]);
        let expires_at = now + commerce.config.payment_ttl_ms;
        ensure_wallet(
            &mut *tx,
            actor,
            amount.currency(),
            commerce.config.fund_class,
            now,
        )
        .await?;
        ensure_wallet(
            &mut *tx,
            payee,
            amount.currency(),
            commerce.config.fund_class,
            now,
        )
        .await?;
        sqlx::query(
            "INSERT INTO commerce_payment_intents
                (id, business_key, request_digest, direction, actor_id, payee_id,
                 amount_minor, currency, status, provider, provider_ref, nonce_hash,
                 qr_token_hash, expires_at, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'created', $9, NULL, $10,
                     $11, $12, $13, $14)",
        )
        .bind(&id)
        .bind(&scoped_key)
        .bind(&digest)
        .bind(direction.as_str())
        .bind(actor)
        .bind(payee)
        .bind(amount.minor())
        .bind(amount.currency().as_str())
        .bind(commerce.provider_name())
        .bind(&nonce_hash)
        .bind(String::new())
        .bind(expires_at)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let row = pg_load_intent(&mut *tx, &id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        tx.commit().await?;
        Ok(row)
    }
}

// ---------------------------------------------------------------------------
// 行映射
// ---------------------------------------------------------------------------

async fn pg_load_intent(conn: &mut PgConnection, id: &str) -> Result<Option<PgIntentRow>> {
    let row = sqlx::query(
        "SELECT id, business_key, direction, actor_id, payee_id, amount_minor, currency,
                status, provider_ref, nonce_hash, refunded_minor, expires_at,
                created_at, updated_at, request_digest
         FROM commerce_payment_intents WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(pg_build_row).transpose()
}

async fn pg_load_by_business_key(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Option<(String, PgIntentRow)>> {
    let row = sqlx::query(
        "SELECT id, business_key, direction, actor_id, payee_id, amount_minor, currency,
                status, provider_ref, nonce_hash, refunded_minor, expires_at,
                created_at, updated_at, request_digest
         FROM commerce_payment_intents WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let raw = pg_scan_row(&row)?;
    let digest = raw.digest.clone();
    Ok(Some((digest, pg_build_row_from_raw(raw)?)))
}

fn pg_scan_row(row: &sqlx::postgres::PgRow) -> Result<PgRawIntent> {
    Ok(PgRawIntent {
        id: row.get("id"),
        direction: row.get("direction"),
        actor_id: row.get("actor_id"),
        payee_id: row.get("payee_id"),
        amount_minor: row.get("amount_minor"),
        currency: row.get("currency"),
        status: row.get("status"),
        provider_ref: row.get("provider_ref"),
        nonce_hash: row.get("nonce_hash"),
        refunded_minor: row.get("refunded_minor"),
        expires_at: row.get("expires_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        digest: row.get("request_digest"),
    })
}

fn pg_build_row(row: sqlx::postgres::PgRow) -> Result<PgIntentRow> {
    let raw = pg_scan_row(&row)?;
    pg_build_row_from_raw(raw)
}

fn pg_build_row_from_raw(raw: PgRawIntent) -> Result<PgIntentRow> {
    let direction = IntentDirection::parse(&raw.direction)
        .ok_or_else(|| CommerceError::BadInput("stored intent direction".into()))?;
    let status = IntentStatus::parse(&raw.status)
        .ok_or_else(|| CommerceError::BadInput("stored intent status".into()))?;
    let currency = Currency::parse(&raw.currency)?;
    Ok(PgIntentRow {
        intent: PaymentIntent {
            id: raw.id,
            direction,
            actor_id: raw.actor_id,
            payee_id: raw.payee_id,
            amount: Money::from_minor(raw.amount_minor, currency),
            status,
            provider_ref: raw.provider_ref,
            refunded_minor: raw.refunded_minor,
            expires_at: raw.expires_at,
            created_at: raw.created_at,
            updated_at: raw.updated_at,
        },
        nonce_hash: raw.nonce_hash,
    })
}

// ---------------------------------------------------------------------------
// 票据签名（与 SQLite `ticket` / `ticket_signature` / `payee_tag` 一致）
// ---------------------------------------------------------------------------

fn pg_payee_tag(payee: &str) -> String {
    store::digest_hex(&["payee", payee])[..16].to_string()
}

fn pg_ticket_signature(commerce: &Commerce, row: &PgIntentRow) -> String {
    store::hmac_hex(
        commerce.config.qr_secret.as_slice(),
        &[
            "v1",
            &row.intent.id,
            &row.intent.amount.minor().to_string(),
            row.intent.amount.currency().as_str(),
            &pg_payee_tag(&row.intent.payee_id),
            &row.intent.expires_at.to_string(),
            &row.nonce_hash,
        ],
    )
}

fn pg_ticket(commerce: &Commerce, row: &PgIntentRow) -> Result<PaymentTicket> {
    Ok(PaymentTicket {
        intent_id: row.intent.id.clone(),
        token: format!(
            "v1.{}.{}.{}.{}.{}.{}",
            row.intent.id,
            row.intent.amount.minor(),
            row.intent.amount.currency(),
            pg_payee_tag(&row.intent.payee_id),
            row.intent.expires_at,
            pg_ticket_signature(commerce, row)
        ),
        expires_at: row.intent.expires_at,
    })
}

// ---------------------------------------------------------------------------
// 状态机纯函数（与 SQLite intents.rs 一致）
// ---------------------------------------------------------------------------

fn pg_is_terminal_status(status: IntentStatus) -> bool {
    matches!(
        status,
        IntentStatus::Succeeded
            | IntentStatus::Refunded
            | IntentStatus::PartiallyRefunded
            | IntentStatus::Failed
            | IntentStatus::Expired
    )
}

fn pg_pay_status_gate(
    status: IntentStatus,
    current: &PaymentIntent,
) -> Result<Option<PaymentIntent>> {
    match status {
        IntentStatus::Expired => Err(CommerceError::Expired),
        IntentStatus::Succeeded | IntentStatus::Refunded | IntentStatus::PartiallyRefunded => {
            Ok(Some(current.clone()))
        }
        IntentStatus::Failed => Err(CommerceError::IllegalTransition("intent failed".into())),
        IntentStatus::Created | IntentStatus::Pending => Ok(None),
    }
}

async fn pg_mark_intent_failed_conn(
    conn: &mut PgConnection,
    intent_id: &str,
    now: i64,
) -> Result<()> {
    sqlx::query(
        "UPDATE commerce_payment_intents
         SET status = 'failed', updated_at = $1, version = version + 1
         WHERE id = $2 AND status IN ('created', 'pending')",
    )
    .bind(now)
    .bind(intent_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 成功入账（对应 SQLite capture.rs）
// ---------------------------------------------------------------------------

async fn pg_apply_success(
    conn: &mut PgConnection,
    commerce: &Commerce,
    intent_id: &str,
    provider_ref: &str,
    now: i64,
) -> Result<()> {
    let row = pg_load_intent(conn, intent_id)
        .await?
        .ok_or(CommerceError::NotFound)?;
    if row.intent.status == IntentStatus::Succeeded {
        return Ok(());
    }
    if !matches!(
        row.intent.status,
        IntentStatus::Created | IntentStatus::Pending
    ) {
        return Err(CommerceError::IllegalTransition(format!(
            "cannot settle intent in state {}",
            row.intent.status.as_str()
        )));
    }
    let currency = row.intent.amount.currency();
    pg_post_capture(
        conn,
        commerce,
        intent_id,
        &row.intent.payee_id,
        row.intent.amount.minor(),
        currency,
        now,
    )
    .await?;
    sqlx::query(
        "UPDATE commerce_payment_intents
         SET status = 'succeeded',
             provider_ref = COALESCE(provider_ref, $1),
             updated_at = $2,
             version = version + 1
         WHERE id = $3 AND status IN ('created', 'pending')",
    )
    .bind(provider_ref)
    .bind(now)
    .bind(intent_id)
    .execute(&mut *conn)
    .await?;
    pg_emit_outbox(
        conn,
        commerce,
        "payment.succeeded",
        intent_id,
        &serde_json::json!({
            "intent_id": intent_id,
            "amount_minor": row.intent.amount.minor().to_string(),
            "currency": currency.as_str(),
        }),
        now,
    )
    .await?;
    Ok(())
}

/// 把一笔成功的支付记成复式分录：借记外部世界、贷记收款钱包。
async fn pg_post_capture(
    conn: &mut PgConnection,
    commerce: &Commerce,
    intent_id: &str,
    payee_id: &str,
    amount_minor: i64,
    currency: Currency,
    now: i64,
) -> Result<()> {
    let payee = ensure_wallet(conn, payee_id, currency, commerce.config.fund_class, now).await?;
    let external = store::external_account(commerce.provider_name(), currency);
    wxlike_ledger::pg_tx::create_account(
        conn,
        &external,
        AccountType::Revenue.as_str(),
        currency.as_str(),
        commerce.config.fund_class.as_str(),
        "",
        now,
    )
    .await?;
    let request = PostingRequest::new(
        format!("intent:{intent_id}:success"),
        "payment.succeeded",
        currency,
        vec![
            PostingLine::debit(external, amount_minor),
            PostingLine::credit(payee, amount_minor),
        ],
    )
    .with_memo("payment captured");
    let digest = wxlike_ledger::request_digest(&request)?;
    let input = posting_input(&request);
    wxlike_ledger::pg_tx::post_checked(conn, &input, now, &digest).await?;
    Ok(())
}

/// 写 outbox 事件（对应 SQLite `store::emit`）。
async fn pg_emit_outbox(
    conn: &mut PgConnection,
    commerce: &Commerce,
    event_type: &str,
    aggregate_id: &str,
    payload: &serde_json::Value,
    now: i64,
) -> Result<String> {
    let event_id = store::new_id(commerce.entropy());
    sqlx::query(
        "INSERT INTO commerce_outbox
            (event_id, aggregate_id, event_type, payload_json, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&event_id)
    .bind(aggregate_id)
    .bind(event_type)
    .bind(payload.to_string())
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(event_id)
}

// ---------------------------------------------------------------------------
// 供应商回调（对应 SQLite webhook.rs）
// ---------------------------------------------------------------------------

/// 安全计算 `now - ts` 的绝对毫秒差（与 SQLite `skew_abs_ms` 一致）。
fn pg_skew_abs_ms(now: i64, ts: i64) -> Result<i64> {
    let diff = now.checked_sub(ts).ok_or(CommerceError::InvalidSignature)?;
    diff.checked_abs().ok_or(CommerceError::InvalidSignature)
}

/// 在调用方事务内落地一次回调效果（对应 SQLite `apply_webhook_effect`）。
async fn pg_apply_webhook_effect(
    conn: &mut PgConnection,
    commerce: &Commerce,
    payload: &WebhookPayload,
    event_digest: &str,
    now: i64,
) -> Result<(bool, String, IntentStatus)> {
    let row = pg_load_intent(conn, &payload.intent_id)
        .await?
        .ok_or(CommerceError::NotFound)?;
    pg_ensure_webhook_matches(&row.intent, payload)?;
    pg_record_event(conn, payload, event_digest, now).await?;
    let (applied, reason) = pg_apply_webhook_event(conn, commerce, payload, now).await?;
    sqlx::query("UPDATE commerce_payment_events SET applied = $1, reason = $2 WHERE event_id = $3")
        .bind(applied)
        .bind(&reason)
        .bind(&payload.event_id)
        .execute(&mut *conn)
        .await?;
    let updated = pg_load_intent(conn, &payload.intent_id)
        .await?
        .ok_or(CommerceError::NotFound)?;
    Ok((applied, reason, updated.intent.status))
}

/// 读回事件表里某个 `event_id` 冻结的载荷摘要。
async fn pg_stored_event_digest(conn: &mut PgConnection, event_id: &str) -> Result<Option<String>> {
    let row = sqlx::query("SELECT payload_digest FROM commerce_payment_events WHERE event_id = $1")
        .bind(event_id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row.map(|r| r.get::<String, _>("payload_digest")))
}

/// 读回幂等键下的既有回调结果：`(存储摘要, 首次结果)`。
async fn pg_load_callback(
    conn: &mut PgConnection,
    scoped_key: &str,
) -> Result<Option<(String, CallbackOutcome)>> {
    let row = sqlx::query(
        "SELECT request_digest, result_json FROM commerce_provider_callbacks
         WHERE business_key = $1",
    )
    .bind(scoped_key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let digest: String = row.get("request_digest");
    let result_json: String = row.get("result_json");
    let outcome: CallbackOutcome = serde_json::from_str(&result_json)
        .map_err(|_| CommerceError::BadInput("stored callback result".into()))?;
    Ok(Some((digest, outcome)))
}

/// 写回调台账一行。
async fn pg_insert_callback(
    conn: &mut PgConnection,
    commerce: &Commerce,
    envelope: &CallbackEnvelope,
    digest: &str,
    outcome: &CallbackOutcome,
    now: i64,
) -> Result<()> {
    let result_json = serde_json::to_string(outcome)
        .map_err(|error| CommerceError::BadInput(format!("callback result: {error}")))?;
    let id = store::new_id(commerce.entropy());
    let business_key = envelope.business_key();
    sqlx::query(
        "INSERT INTO commerce_provider_callbacks
            (id, business_key, operation_id, event_id, intent_id, kind, provider_ref,
             amount_minor, currency, request_digest, result_json, applied, reason,
             received_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(&id)
    .bind(&business_key)
    .bind(&envelope.operation_id)
    .bind(&envelope.event_id)
    .bind(&envelope.intent_id)
    .bind(&envelope.kind)
    .bind(&envelope.provider_ref)
    .bind(envelope.amount_minor)
    .bind(&envelope.currency)
    .bind(digest)
    .bind(&result_json)
    .bind(outcome.applied)
    .bind(&outcome.reason)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// 按操作号读取台账记录。
async fn pg_load_callback_by_operation(
    conn: &mut PgConnection,
    operation_id: &str,
) -> Result<Option<CallbackRecord>> {
    let row = sqlx::query(
        "SELECT result_json, received_at FROM commerce_provider_callbacks
         WHERE operation_id = $1",
    )
    .bind(operation_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let result_json: String = row.get("result_json");
    let received_at: i64 = row.get("received_at");
    let mut outcome: CallbackOutcome = serde_json::from_str(&result_json)
        .map_err(|_| CommerceError::BadInput("stored callback result".into()))?;
    // 库里存的是首次投递的结果；按操作号回读时它已经是"过去完成的操作"。
    outcome.replayed = true;
    Ok(Some(CallbackRecord {
        outcome,
        received_at,
    }))
}

/// 回调声称的金额/币种/供应商引用必须与本地意图一致。
fn pg_ensure_webhook_matches(intent: &PaymentIntent, payload: &WebhookPayload) -> Result<()> {
    let currency = Currency::parse(&payload.currency)?;
    if intent.amount.minor() != payload.amount_minor || intent.amount.currency() != currency {
        return Err(CommerceError::BadInput(
            "webhook amount does not match the intent".into(),
        ));
    }
    if let Some(reference) = intent.provider_ref.as_deref() {
        if reference != payload.provider_ref {
            return Err(CommerceError::BadInput(
                "webhook provider reference does not match".into(),
            ));
        }
    }
    Ok(())
}

/// 事件去重 + 落库：同一 event_id 第二次到达直接拒绝。
async fn pg_record_event(
    conn: &mut PgConnection,
    payload: &WebhookPayload,
    digest: &str,
    now: i64,
) -> Result<()> {
    let duplicate = sqlx::query("SELECT event_id FROM commerce_payment_events WHERE event_id = $1")
        .bind(&payload.event_id)
        .fetch_optional(&mut *conn)
        .await?;
    if duplicate.is_some() {
        return Err(CommerceError::Replay);
    }
    sqlx::query(
        "INSERT INTO commerce_payment_events
            (event_id, intent_id, kind, provider_ref, amount_minor, currency,
             payload_digest, received_at, applied, reason)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, FALSE, '')",
    )
    .bind(&payload.event_id)
    .bind(&payload.intent_id)
    .bind(&payload.kind)
    .bind(&payload.provider_ref)
    .bind(payload.amount_minor)
    .bind(&payload.currency)
    .bind(digest)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// 按事件类别推进意图状态；返回 (是否生效, 原因)。
async fn pg_apply_webhook_event(
    conn: &mut PgConnection,
    commerce: &Commerce,
    payload: &WebhookPayload,
    now: i64,
) -> Result<(bool, String)> {
    let row = pg_load_intent(conn, &payload.intent_id)
        .await?
        .ok_or(CommerceError::NotFound)?;
    match payload.kind.as_str() {
        "payment.succeeded" => match row.intent.status {
            IntentStatus::Created | IntentStatus::Pending => {
                pg_apply_success(
                    conn,
                    commerce,
                    &payload.intent_id,
                    &payload.provider_ref,
                    now,
                )
                .await?;
                Ok((true, String::new()))
            }
            IntentStatus::Succeeded => Ok((false, "already succeeded".to_string())),
            _ => Ok((false, "terminal state".to_string())),
        },
        "payment.failed" => match row.intent.status {
            IntentStatus::Created | IntentStatus::Pending => {
                sqlx::query(
                    "UPDATE commerce_payment_intents
                     SET status = 'failed', updated_at = $1, version = version + 1
                     WHERE id = $2 AND status IN ('created', 'pending')",
                )
                .bind(now)
                .bind(&payload.intent_id)
                .execute(&mut *conn)
                .await?;
                Ok((true, String::new()))
            }
            _ => Ok((false, "out-of-order".to_string())),
        },
        _ => Err(CommerceError::BadInput("unknown webhook kind".into())),
    }
}
