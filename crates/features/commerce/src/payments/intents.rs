//! 支付意图生命周期：创建/推进、付款、扫码票据、过期与供应商查询自愈。

use rusqlite::{named_params, params, Connection, TransactionBehavior};

use wxlike_ledger::{Currency, Money};

use crate::error::{CommerceError, Result};
use crate::ports::{map_provider, ProviderIntentRequest, ProviderPaymentStatus};
use crate::store;
use crate::Commerce;

use super::capture::apply_success;
use super::store::{load_by_business_key, load_intent};
use super::{IntentDirection, IntentRow, IntentStatus, PaymentIntent, PaymentTicket};

impl Commerce {
    /// 创建支付意图并返回二维码票据。
    ///
    /// `payer` 是扫码/下单方，`payee` 是收款方；充值场景两者相同。
    ///
    /// # Errors
    /// 参数非法、金额超限、业务键冲突或供应商失败。
    pub async fn create_payment_intent(
        &self,
        direction: IntentDirection,
        actor: &str,
        payee: &str,
        amount: Money,
        business_key: &str,
    ) -> Result<(PaymentIntent, PaymentTicket)> {
        store::validate_id("actor", actor)?;
        store::validate_id("payee", payee)?;
        store::validate_key(business_key)?;
        store::check_limit(amount, self.config.max_payment_minor)?;
        let now = self.now();
        if let Some(pg) = &self.pg {
            return pg
                .pay_create_intent(self, direction, actor, payee, amount, business_key, now)
                .await;
        }
        let row = self
            .prepare_intent(direction, actor, payee, amount, business_key, now)
            .await?;
        let ticket = self.ticket(&row)?;
        let intent = self.advance_provider(&row).await?;
        Ok((intent, ticket))
    }

    async fn prepare_intent(
        &self,
        direction: IntentDirection,
        actor: &str,
        payee: &str,
        amount: Money,
        business_key: &str,
        now: i64,
    ) -> Result<IntentRow> {
        let scoped_key = format!("intent:{business_key}");
        let digest = store::digest_hex(&[
            direction.as_str(),
            actor,
            payee,
            &amount.minor().to_string(),
            amount.currency().as_str(),
        ]);
        let actor = actor.to_string();
        let payee = payee.to_string();
        let expires_at = now + self.config.payment_ttl_ms;
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(existing) = load_by_business_key(&tx, &scoped_key)? {
                if existing.0 != digest {
                    return Err(CommerceError::IdempotencyConflict);
                }
                return Ok(existing.1);
            }
            let id = store::new_id(ctx.entropy());
            let mut nonce = [0u8; 16];
            ctx.entropy().fill(&mut nonce);
            let nonce_hash = store::digest_hex(&["nonce", &hex::encode(nonce)]);
            store::ensure_wallet(&tx, &actor, amount.currency(), ctx.fund_class, now)?;
            store::ensure_wallet(&tx, &payee, amount.currency(), ctx.fund_class, now)?;
            tx.execute(
                "INSERT INTO commerce_payment_intents
                    (id, business_key, request_digest, direction, actor_id, payee_id,
                     amount_minor, currency, status, provider, provider_ref, nonce_hash,
                     qr_token_hash, expires_at, created_at, updated_at)
                 VALUES(:id, :business_key, :digest, :direction, :actor_id, :payee_id,
                        :amount_minor, :currency, 'created', :provider, NULL, :nonce_hash,
                        :qr_token_hash, :expires_at, :now, :now)",
                named_params! {
                    ":id": id,
                    ":business_key": scoped_key,
                    ":digest": digest,
                    ":direction": direction.as_str(),
                    ":actor_id": actor,
                    ":payee_id": payee,
                    ":amount_minor": amount.minor(),
                    ":currency": amount.currency().as_str(),
                    ":provider": ctx.provider,
                    ":nonce_hash": nonce_hash,
                    ":qr_token_hash": String::new(),
                    ":expires_at": expires_at,
                    ":now": now,
                },
            )?;
            let row = load_intent(&tx, &id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok(row)
        })
        .await
    }

    /// 推进供应商侧状态（网络调用在事务外）。
    async fn advance_provider(&self, row: &IntentRow) -> Result<PaymentIntent> {
        if row.intent.provider_ref.is_some() || row.intent.status != IntentStatus::Created {
            return Ok(row.intent.clone());
        }
        let request = ProviderIntentRequest {
            idempotency_key: format!("intent:{}", row.intent.id),
            amount: row.intent.amount,
            payee: row.intent.payee_id.clone(),
            metadata_ref: row.intent.id.clone(),
        };
        match self.ports.provider.create_intent(&request) {
            Ok(created) => {
                let now = self.now();
                let intent_id = row.intent.id.clone();
                let provider_ref = created.provider_ref.clone();
                if created.status == ProviderPaymentStatus::Succeeded {
                    let ctx = self.sqlite_ctx();
                    self.with_sqlite(move |conn| {
                        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                        apply_success(&tx, &ctx, &intent_id, &provider_ref, now)?;
                        tx.commit()?;
                        Ok::<_, CommerceError>(())
                    })
                    .await?;
                } else {
                    self.with_sqlite(move |conn| {
                        conn.execute(
                            "UPDATE commerce_payment_intents
                             SET status = 'pending', provider_ref = ?1, updated_at = ?2,
                                 version = version + 1
                             WHERE id = ?3 AND status = 'created'",
                            params![provider_ref, now, intent_id],
                        )?;
                        Ok::<_, CommerceError>(())
                    })
                    .await?;
                }
                self.payment_intent(&row.intent.actor_id, &row.intent.id)
                    .await
            }
            Err(error) => {
                if error == crate::ProviderError::Rejected {
                    let now = self.now();
                    let intent_id = row.intent.id.clone();
                    self.with_sqlite(move |conn| {
                        conn.execute(
                            "UPDATE commerce_payment_intents
                             SET status = 'failed', updated_at = ?1, version = version + 1
                             WHERE id = ?2 AND status = 'created'",
                            params![now, intent_id],
                        )?;
                        Ok::<_, CommerceError>(())
                    })
                    .await?;
                }
                Err(map_provider(error))
            }
        }
    }

    /// 读取支付意图（下单方或收款方可见）。
    ///
    /// # Errors
    /// 不存在或无权查看。
    pub async fn payment_intent(&self, viewer: &str, intent_id: &str) -> Result<PaymentIntent> {
        store::validate_id("viewer", viewer)?;
        store::validate_id("intent", intent_id)?;
        if let Some(pg) = &self.pg {
            return pg.pay_intent(self, viewer, intent_id).await;
        }
        let viewer = viewer.to_string();
        let intent_id = intent_id.to_string();
        self.with_sqlite(move |conn| {
            let row = load_intent(conn, &intent_id)?.ok_or(CommerceError::NotFound)?;
            if row.intent.actor_id != viewer && row.intent.payee_id != viewer {
                return Err(CommerceError::Forbidden);
            }
            Ok(row.intent)
        })
        .await
    }

    /// 付款（沙箱按钮或钱包确认）。金额与收款人已在意图里冻结。
    ///
    /// # Errors
    /// 过期、非法状态、供应商超时/拒绝。
    pub async fn pay_payment_intent(&self, payer: &str, intent_id: &str) -> Result<PaymentIntent> {
        store::validate_id("payer", payer)?;
        store::validate_id("intent", intent_id)?;
        let now = self.now();
        if let Some(pg) = &self.pg {
            return pg.pay_pay_intent(self, payer, intent_id).await;
        }
        let intent_id = intent_id.to_string();
        let intent_id_read = intent_id.clone();
        let row = self
            .with_sqlite(move |conn| {
                load_intent(conn, &intent_id_read)?.ok_or(CommerceError::NotFound)
            })
            .await?;
        // 只有意图创建方（Order 的买家 / Topup 的本人）能发起付款；收款方与
        // 陌生人都不得代付。旧实现仅挡 Order 下 `payee == payer`，未校验
        // `actor_id`，任意第三方都能对他人订单发起付款。
        if row.intent.payee_id == payer && row.intent.direction == IntentDirection::Order {
            return Err(CommerceError::Forbidden);
        }
        if payer != row.intent.actor_id {
            return Err(CommerceError::Forbidden);
        }
        if let Some(settled) = pay_status_gate(row.intent.status, &row.intent)? {
            return Ok(settled);
        }
        if now >= row.intent.expires_at {
            self.expire_intent(&intent_id).await?;
            return Err(CommerceError::Expired);
        }
        let provider_ref = match row.intent.provider_ref.clone() {
            Some(reference) => reference,
            None => {
                let updated = self.advance_provider(&row).await?;
                match updated.provider_ref.clone() {
                    Some(reference) => reference,
                    None => return Err(CommerceError::ProviderUnavailable),
                }
            }
        };
        let payment = self
            .ports
            .provider
            .pay(&provider_ref)
            .map_err(map_provider)?;
        if payment.amount != row.intent.amount {
            return Err(CommerceError::BadInput(
                "provider amount does not match the intent".into(),
            ));
        }
        let ctx = self.sqlite_ctx();
        let provider_ref = provider_ref.clone();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            match payment.status {
                ProviderPaymentStatus::Succeeded => {
                    apply_success(&tx, &ctx, &intent_id, &provider_ref, now)?;
                }
                ProviderPaymentStatus::Failed => {
                    mark_intent_failed_conn(&tx, &intent_id, now)?;
                }
                ProviderPaymentStatus::Pending => {}
            }
            let row = load_intent(&tx, &intent_id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok(row.intent)
        })
        .await
    }

    /// 扫码付款：票据绑定意图 ID、金额、币种、收款方与过期时间。
    ///
    /// # Errors
    /// 票据被篡改/过期、意图不可支付或供应商失败。
    pub async fn pay_with_ticket(&self, payer: &str, ticket: &str) -> Result<PaymentIntent> {
        if let Some(pg) = &self.pg {
            return pg.pay_with_ticket(self, payer, ticket).await;
        }
        let intent_id = self.verify_ticket(ticket).await?;
        self.pay_payment_intent(payer, &intent_id).await
    }

    /// 校验票据并返回意图 ID。
    ///
    /// # Errors
    /// 格式非法、签名不符、字段与意图不一致或已过期。
    pub async fn verify_ticket(&self, ticket: &str) -> Result<String> {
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
        if let Some(pg) = &self.pg {
            return pg.pay_verify_ticket(self, ticket).await;
        }
        let intent_id = intent_id.to_string();
        let intent_id_read = intent_id.clone();
        let row = self
            .with_sqlite(move |conn| {
                load_intent(conn, &intent_id_read)?.ok_or(CommerceError::NotFound)
            })
            .await?;
        let now = self.now();
        if expires != row.intent.expires_at
            || amount != row.intent.amount.minor()
            || currency != row.intent.amount.currency()
            || payee_hash != payee_tag(&row.intent.payee_id)
        {
            return Err(CommerceError::InvalidSignature);
        }
        let expected = ticket_signature(self, &row);
        if !store::constant_time_eq(&expected, signature) {
            return Err(CommerceError::InvalidSignature);
        }
        if now >= expires {
            return Err(CommerceError::Expired);
        }
        Ok(intent_id.to_string())
    }

    /// 当前票据字符串（同一个意图每次派生结果一致，不存明文）。
    fn ticket(&self, row: &IntentRow) -> Result<PaymentTicket> {
        Ok(PaymentTicket {
            intent_id: row.intent.id.clone(),
            token: format!(
                "v1.{}.{}.{}.{}.{}.{}",
                row.intent.id,
                row.intent.amount.minor(),
                row.intent.amount.currency(),
                payee_tag(&row.intent.payee_id),
                row.intent.expires_at,
                ticket_signature(self, row)
            ),
            expires_at: row.intent.expires_at,
        })
    }

    /// 过期未支付的意图标记为过期（不发供应商请求）。
    ///
    /// # Errors
    /// 存储失败。
    pub async fn expire_payment_intents(&self) -> Result<usize> {
        let now = self.now();
        if let Some(pg) = &self.pg {
            return pg.pay_expire_intents(now).await;
        }
        self.with_sqlite(move |conn| {
            let changed = conn.execute(
                "UPDATE commerce_payment_intents
                 SET status = 'expired', updated_at = ?1, version = version + 1
                 WHERE status IN ('created', 'pending') AND expires_at <= ?1",
                params![now],
            )?;
            Ok::<_, CommerceError>(changed)
        })
        .await
    }

    async fn expire_intent(&self, intent_id: &str) -> Result<()> {
        let now = self.now();
        let intent_id = intent_id.to_string();
        self.with_sqlite(move |conn| {
            conn.execute(
                "UPDATE commerce_payment_intents
                 SET status = 'expired', updated_at = ?1, version = version + 1
                 WHERE id = ?2 AND status IN ('created', 'pending')",
                params![now, intent_id],
            )?;
            Ok::<_, CommerceError>(())
        })
        .await
    }

    /// 用供应商查询解决"未知状态"（验收：超时不能本地写已支付）。
    ///
    /// 只有供应商证据能推进状态：
    /// * `Succeeded` → 走与回调同一套入账逻辑（分录业务键 `intent:{id}:success`
    ///   在账本层幂等，所以与稍后到达的回执并发也不会二次入账）；
    /// * `Failed` → 只从可支付态前进为失败；
    /// * `Pending` → 原样返回，本地一个字都不改；
    /// * 查询本身超时/不可达 → 返回错误，意图继续停在未知态等下一次；
    /// * 已是终态 → 直接回读，不再发起查询，也不允许终态倒退。
    ///
    /// 没有 `provider_ref` 的意图（创建时就超时）先做幂等创建：供应商侧的
    /// 键由意图 ID 派生，重复调用不会产生第二张单。
    ///
    /// # Errors
    /// 无权查看、参数非法、供应商失败或存储失败。
    pub async fn refresh_payment_intent(
        &self,
        viewer: &str,
        intent_id: &str,
    ) -> Result<PaymentIntent> {
        store::validate_id("viewer", viewer)?;
        store::validate_id("intent", intent_id)?;
        if let Some(pg) = &self.pg {
            return pg.pay_refresh_intent(self, viewer, intent_id).await;
        }
        let intent_id = intent_id.to_string();
        let intent_id_read = intent_id.clone();
        let row = self
            .with_sqlite(move |conn| {
                load_intent(conn, &intent_id_read)?.ok_or(CommerceError::NotFound)
            })
            .await?;
        if row.intent.actor_id != viewer && row.intent.payee_id != viewer {
            return Err(CommerceError::Forbidden);
        }
        if is_terminal_status(row.intent.status) {
            return Ok(row.intent);
        }
        let Some(provider_ref) = row.intent.provider_ref.clone() else {
            // 创建时就超时的单：先幂等补建，再按本地状态回读（鉴权已在上一步做过）。
            self.advance_provider(&row).await?;
            let intent_id = intent_id.clone();
            let updated = self
                .with_sqlite(move |conn| {
                    load_intent(conn, &intent_id)?.ok_or(CommerceError::NotFound)
                })
                .await?;
            return Ok(updated.intent);
        };
        let payment = self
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
                let now = self.now();
                let provider_ref = provider_ref.clone();
                let ctx = self.sqlite_ctx();
                self.with_sqlite(move |conn| {
                    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                    apply_success(&tx, &ctx, &intent_id, &provider_ref, now)?;
                    let updated = load_intent(&tx, &intent_id)?.ok_or(CommerceError::NotFound)?;
                    tx.commit()?;
                    Ok(updated.intent)
                })
                .await
            }
            ProviderPaymentStatus::Failed => {
                self.mark_intent_failed(&intent_id).await?;
                self.payment_intent(viewer, &intent_id).await
            }
        }
    }

    /// 供应商证据确认失败时前进为失败态：可支付态之外的状态一律不动。
    async fn mark_intent_failed(&self, intent_id: &str) -> Result<()> {
        let now = self.now();
        let intent_id = intent_id.to_string();
        self.with_sqlite(move |conn| mark_intent_failed_conn(conn, &intent_id, now))
            .await
    }
}

/// 供应商证据确认失败时，把可支付态（created/pending）前进为 failed；
/// 其它状态匹配 0 行、不做终态倒退。连接/事务边界由调用方持有，
/// 事务内的付款落库与事务外的刷新重试因此共用同一条守卫 SQL。
fn mark_intent_failed_conn(conn: &Connection, intent_id: &str, now: i64) -> Result<()> {
    conn.execute(
        "UPDATE commerce_payment_intents
         SET status = 'failed', updated_at = ?1, version = version + 1
         WHERE id = ?2 AND status IN ('created', 'pending')",
        params![now, intent_id],
    )?;
    Ok(())
}

/// 意图是否已经进入"不再由供应商证据推进"的终态。
///
/// 未知态自愈（查询与回调）只允许从 created/pending 前进；终态一律直接回读，
/// 否则一次迟到的回执就能把 refunded 改回 succeeded。
#[must_use]
fn is_terminal_status(status: IntentStatus) -> bool {
    matches!(
        status,
        IntentStatus::Succeeded
            | IntentStatus::Refunded
            | IntentStatus::PartiallyRefunded
            | IntentStatus::Failed
            | IntentStatus::Expired
    )
}

/// 付款入口的状态门：终态直接短路返回，失败拒绝，可付状态放行。
fn pay_status_gate(status: IntentStatus, current: &PaymentIntent) -> Result<Option<PaymentIntent>> {
    match status {
        IntentStatus::Expired => Err(CommerceError::Expired),
        IntentStatus::Succeeded | IntentStatus::Refunded | IntentStatus::PartiallyRefunded => {
            Ok(Some(current.clone()))
        }
        IntentStatus::Failed => Err(CommerceError::IllegalTransition("intent failed".into())),
        IntentStatus::Created | IntentStatus::Pending => Ok(None),
    }
}

fn payee_tag(payee: &str) -> String {
    store::digest_hex(&["payee", payee])[..16].to_string()
}

fn ticket_signature(commerce: &Commerce, row: &IntentRow) -> String {
    store::hmac_hex(
        commerce.config.qr_secret.as_slice(),
        &[
            "v1",
            &row.intent.id,
            &row.intent.amount.minor().to_string(),
            row.intent.amount.currency().as_str(),
            &payee_tag(&row.intent.payee_id),
            &row.intent.expires_at.to_string(),
            &row.nonce_hash,
        ],
    )
}
