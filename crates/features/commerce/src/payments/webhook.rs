//! 供应商回调：原始 body 验签、时间窗、事件去重、幂等台账与状态推进。

use rusqlite::{named_params, params, Connection, OptionalExtension, TransactionBehavior};

use wxlike_ledger::Currency;

use crate::error::{CommerceError, Result};
use crate::ports::Entropy;
use crate::store;
use crate::Commerce;

use super::capture::apply_success;
use super::store::load_intent;
use super::{
    CallbackEnvelope, CallbackOutcome, CallbackRecord, IntentStatus, PaymentIntent, WebhookOutcome,
    WebhookPayload,
};

impl Commerce {
    /// 回调签名（供应商与接入方共用同一规范）。
    #[must_use]
    pub fn webhook_signature(&self, raw_body: &str) -> String {
        store::hmac_hex(self.config.webhook_secret.as_slice(), &[raw_body])
    }

    /// 处理供应商回调（旧入口：只按 `event_id` 去重）。
    ///
    /// # Errors
    /// 签名错误、时间窗外、金额/币种不符、重复事件或存储失败。
    pub async fn handle_webhook(&self, raw_body: &str, signature: &str) -> Result<WebhookOutcome> {
        let now = self.now();
        let (payload, digest) = self.verify_webhook(raw_body, signature)?;
        if let Some(pg) = &self.pg {
            return pg.pay_handle_webhook(self, &payload, &digest, now).await;
        }
        let event_id = payload.event_id.clone();
        let ctx = self.sqlite_ctx();
        let (applied, _reason, status) = self
            .with_sqlite(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let effect = apply_webhook_effect(&tx, &ctx, &payload, &digest, now)?;
                tx.commit()?;
                Ok(effect)
            })
            .await?;
        Ok(WebhookOutcome {
            event_id,
            applied: applied == 1,
            status,
        })
    }

    /// 处理带 `operation_id` 的供应商回调端点入口。
    ///
    /// 幂等与防重放走 crate 内 `store::replay()` / `store::replay_legs()`
    /// 这一套唯一入口：
    /// * 同 `operation_id` + 同业务摘要 **且事件腿也已落库** → 返回首次
    ///   结果，`replayed = true`，不写事件、不推状态、不记账、不出 outbox；
    /// * 同 `operation_id` + 异业务摘要 → [`CommerceError::IdempotencyConflict`]；
    /// * 换 `operation_id` 再投同一 `event_id` → [`CommerceError::Replay`]
    ///   （事件表去重，与新入参无关）。
    ///
    /// "每条腿都落了库才算重放"是从 Blnk 的 inflight 动作重放判定借来的
    /// （见 `third_party/reviews/patches/UP-BLNK-replay-legs.md`）：只命中
    /// 台账腿、事件腿还缺着的状态不能被当成"已经做完"。
    ///
    /// 首次投递的效果（事件行 + 状态推进 + 复式分录 + outbox + 台账行）在
    /// 同一个 `IMMEDIATE` 事务里提交：崩溃只会导致"全无"或"全无重复"，
    /// 不会出现半笔入账。
    ///
    /// # Errors
    /// 验签失败、时间窗外、参数非法、幂等冲突、事件重复或存储失败。
    pub async fn handle_provider_callback(
        &self,
        raw_body: &str,
        signature: &str,
    ) -> Result<CallbackOutcome> {
        let now = self.now();
        let envelope = self.verify_callback(raw_body, signature)?;
        let scoped_key = envelope.business_key();
        let digest = envelope.digest();
        let event_digest = envelope.event_digest();
        let payload = envelope.payload();
        let skew_ms = self.config.callback_skew_ms;
        if let Some(pg) = &self.pg {
            return pg
                .pay_handle_provider_callback(
                    self,
                    &envelope,
                    &payload,
                    &digest,
                    &event_digest,
                    now,
                )
                .await;
        }
        let ctx = self.sqlite_ctx();
        let operation_id = envelope.operation_id.clone();
        let event_id = envelope.event_id.clone();
        let intent_id = envelope.intent_id.clone();
        let kind = envelope.kind.clone();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let stored_callback = load_callback(&tx, &scoped_key)?;
            let stored_event = stored_event_digest(&tx, &payload.event_id)?;
            let replayed = store::replay_legs(&[
                store::Leg {
                    name: "provider callback",
                    stored: stored_callback.as_ref().map(|(d, _)| d.as_str()),
                    digest: &digest,
                },
                store::Leg {
                    name: "provider event",
                    stored: stored_event.as_deref(),
                    digest: &event_digest,
                },
            ])?;
            if replayed {
                let previous = store::replay(stored_callback, &digest)?.ok_or_else(|| {
                    CommerceError::BadInput("callback ledger row vanished".into())
                })?;
                tx.commit()?;
                return Ok(previous.mark_replayed());
            }
            // 时间窗只约束"新效果"那一次：重试可能发生在很久以后，此时命中重放
            // 应当原样返回首次结果，而不是把合法重试误判成伪造。
            if skew_abs_ms(now, envelope.timestamp_ms)? > skew_ms {
                return Err(CommerceError::InvalidSignature);
            }
            let (applied, reason, status) =
                apply_webhook_effect(&tx, &ctx, &payload, &event_digest, now)?;
            let outcome = CallbackOutcome {
                operation_id,
                event_id,
                intent_id,
                kind,
                applied: applied == 1,
                replayed: false,
                status: status.as_str().to_string(),
                reason,
            };
            insert_callback(&tx, ctx.entropy(), &envelope, &digest, &outcome, now)?;
            tx.commit()?;
            Ok(outcome)
        })
        .await
    }

    /// 按 `operation_id` 读回回调台账（值班排障、对账与端到端重放取证）。
    ///
    /// # Errors
    /// 参数非法或存储失败。
    pub async fn provider_callback(&self, operation_id: &str) -> Result<Option<CallbackRecord>> {
        store::validate_id("operation", operation_id)?;
        if let Some(pg) = &self.pg {
            return pg.pay_provider_callback(operation_id).await;
        }
        let operation_id = operation_id.to_string();
        self.with_sqlite(move |conn| load_callback_by_operation(conn, &operation_id))
            .await
    }

    /// 验签、解析与时间窗校验；返回载荷与载荷摘要。
    fn verify_webhook(&self, raw_body: &str, signature: &str) -> Result<(WebhookPayload, String)> {
        if !store::hmac_verify(
            self.config.webhook_secret.as_slice(),
            &[raw_body],
            signature,
        ) {
            return Err(CommerceError::InvalidSignature);
        }
        let payload: WebhookPayload = serde_json::from_str(raw_body)
            .map_err(|_| CommerceError::BadInput("webhook body".into()))?;
        store::validate_id("event", &payload.event_id)?;
        store::validate_id("intent", &payload.intent_id)?;
        if skew_abs_ms(self.now(), payload.timestamp_ms)? > self.config.callback_skew_ms {
            return Err(CommerceError::InvalidSignature);
        }
        if payload.amount_minor <= 0 {
            return Err(CommerceError::BadInput("webhook amount".into()));
        }
        Currency::parse(&payload.currency)?;
        let digest = store::digest_hex(&[
            &payload.event_id,
            &payload.intent_id,
            &payload.kind,
            &payload.provider_ref,
            &payload.amount_minor.to_string(),
            &payload.currency,
        ]);
        Ok((payload, digest))
    }

    /// 验签并校验带 `operation_id` 的回调信封。
    ///
    /// 签名对象是**原始 body 字节**（不是重新序列化的 JSON），与
    /// [`Self::webhook_signature`] 同一套规范；这样网关/中间层改写键顺序
    /// 或空白时不会出现"看起来一样但验签失败"的运维陷阱。
    ///
    /// 这里刻意不做时间窗判定：`handle_provider_callback` 需要在重放命中时
    /// 原样返回首次结果，时间窗只用于闸门新效果。
    fn verify_callback(&self, raw_body: &str, signature: &str) -> Result<CallbackEnvelope> {
        if !store::hmac_verify(
            self.config.webhook_secret.as_slice(),
            &[raw_body],
            signature,
        ) {
            return Err(CommerceError::InvalidSignature);
        }
        let envelope: CallbackEnvelope = serde_json::from_str(raw_body)
            .map_err(|_| CommerceError::BadInput("callback body".into()))?;
        store::validate_id("operation", &envelope.operation_id)?;
        store::validate_id("event", &envelope.event_id)?;
        store::validate_id("intent", &envelope.intent_id)?;
        store::validate_id("provider_ref", &envelope.provider_ref)?;
        if !matches!(
            envelope.kind.as_str(),
            "payment.succeeded" | "payment.failed"
        ) {
            return Err(CommerceError::BadInput("unknown callback kind".into()));
        }
        if envelope.amount_minor <= 0 {
            return Err(CommerceError::BadInput("callback amount".into()));
        }
        Currency::parse(&envelope.currency)?;
        Ok(envelope)
    }
}

/// 安全计算 `now - ts` 的绝对毫秒差。减法或取绝对值溢出（如时间戳为
/// `i64::MIN`）时 fail-closed 返回 [`CommerceError::InvalidSignature`]，
/// 绝不靠回绕把异常时间戳判成"在窗口内"。
fn skew_abs_ms(now: i64, ts: i64) -> Result<i64> {
    let diff = now.checked_sub(ts).ok_or(CommerceError::InvalidSignature)?;
    diff.checked_abs().ok_or(CommerceError::InvalidSignature)
}

/// 在调用方事务内落地一次回调效果。
///
/// 两条入口（[`Commerce::handle_webhook`] 与
/// [`Commerce::handle_provider_callback`]）共用这一份实现，幂等与状态推进
/// 因此只有一个语义来源；回调端点不会另造一套"看起来一样"的入账路径。
fn apply_webhook_effect(
    conn: &Connection,
    ctx: &store::SqliteCtx,
    payload: &WebhookPayload,
    event_digest: &str,
    now: i64,
) -> Result<(i64, String, IntentStatus)> {
    let row = load_intent(conn, &payload.intent_id)?.ok_or(CommerceError::NotFound)?;
    ensure_webhook_matches(&row.intent, payload)?;
    record_event(conn, payload, event_digest, now)?;
    let (applied, reason) = apply_webhook_event(conn, ctx, payload, now)?;
    conn.execute(
        "UPDATE commerce_payment_events SET applied = ?1, reason = ?2 WHERE event_id = ?3",
        params![applied, reason, payload.event_id],
    )?;
    let updated = load_intent(conn, &payload.intent_id)?.ok_or(CommerceError::NotFound)?;
    Ok((applied, reason, updated.intent.status))
}

/// 读回事件表里某个 `event_id` 冻结的载荷摘要（幂等判定的第二条腿）。
///
/// Blnk 也是先按引用问"这个键占没占"再取整行
/// （`transaction_inflight.go:691-712` 的 `TransactionExistsByRef` →
/// `GetTransactionByRef` 两步式）：判定"是否重放"只需要摘要，不需要把
/// 首次效果的载荷整份读出来。
fn stored_event_digest(conn: &Connection, event_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT payload_digest FROM commerce_payment_events WHERE event_id = ?1",
            params![event_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
}

/// 读回幂等键下的既有回调结果：`(存储摘要, 首次结果)`。
fn load_callback(conn: &Connection, scoped_key: &str) -> Result<Option<(String, CallbackOutcome)>> {
    let row = conn
        .query_row(
            "SELECT request_digest, result_json FROM commerce_provider_callbacks
             WHERE business_key = ?1",
            params![scoped_key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((digest, result_json)) = row else {
        return Ok(None);
    };
    let outcome: CallbackOutcome = serde_json::from_str(&result_json)
        .map_err(|_| CommerceError::BadInput("stored callback result".into()))?;
    Ok(Some((digest, outcome)))
}

/// 写回调台账一行。业务键唯一约束是最后一道防线：即使并发窗口里两次都
/// 判定为"新"，第二次也会在 `IMMEDIATE` 事务内撞上 UNIQUE 并整体回滚。
fn insert_callback(
    conn: &Connection,
    entropy: &dyn Entropy,
    envelope: &CallbackEnvelope,
    digest: &str,
    outcome: &CallbackOutcome,
    now: i64,
) -> Result<()> {
    let result_json = serde_json::to_string(outcome)
        .map_err(|error| CommerceError::BadInput(format!("callback result: {error}")))?;
    let id = store::new_id(entropy);
    let business_key = envelope.business_key();
    let amount_minor = envelope.amount_minor;
    let applied = i64::from(outcome.applied);
    conn.execute(
        "INSERT INTO commerce_provider_callbacks
            (id, business_key, operation_id, event_id, intent_id, kind, provider_ref,
             amount_minor, currency, request_digest, result_json, applied, reason,
             received_at)
         VALUES(:id, :business_key, :operation_id, :event_id, :intent_id, :kind,
                :provider_ref, :amount_minor, :currency, :request_digest,
                :result_json, :applied, :reason, :received_at)",
        named_params! {
            ":id": id,
            ":business_key": business_key,
            ":operation_id": envelope.operation_id,
            ":event_id": envelope.event_id,
            ":intent_id": envelope.intent_id,
            ":kind": envelope.kind,
            ":provider_ref": envelope.provider_ref,
            ":amount_minor": amount_minor,
            ":currency": envelope.currency,
            ":request_digest": digest,
            ":result_json": result_json,
            ":applied": applied,
            ":reason": outcome.reason,
            ":received_at": now,
        },
    )?;
    Ok(())
}

/// 按操作号读取台账记录。
fn load_callback_by_operation(
    conn: &Connection,
    operation_id: &str,
) -> Result<Option<CallbackRecord>> {
    let row = conn
        .query_row(
            "SELECT result_json, received_at FROM commerce_provider_callbacks
             WHERE operation_id = ?1",
            params![operation_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?;
    let Some((result_json, received_at)) = row else {
        return Ok(None);
    };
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
fn ensure_webhook_matches(intent: &PaymentIntent, payload: &WebhookPayload) -> Result<()> {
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
fn record_event(conn: &Connection, payload: &WebhookPayload, digest: &str, now: i64) -> Result<()> {
    let duplicate: Option<String> = conn
        .query_row(
            "SELECT event_id FROM commerce_payment_events WHERE event_id = ?1",
            params![payload.event_id],
            |r| r.get(0),
        )
        .optional()?;
    if duplicate.is_some() {
        return Err(CommerceError::Replay);
    }
    conn.execute(
        "INSERT INTO commerce_payment_events
            (event_id, intent_id, kind, provider_ref, amount_minor, currency,
             payload_digest, received_at, applied, reason)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, '')",
        params![
            payload.event_id,
            payload.intent_id,
            payload.kind,
            payload.provider_ref,
            payload.amount_minor,
            payload.currency,
            digest,
            now
        ],
    )?;
    Ok(())
}

/// 按事件类别推进意图状态；返回 (是否生效, 原因)。
fn apply_webhook_event(
    conn: &Connection,
    ctx: &store::SqliteCtx,
    payload: &WebhookPayload,
    now: i64,
) -> Result<(i64, String)> {
    let row = load_intent(conn, &payload.intent_id)?.ok_or(CommerceError::NotFound)?;
    match payload.kind.as_str() {
        "payment.succeeded" => match row.intent.status {
            IntentStatus::Created | IntentStatus::Pending => {
                apply_success(
                    conn,
                    ctx,
                    &payload.intent_id,
                    &payload.provider_ref,
                    now,
                )?;
                Ok((1, String::new()))
            }
            IntentStatus::Succeeded => Ok((0, "already succeeded".to_string())),
            _ => Ok((0, "terminal state".to_string())),
        },
        "payment.failed" => match row.intent.status {
            IntentStatus::Created | IntentStatus::Pending => {
                conn.execute(
                    "UPDATE commerce_payment_intents
                     SET status = 'failed', updated_at = ?1, version = version + 1
                     WHERE id = ?2 AND status IN ('created', 'pending')",
                    params![now, payload.intent_id],
                )?;
                Ok((1, String::new()))
            }
            _ => Ok((0, "out-of-order".to_string())),
        },
        _ => Err(CommerceError::BadInput("unknown webhook kind".into())),
    }
}
