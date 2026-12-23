//! PG 域实现（#684 3B-1d）：绑卡（cards）与会员卡/券/票证（entitlements）。
//!
//! 与 SQLite 实现（`crate::cards` / `crate::entitlements`）逐句等价：
//! * 卡密哈希（HMAC/旧版 SHA-256 读侧重放）、脱敏视图、状态机与授权幂等
//!   判定顺序保持一致；
//! * 权益发放/核销的幂等摘要、规则版本、一次性令牌 CAS 与 outbox 事件
//!   都在同一个 `sqlx::Transaction` 内提交；
//! * 本域不写 `wxlike-ledger` 分录（无资金腿），因此不调用 `pg_tx`。
//!
//! 所有 commerce_* 表名/列名对齐 G06/0001 + M031（`schema/proposals/G06/`）。

use sqlx::PgConnection;
use sqlx::Row;

use crate::cards::{BoundCard, CardInput, CardStatus};
use crate::entitlements::{
    build, ensure_redeemable, entitlement_issue_digest, validity_days, Barcode, Entitlement,
    EntitlementKind, EntitlementRule, EntitlementStatus, RawEntitlement, Redemption,
    RedemptionToken,
};
use crate::error::{CommerceError, Result};
use crate::ports::Entropy;
use crate::store;
use serde_json::Value;

use super::PgBackend;

/// 绑卡 PG 入口的上下文参数。
pub(crate) struct CardIssueCtx<'a> {
    pub owner: &'a str,
    pub now: i64,
    pub digest: &'a str,
    pub legacy_digest: &'a str,
    pub scoped_key: &'a str,
    pub token: &'a str,
    pub last4: &'a str,
    pub provider: &'a str,
    pub entropy: &'a dyn Entropy,
}

/// 发放权益 PG 入口的上下文参数。
pub(crate) struct EntitlementIssueCtx<'a> {
    pub issuer: &'a str,
    pub owner: Option<&'a str>,
    pub kind: EntitlementKind,
    pub payload_json: &'a str,
    pub business_key: &'a str,
    pub now: i64,
    pub digest: &'a str,
    pub entropy: &'a dyn Entropy,
}

impl PgBackend {
    // -----------------------------------------------------------------------
    // cards
    // -----------------------------------------------------------------------

    /// 绑定银行卡（对应 `Commerce::bind_card`）。
    ///
    /// 摘要、令牌、last4 与随机 id 的生成顺序与 SQLite 一致：token 在事务外
    /// 生成，卡 id 仅在真正插入时于事务内生成；幂等重放不消耗 id。
    pub(crate) fn card_issue(
        &self,
        input: &CardInput<'_>,
        ctx: CardIssueCtx<'_>,
    ) -> Result<BoundCard> {
        let CardIssueCtx {
            owner,
            now,
            digest,
            legacy_digest,
            scoped_key,
            token,
            last4,
            provider,
            entropy,
        } = ctx;
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let card = match pg_load_card_by_key(&mut tx, scoped_key).await? {
                None => {
                    let id = store::new_id(entropy);
                    sqlx::query(
                        "INSERT INTO commerce_cards
                            (id, business_key, owner_id, provider, provider_token, brand, last4,
                             exp_month, exp_year, status, request_digest, created_at, updated_at)
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'active', $10, $11, $11)",
                    )
                    .bind(&id)
                    .bind(scoped_key)
                    .bind(owner)
                    .bind(provider)
                    .bind(token)
                    .bind(input.brand)
                    .bind(last4)
                    .bind(input.exp_month as i32)
                    .bind(input.exp_year as i32)
                    .bind(digest)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                    pg_load_card_by_id(&mut tx, &id)
                        .await?
                        .ok_or(CommerceError::NotFound)?
                }
                Some((stored_digest, card)) => {
                    if stored_digest == digest || stored_digest == legacy_digest {
                        // 新 HMAC 同参，或旧版无盐摘要（含 CVV）命中：幂等返回既有卡，
                        // 不重写摘要、不新建行。
                        card
                    } else {
                        return Err(CommerceError::IdempotencyConflict);
                    }
                }
            };
            tx.commit().await?;
            Ok(card)
        })
    }

    /// 当前用户名下的有效卡（对应 `Commerce::list_cards`）。
    pub(crate) fn card_list(&self, owner: &str) -> Result<Vec<BoundCard>> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let rows = sqlx::query(
                "SELECT id, owner_id, brand, last4, exp_month, exp_year, status, created_at
                 FROM commerce_cards WHERE owner_id = $1 AND status = 'active'
                 ORDER BY created_at DESC, id DESC",
            )
            .bind(owner)
            .fetch_all(&mut *conn)
            .await?;
            let mut cards = Vec::with_capacity(rows.len());
            for row in &rows {
                let status: String = row.get(6);
                cards.push(BoundCard {
                    id: row.get(0),
                    owner_id: row.get(1),
                    brand: row.get(2),
                    last4: row.get(3),
                    exp_month: row.get::<i32, _>(4) as u32,
                    exp_year: row.get::<i32, _>(5) as u32,
                    status: crate::cards::parse_status(&status)?,
                    created_at: row.get(7),
                });
            }
            Ok(cards)
        })
    }

    /// 解绑；重复解绑幂等（对应 `Commerce::unbind_card`）。
    pub(crate) fn card_unbind(&self, owner: &str, card_id: &str, now: i64) -> Result<()> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let owner_of: Option<String> =
                sqlx::query("SELECT owner_id FROM commerce_cards WHERE id = $1")
                    .bind(card_id)
                    .fetch_optional(&mut *tx)
                    .await?
                    .map(|row| row.get(0));
            match owner_of {
                Some(stored) if stored == owner => {}
                Some(_) => return Err(CommerceError::Forbidden),
                None => return Err(CommerceError::NotFound),
            }
            sqlx::query(
                "UPDATE commerce_cards SET status = 'unbound', updated_at = $1
                 WHERE id = $2 AND status = 'active'",
            )
            .bind(now)
            .bind(card_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(())
        })
    }

    // -----------------------------------------------------------------------
    // entitlements
    // -----------------------------------------------------------------------

    /// 发布一版规则（对应 `Commerce::publish_entitlement_rule`）。
    pub(crate) fn entitlement_rule_publish(
        &self,
        issuer: &str,
        kind: EntitlementKind,
        rule: &Value,
        now: i64,
    ) -> Result<EntitlementRule> {
        let rule_json = rule.to_string();
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let version: i64 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(version), 0) + 1 FROM commerce_entitlement_rules
                 WHERE issuer_id = $1 AND kind = $2",
            )
            .bind(issuer)
            .bind(kind.as_str())
            .fetch_one(&mut *tx)
            .await?;
            let digest =
                store::digest_hex(&[issuer, kind.as_str(), &version.to_string(), &rule_json]);
            sqlx::query(
                "INSERT INTO commerce_entitlement_rules
                    (issuer_id, kind, version, rule_json, digest, created_at)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(issuer)
            .bind(kind.as_str())
            .bind(version)
            .bind(&rule_json)
            .bind(&digest)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(EntitlementRule {
                issuer_id: issuer.to_string(),
                kind,
                version,
                rule: rule.clone(),
                digest,
                created_at: now,
            })
        })
    }

    /// 发放权益（对应 `Commerce::issue_entitlement`）。
    pub(crate) fn entitlement_issue(&self, ctx: EntitlementIssueCtx<'_>) -> Result<Entitlement> {
        let EntitlementIssueCtx {
            issuer,
            owner,
            kind,
            payload_json,
            business_key,
            now,
            digest,
            entropy,
        } = ctx;
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            if let Some(existing) = store::replay(
                pg_load_entitlement_by_key(&mut tx, business_key).await?,
                digest,
            )? {
                return Ok(existing);
            }
            let (rule_version, rule) = pg_latest_rule(&mut tx, issuer, kind).await?;
            let valid_to = now + validity_days(&rule)? * 24 * 60 * 60 * 1000;
            let id = store::new_id(entropy);
            sqlx::query(
                "INSERT INTO commerce_entitlements
                    (id, business_key, issuer_id, owner_id, kind, rule_issuer, rule_kind,
                     rule_version, status, valid_from, valid_to, payload_json, issued_at)
                 VALUES ($1, $2, $3, $4, $5, $3, $5, $6, 'active', $7, $8, $9, $7)",
            )
            .bind(&id)
            .bind(business_key)
            .bind(issuer)
            .bind(owner)
            .bind(kind.as_str())
            .bind(rule_version)
            .bind(now)
            .bind(valid_to)
            .bind(payload_json)
            .execute(&mut *tx)
            .await?;
            pg_emit(
                &mut tx,
                entropy,
                "entitlement.issued",
                &id,
                &serde_json::json!({
                    "entitlement_id": id,
                    "kind": kind.as_str(),
                    "issuer_id": issuer,
                }),
                now,
            )
            .await?;
            let entitlement = pg_load_entitlement(&mut tx, &id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(entitlement)
        })
    }

    /// 认领未分配属主的权益（对应 `Commerce::claim_entitlement`）。
    pub(crate) fn entitlement_claim(
        &self,
        owner: &str,
        entitlement_id: &str,
        now: i64,
    ) -> Result<Entitlement> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let entitlement = pg_load_entitlement(&mut tx, entitlement_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if let Some(existing) = entitlement.owner_id.as_deref() {
                if existing == owner {
                    return Ok(entitlement);
                }
                return Err(CommerceError::Forbidden);
            }
            if now > entitlement.valid_to {
                return Err(CommerceError::Expired);
            }
            let changed = sqlx::query(
                "UPDATE commerce_entitlements SET owner_id = $1
                 WHERE id = $2 AND owner_id IS NULL",
            )
            .bind(owner)
            .bind(entitlement_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            let updated = pg_load_entitlement(&mut tx, entitlement_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if changed != 1 {
                // READ COMMITTED 下并发认领的落败方 UPDATE 影响 0 行：
                // 只有确认最终属主就是当前调用者才允许幂等成功，否则不得泄露权益。
                return match updated.owner_id.as_deref() {
                    Some(existing) if existing == owner => {
                        tx.commit().await?;
                        Ok(updated)
                    }
                    Some(_) => Err(CommerceError::Forbidden),
                    None => Err(CommerceError::Conflict(
                        "entitlement claim lost a concurrent race".to_string(),
                    )),
                };
            }
            tx.commit().await?;
            Ok(updated)
        })
    }

    /// 读取权益（属主或发行方可见，对应 `Commerce::entitlement`）。
    pub(crate) fn entitlement_get(
        &self,
        viewer: &str,
        entitlement_id: &str,
    ) -> Result<Entitlement> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let entitlement = pg_load_entitlement(&mut conn, entitlement_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            let owner = entitlement.owner_id.as_deref();
            if owner != Some(viewer) && entitlement.issuer_id != viewer {
                return Err(CommerceError::Forbidden);
            }
            Ok(entitlement)
        })
    }

    /// 申请一次性核销令牌（对应 `Commerce::request_redemption_token`）。
    pub(crate) fn redemption_token_request(
        &self,
        owner: &str,
        entitlement_id: &str,
        token: &str,
        token_hash: &str,
        expires_at: i64,
        now: i64,
    ) -> Result<RedemptionToken> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let entitlement = pg_load_entitlement(&mut tx, entitlement_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if entitlement.owner_id.as_deref() != Some(owner) {
                return Err(CommerceError::Forbidden);
            }
            if entitlement.status != EntitlementStatus::Active {
                return Err(CommerceError::Conflict(
                    "entitlement already redeemed".into(),
                ));
            }
            if now < entitlement.valid_from || now > entitlement.valid_to {
                return Err(CommerceError::Expired);
            }
            let business_key = format!("token:{token_hash}");
            sqlx::query(
                "INSERT INTO commerce_redemption_tokens
                    (token_hash, entitlement_id, business_key, expires_at, created_at)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(token_hash)
            .bind(entitlement_id)
            .bind(&business_key)
            .bind(expires_at)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(RedemptionToken {
                token: token.to_string(),
                expires_at,
            })
        })
    }

    /// 在线核销（对应 `Commerce::redeem_entitlement`）。
    pub(crate) fn redemption_redeem(
        &self,
        actor: &str,
        token_hash: &str,
        business_key: &str,
        now: i64,
        entropy: &dyn Entropy,
    ) -> Result<Redemption> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            if let Some(done) =
                pg_replay_redemption(&mut tx, business_key, token_hash, actor).await?
            {
                return Ok(done);
            }
            let entitlement_id = pg_load_unused_token(&mut tx, token_hash, now).await?;
            let entitlement = pg_load_entitlement(&mut tx, &entitlement_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            ensure_redeemable(&entitlement, actor, now)?;
            let id = store::new_id(entropy);
            sqlx::query(
                "INSERT INTO commerce_redemptions
                    (id, business_key, entitlement_id, actor_id, token_hash, redeemed_at)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(&id)
            .bind(business_key)
            .bind(&entitlement_id)
            .bind(actor)
            .bind(token_hash)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            pg_mark_token_used(&mut tx, token_hash, now).await?;
            pg_mark_redeemed(&mut tx, entropy, &entitlement_id, now, &id).await?;
            tx.commit().await?;
            Ok(Redemption {
                id,
                entitlement_id,
                actor_id: actor.to_string(),
                redeemed_at: now,
            })
        })
    }

    /// 离线核销未实现（对应 `Commerce::redeem_offline`）：永远返回明确错误。
    pub(crate) fn redeem_offline(&self, _actor: &str, _token: &str) -> Result<Redemption> {
        Err(CommerceError::BadInput(
            "offline redemption is not supported; connect to the server".into(),
        ))
    }

    /// 票证条码（对应 `Commerce::ticket_barcode`）。
    pub(crate) fn ticket_barcode(
        &self,
        viewer: &str,
        entitlement_id: &str,
        confirmation_secret: &[u8],
    ) -> Result<Barcode> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let entitlement = pg_load_entitlement(&mut conn, entitlement_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            let owner = entitlement.owner_id.as_deref();
            if owner != Some(viewer) && entitlement.issuer_id != viewer {
                return Err(CommerceError::Forbidden);
            }
            if entitlement.kind != EntitlementKind::Ticket {
                return Err(CommerceError::BadInput(
                    "barcode is only available for tickets".into(),
                ));
            }
            let signature = store::hmac_hex(confirmation_secret, &["barcode", &entitlement.id]);
            Ok(Barcode {
                format: "wxlike.ticket.v1".to_string(),
                value: format!("wx1.{}.{}", entitlement.id, &signature[..16]),
            })
        })
    }
}

// ---------------------------------------------------------------------------
// cards 行映射与查询
// ---------------------------------------------------------------------------

/// 读取卡（含 request_digest）；状态字符串损坏按存储错误处理，与 SQLite
/// `scan_card` 返回 `rusqlite::Error` 的分类一致。
async fn pg_load_card_by_key(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Option<(String, BoundCard)>> {
    let row = sqlx::query(
        "SELECT id, owner_id, brand, last4, exp_month, exp_year, status, created_at,
                request_digest
         FROM commerce_cards WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(pg_scan_card).transpose()
}

async fn pg_load_card_by_id(conn: &mut PgConnection, id: &str) -> Result<Option<BoundCard>> {
    let row = sqlx::query(
        "SELECT id, owner_id, brand, last4, exp_month, exp_year, status, created_at,
                request_digest
         FROM commerce_cards WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|row| pg_scan_card(row).map(|(_, card)| card))
        .transpose()
}

fn pg_scan_card(row: sqlx::postgres::PgRow) -> Result<(String, BoundCard)> {
    let status: String = row.get(6);
    let card_status = match status.as_str() {
        "active" => CardStatus::Active,
        "unbound" => CardStatus::Unbound,
        _ => {
            return Err(CommerceError::PgStorage(sqlx::Error::Decode(Box::new(
                std::io::Error::new(std::io::ErrorKind::InvalidData, "stored card status"),
            ))));
        }
    };
    Ok((
        row.get(8),
        BoundCard {
            id: row.get(0),
            owner_id: row.get(1),
            brand: row.get(2),
            last4: row.get(3),
            exp_month: row.get::<i32, _>(4) as u32,
            exp_year: row.get::<i32, _>(5) as u32,
            status: card_status,
            created_at: row.get(7),
        },
    ))
}

// ---------------------------------------------------------------------------
// entitlements 行映射与查询
// ---------------------------------------------------------------------------

async fn pg_load_entitlement(conn: &mut PgConnection, id: &str) -> Result<Option<Entitlement>> {
    let row = sqlx::query(
        "SELECT id, issuer_id, owner_id, kind, rule_version, status, valid_from, valid_to,
                payload_json, issued_at, redeemed_at
         FROM commerce_entitlements WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(pg_scan_entitlement).transpose()
}

async fn pg_load_entitlement_by_key(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Option<(String, Entitlement)>> {
    let row = sqlx::query(
        "SELECT id, issuer_id, owner_id, kind, rule_version, status, valid_from, valid_to,
                payload_json, issued_at, redeemed_at
         FROM commerce_entitlements WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let raw = pg_scan_raw_entitlement(row)?;
    // 摘要用库里原始 payload_json 文本重算，与 SQLite `load_by_key` 一致，
    // 不经过 serde 重新序列化。
    let digest = entitlement_issue_digest(
        &raw.issuer_id,
        raw.owner_id.as_deref(),
        &raw.kind,
        &raw.payload_json,
    );
    let entitlement = build(raw)?;
    Ok(Some((digest, entitlement)))
}

fn pg_scan_entitlement(row: sqlx::postgres::PgRow) -> Result<Entitlement> {
    build(pg_scan_raw_entitlement(row)?)
}

fn pg_scan_raw_entitlement(row: sqlx::postgres::PgRow) -> Result<RawEntitlement> {
    Ok(RawEntitlement {
        id: row.get(0),
        issuer_id: row.get(1),
        owner_id: row.get(2),
        kind: row.get(3),
        rule_version: row.get(4),
        status: row.get(5),
        valid_from: row.get(6),
        valid_to: row.get(7),
        payload_json: row.get(8),
        issued_at: row.get(9),
        redeemed_at: row.get(10),
    })
}

/// 取该 (issuer, kind) 的最新已发布规则；没有规则就拒绝发放。
async fn pg_latest_rule(
    conn: &mut PgConnection,
    issuer: &str,
    kind: EntitlementKind,
) -> Result<(i64, Value)> {
    let row = sqlx::query(
        "SELECT version, rule_json FROM commerce_entitlement_rules
         WHERE issuer_id = $1 AND kind = $2 ORDER BY version DESC LIMIT 1",
    )
    .bind(issuer)
    .bind(kind.as_str())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| CommerceError::BadInput("no published rule for this entitlement kind".into()))?;
    let version: i64 = row.get(0);
    let rule_json: String = row.get(1);
    let rule: Value = serde_json::from_str(&rule_json)
        .map_err(|_| CommerceError::BadInput("stored rule is not JSON".into()))?;
    Ok((version, rule))
}

/// 同业务键重试：同令牌同人返回第一次结果，否则视为冲突。
async fn pg_replay_redemption(
    conn: &mut PgConnection,
    business_key: &str,
    token_hash: &str,
    actor: &str,
) -> Result<Option<Redemption>> {
    let existing = sqlx::query(
        "SELECT id, entitlement_id, actor_id, redeemed_at FROM commerce_redemptions
         WHERE business_key = $1",
    )
    .bind(business_key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = existing else {
        return Ok(None);
    };
    let id: String = row.get(0);
    let entitlement_id: String = row.get(1);
    let actor_id: String = row.get(2);
    let redeemed_at: i64 = row.get(3);
    let stored_hash: String =
        sqlx::query("SELECT token_hash FROM commerce_redemptions WHERE id = $1")
            .bind(&id)
            .fetch_one(&mut *conn)
            .await?
            .get(0);
    if stored_hash != token_hash || actor_id != actor {
        return Err(CommerceError::IdempotencyConflict);
    }
    Ok(Some(Redemption {
        id,
        entitlement_id,
        actor_id,
        redeemed_at,
    }))
}

/// 令牌必须存在、未使用且未过期；返回对应权益 ID。
async fn pg_load_unused_token(
    conn: &mut PgConnection,
    token_hash: &str,
    now: i64,
) -> Result<String> {
    let record = sqlx::query(
        "SELECT entitlement_id, expires_at, used_at FROM commerce_redemption_tokens
         WHERE token_hash = $1",
    )
    .bind(token_hash)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = record else {
        return Err(CommerceError::NotFound);
    };
    let entitlement_id: String = row.get(0);
    let expires_at: i64 = row.get(1);
    let used_at: Option<i64> = row.get(2);
    if used_at.is_some() {
        return Err(CommerceError::Conflict("token already used".into()));
    }
    if now >= expires_at {
        return Err(CommerceError::Expired);
    }
    Ok(entitlement_id)
}

/// 一次性标记令牌已用；并发下抢不到就拒绝。
async fn pg_mark_token_used(conn: &mut PgConnection, token_hash: &str, now: i64) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE commerce_redemption_tokens SET used_at = $1
         WHERE token_hash = $2 AND used_at IS NULL",
    )
    .bind(now)
    .bind(token_hash)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(CommerceError::Conflict("token already used".into()));
    }
    Ok(())
}

/// 权益转 redeemed 并发核销事件（与 SQLite `mark_redeemed` 同 SQL、同事件）。
async fn pg_mark_redeemed(
    conn: &mut PgConnection,
    entropy: &dyn Entropy,
    entitlement_id: &str,
    now: i64,
    redemption_id: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE commerce_entitlements
         SET status = 'redeemed', redeemed_at = $1
         WHERE id = $2 AND status = 'active'",
    )
    .bind(now)
    .bind(entitlement_id)
    .execute(&mut *conn)
    .await?;
    pg_emit(
        conn,
        entropy,
        "entitlement.redeemed",
        entitlement_id,
        &serde_json::json!({
            "entitlement_id": entitlement_id,
            "redemption_id": redemption_id,
        }),
        now,
    )
    .await?;
    Ok(())
}

/// 写 outbox 事件（对应 SQLite `store::emit`；event_id 由调用方熵源生成）。
async fn pg_emit(
    conn: &mut PgConnection,
    entropy: &dyn Entropy,
    event_type: &str,
    aggregate_id: &str,
    payload: &Value,
    now: i64,
) -> Result<()> {
    let event_id = store::new_id(entropy);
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
    Ok(())
}
