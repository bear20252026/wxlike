//! 绑卡。只保存供应商令牌与掩码，任何路径都不落 PAN/CVV。
//!
//! 请求摘要：新写入使用服务端密钥 HMAC-SHA256 且字段不含 CVV；历史无盐
//! SHA-256（含 CVV）摘要仅在幂等重放时只读兼容——旧行无法在无 CVV 的情况下
//! 重算新摘要，因此不做存储迁移，也绝不重写历史摘要。

use rusqlite::{named_params, params, Connection, OptionalExtension, TransactionBehavior};

use crate::error::{CommerceError, Result};
use crate::store;
use crate::Commerce;

/// 卡品牌文本上限。
const BRAND_MAX_LEN: usize = 32;
/// PAN 长度区间（12-19 位数字）。
const PAN_LEN_MIN: usize = 12;
const PAN_LEN_MAX: usize = 19;
/// 有效期月份区间。
const MONTH_MIN: u32 = 1;
const MONTH_MAX: u32 = 12;
/// 有效期年份区间。
const YEAR_MIN: u32 = 2000;
const YEAR_MAX: u32 = 2100;
/// 供应商令牌的随机长度（hex 字符数）。
const TOKEN_HEX_LEN: usize = 18;

/// 卡状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardStatus {
    Active,
    Unbound,
}

impl CardStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Unbound => "unbound",
        }
    }
}

/// 已绑定的卡（掩码视图）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundCard {
    pub id: String,
    pub owner_id: String,
    pub brand: String,
    pub last4: String,
    pub exp_month: u32,
    pub exp_year: u32,
    pub status: CardStatus,
    pub created_at: i64,
}

/// 绑卡输入。只在本函数生命周期内存在，不落库。
pub struct CardInput<'a> {
    pub pan: &'a str,
    pub cvv: &'a str,
    pub brand: &'a str,
    pub exp_month: u32,
    pub exp_year: u32,
}

impl Commerce {
    /// 绑定银行卡。
    ///
    /// # Errors
    /// 卡号/CVV/有效期非法、已过期、幂等键冲突或存储失败。
    pub async fn bind_card(
        &self,
        owner: &str,
        input: &CardInput<'_>,
        business_key: &str,
    ) -> Result<BoundCard> {
        store::validate_id("owner", owner)?;
        store::validate_key(business_key)?;
        let now = self.now();
        validate_card_input(input, now)?;
        // 旧版无盐 SHA-256（含 CVV）仅用于读侧重放兼容，不用于新写入。
        let legacy_digest = legacy_card_request_digest(owner, input);
        let scoped_key = format!("card:{business_key}");
        let token = format!("tok_{}", store::random_hex(self.entropy(), TOKEN_HEX_LEN));
        let last4 = input.pan[input.pan.len() - 4..].to_string();
        if let Some(pg) = &self.pg {
            // 新摘要：服务端密钥 HMAC-SHA256，字段不含 CVV（CVV 永不落库、不参与摘要）。
            let digest = card_request_digest(self.config.webhook_secret.as_slice(), owner, input);
            return pg
                .card_issue(
                    input,
                    crate::pg::CardIssueCtx {
                        owner,
                        now,
                        digest: &digest,
                        legacy_digest: &legacy_digest,
                        scoped_key: &scoped_key,
                        token: &token,
                        last4: &last4,
                        provider: self.provider_name(),
                        entropy: self.entropy(),
                    },
                )
                .await;
        }
        let owner = owner.to_string();
        let pan = input.pan.to_string();
        let cvv = input.cvv.to_string();
        let brand = input.brand.to_string();
        let exp_month = input.exp_month;
        let exp_year = input.exp_year;
        let secret = self.config.webhook_secret.clone();
        let provider = self.provider_name();
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let card_input = CardInput {
                pan: &pan,
                cvv: &cvv,
                brand: &brand,
                exp_month,
                exp_year,
            };
            // 新摘要：服务端密钥 HMAC-SHA256，字段不含 CVV。
            let digest = card_request_digest(secret.as_slice(), &owner, &card_input);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let card = match load_by_key(&tx, &scoped_key)? {
                None => {
                    let id = store::new_id(ctx.entropy());
                    tx.execute(
                        "INSERT INTO commerce_cards
                            (id, business_key, owner_id, provider, provider_token, brand, last4,
                             exp_month, exp_year, status, request_digest, created_at, updated_at)
                         VALUES(:id, :business_key, :owner_id, :provider, :provider_token, :brand,
                                :last4, :exp_month, :exp_year, 'active', :digest, :now, :now)",
                        named_params! {
                            ":id": id,
                            ":business_key": scoped_key,
                            ":owner_id": owner,
                            ":provider": provider,
                            ":provider_token": token,
                            ":brand": brand,
                            ":last4": last4,
                            ":exp_month": i64::from(exp_month),
                            ":exp_year": i64::from(exp_year),
                            ":digest": digest,
                            ":now": now,
                        },
                    )?;
                    load_by_id(&tx, &id)?.ok_or(CommerceError::NotFound)?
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
            tx.commit()?;
            Ok(card)
        })
        .await
    }

    /// 当前用户名下的有效卡。
    ///
    /// # Errors
    /// 参数非法或存储失败。
    pub async fn list_cards(&self, owner: &str) -> Result<Vec<BoundCard>> {
        store::validate_id("owner", owner)?;
        if let Some(pg) = &self.pg {
            return pg.card_list(owner).await;
        }
        let owner = owner.to_string();
        self.with_sqlite(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT id, owner_id, brand, last4, exp_month, exp_year, status, created_at
                 FROM commerce_cards WHERE owner_id = ?1 AND status = 'active'
                 ORDER BY created_at DESC, id DESC",
            )?;
            let rows = stmt.query_map(params![owner], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                ))
            })?;
            let mut cards = Vec::new();
            for row in rows {
                let (id, owner_id, brand, last4, month, year, status, created_at) = row?;
                cards.push(BoundCard {
                    id,
                    owner_id,
                    brand,
                    last4,
                    exp_month: month as u32,
                    exp_year: year as u32,
                    status: parse_status(&status)?,
                    created_at,
                });
            }
            Ok(cards)
        })
        .await
    }

    /// 解绑；重复解绑幂等。
    ///
    /// # Errors
    /// 卡不存在或不属于调用方。
    pub async fn unbind_card(&self, owner: &str, card_id: &str) -> Result<()> {
        store::validate_id("owner", owner)?;
        store::validate_id("card", card_id)?;
        if let Some(pg) = &self.pg {
            return pg.card_unbind(owner, card_id, self.now()).await;
        }
        let owner = owner.to_string();
        let card_id = card_id.to_string();
        let now = self.now();
        self.with_sqlite(move |conn| {
            let owner_of: Option<String> = conn
                .query_row(
                    "SELECT owner_id FROM commerce_cards WHERE id = ?1",
                    params![&card_id],
                    |r| r.get(0),
                )
                .optional()?;
            match owner_of {
                Some(stored) if stored == owner => {}
                Some(_) => return Err(CommerceError::Forbidden),
                None => return Err(CommerceError::NotFound),
            }
            conn.execute(
                "UPDATE commerce_cards SET status = 'unbound', updated_at = ?1
                 WHERE id = ?2 AND status = 'active'",
                params![now, &card_id],
            )?;
            Ok(())
        })
        .await
    }
}

/// 新版绑卡请求摘要：服务端密钥 HMAC-SHA256，字段不含 CVV。
/// CVV 只在本次请求内存中参与校验，绝不落库、也不进入摘要。
fn card_request_digest(secret: &[u8], owner: &str, input: &CardInput<'_>) -> String {
    store::hmac_hex(
        secret,
        &[
            "card-request-digest-v1",
            owner,
            input.brand,
            input.pan,
            &input.exp_month.to_string(),
            &input.exp_year.to_string(),
        ],
    )
}

/// 旧版摘要（无盐 SHA-256，含 CVV）。仅用于读侧重放兼容：历史行的
/// `request_digest` 由它生成，新写入不再使用；无 CVV 无法重算旧摘要，
/// 因此不做存储迁移。
fn legacy_card_request_digest(owner: &str, input: &CardInput<'_>) -> String {
    store::digest_hex(&[
        owner,
        input.brand,
        input.pan,
        input.cvv,
        &input.exp_month.to_string(),
        &input.exp_year.to_string(),
    ])
}

fn validate_card_input(input: &CardInput<'_>, now: i64) -> Result<()> {
    validate_brand(input.brand)?;
    if !valid_pan(input.pan) {
        return Err(CommerceError::BadInput("card number is invalid".into()));
    }
    if !(input.cvv.len() == 3 || input.cvv.len() == 4)
        || !input.cvv.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(CommerceError::BadInput("cvv is invalid".into()));
    }
    if !(MONTH_MIN..=MONTH_MAX).contains(&input.exp_month)
        || !valid_expiry(input.exp_month, input.exp_year, now)
    {
        return Err(CommerceError::BadInput(
            "card expiry is invalid or already past".into(),
        ));
    }
    Ok(())
}

fn validate_brand(brand: &str) -> Result<()> {
    if brand.is_empty() || brand.len() > BRAND_MAX_LEN || brand.chars().any(char::is_control) {
        return Err(CommerceError::BadInput("card brand is invalid".into()));
    }
    Ok(())
}

fn valid_pan(pan: &str) -> bool {
    if !(PAN_LEN_MIN..=PAN_LEN_MAX).contains(&pan.len()) || !pan.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for byte in pan.bytes().rev() {
        let mut digit = u32::from(byte - b'0');
        if double {
            digit *= 2;
            if digit > 9 {
                digit -= 9;
            }
        }
        sum += digit;
        double = !double;
    }
    sum.is_multiple_of(10)
}

fn valid_expiry(month: u32, year: u32, now_ms: i64) -> bool {
    if !(YEAR_MIN..=YEAR_MAX).contains(&year) {
        return false;
    }
    let (now_year, now_month) = civil_from_ms(now_ms);
    year > now_year || (year == now_year && month >= now_month)
}

/// 毫秒时间戳 → (UTC 年, 月)，足够用于卡有效期判断。
fn civil_from_ms(ms: i64) -> (u32, u32) {
    let days = ms.div_euclid(86_400_000);
    let (year, month, _day) = civil_from_days(days);
    (year as u32, month)
}

/// Howard Hinnant 的 civil_from_days。常量取自算法原文。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    const EPOCH_SHIFT: i64 = 719_468;
    const ERA_DAYS: i64 = 146_097;
    const FOUR_YEARS_DAYS: u64 = 1_460;
    const CENTURY_DAYS: u64 = 36_524;
    const ERA_YEAR_DAYS: u64 = 146_096;
    const YEAR_DAYS: u64 = 365;
    const FIVE_MONTH_DAYS: u64 = 153;
    let z = days + EPOCH_SHIFT;
    let era = if z >= 0 { z } else { z - ERA_DAYS } / ERA_DAYS;
    let doe = (z - era * ERA_DAYS) as u64;
    let yoe = (doe - doe / FOUR_YEARS_DAYS + doe / CENTURY_DAYS - doe / ERA_YEAR_DAYS) / YEAR_DAYS;
    let y = yoe as i64 + era * 400;
    let doy = doe - (YEAR_DAYS * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / FIVE_MONTH_DAYS;
    let d = doy - (FIVE_MONTH_DAYS * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

pub(crate) fn parse_status(raw: &str) -> Result<CardStatus> {
    match raw {
        "active" => Ok(CardStatus::Active),
        "unbound" => Ok(CardStatus::Unbound),
        _ => Err(CommerceError::BadInput("stored card status".into())),
    }
}

fn load_by_key(conn: &Connection, key: &str) -> Result<Option<(String, BoundCard)>> {
    let raw = conn
        .query_row(
            "SELECT id, owner_id, brand, last4, exp_month, exp_year, status, created_at,
                    request_digest
             FROM commerce_cards WHERE business_key = ?1",
            params![key],
            scan_card,
        )
        .optional()?;
    raw.map(|(digest, card)| Ok((digest, card))).transpose()
}

fn load_by_id(conn: &Connection, id: &str) -> Result<Option<BoundCard>> {
    let raw = conn
        .query_row(
            "SELECT id, owner_id, brand, last4, exp_month, exp_year, status, created_at,
                    request_digest
             FROM commerce_cards WHERE id = ?1",
            params![id],
            scan_card,
        )
        .optional()?;
    raw.map(|(_, card)| Ok(card)).transpose()
}

fn scan_card(r: &rusqlite::Row<'_>) -> rusqlite::Result<(String, BoundCard)> {
    let status: String = r.get(6)?;
    Ok((
        r.get(8)?,
        BoundCard {
            id: r.get(0)?,
            owner_id: r.get(1)?,
            brand: r.get(2)?,
            last4: r.get(3)?,
            exp_month: r.get::<_, i64>(4)? as u32,
            exp_year: r.get::<_, i64>(5)? as u32,
            status: match status.as_str() {
                "active" => CardStatus::Active,
                "unbound" => CardStatus::Unbound,
                _ => {
                    return Err(rusqlite::Error::IntegralValueOutOfRange(6, 0));
                }
            },
            created_at: r.get(7)?,
        },
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::error::CommerceError;
    use crate::infrastructure::sandbox::SandboxProvider;
    use crate::testkit::{FixedEntropy, ManualClock, StaticMembership};
    use crate::{Commerce, CommerceConfig, Ports};

    fn commerce() -> Commerce {
        let ports = Ports::new(
            Arc::new(SandboxProvider::new()),
            Arc::new(StaticMembership::new()),
        )
        .with_clock_entropy(
            Arc::new(ManualClock::new(1_700_000_000_000)),
            Arc::new(FixedEntropy::default()),
        );
        Commerce::in_memory(CommerceConfig::sandbox(b"secret".to_vec()), ports).expect("commerce")
    }

    #[tokio::test]
    async fn raw_row_never_contains_pan_or_cvv() {
        let commerce = commerce();
        let pan = "4242424242424242";
        let cvv = "737";
        commerce
            .bind_card(
                "alice",
                &super::CardInput {
                    pan,
                    cvv,
                    brand: "visa",
                    exp_month: 12,
                    exp_year: 2030,
                },
                "card-raw",
            )
            .await
            .expect("bind");

        let (digest, token, last4) = commerce
            .with_sqlite(move |conn| {
                let mut stmt = conn
                    .prepare("SELECT * FROM commerce_cards WHERE owner_id = 'alice'")
                    .expect("prepare");
                let column_count = stmt.column_count();
                let mut rows = stmt.query([]).expect("query");
                let row = rows.next().expect("row").expect("some");
                for index in 0..column_count {
                    let raw = row.get_ref(index).expect("column");
                    let value = match raw {
                        rusqlite::types::ValueRef::Null => String::new(),
                        rusqlite::types::ValueRef::Integer(number) => number.to_string(),
                        rusqlite::types::ValueRef::Real(number) => number.to_string(),
                        rusqlite::types::ValueRef::Text(bytes) => {
                            String::from_utf8_lossy(bytes).into_owned()
                        }
                        rusqlite::types::ValueRef::Blob(bytes) => {
                            String::from_utf8_lossy(bytes).into_owned()
                        }
                    };
                    assert!(!value.contains(pan), "column {index} leaked the PAN");
                    assert_ne!(value, cvv, "column {index} stored the CVV verbatim");
                }
                // 3 位 CVV 可能偶然出现在 64 位十六进制摘要里，所以只校验摘要形态。
                let digest: String = row.get(10).expect("digest");
                let token: String = row.get(4).expect("token");
                let last4: String = row.get(6).expect("last4");
                Ok::<_, CommerceError>((digest, token, last4))
            })
            .await
            .expect("inspect raw row");
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(token.starts_with("tok_"));
        assert_eq!(last4, "4242");
    }

    #[tokio::test]
    async fn legacy_unsalted_digest_is_accepted_only_for_read_replay() {
        let commerce = commerce();
        let pan = "4242424242424242";
        let input = super::CardInput {
            pan,
            cvv: "737",
            brand: "visa",
            exp_month: 12,
            exp_year: 2030,
        };
        let card = commerce
            .bind_card("alice", &input, "card-legacy")
            .await
            .expect("bind");

        // 把新 HMAC 摘要改写成旧版无盐 SHA-256（含 CVV），模拟历史行。
        let legacy = super::legacy_card_request_digest("alice", &input);
        let card_id = card.id.clone();
        commerce
            .with_sqlite(move |conn| {
                conn.execute(
                    "UPDATE commerce_cards SET request_digest = ?1 WHERE id = ?2",
                    rusqlite::params![legacy, card_id],
                )?;
                Ok::<_, CommerceError>(())
            })
            .await
            .expect("rewrite digest");

        // 同参重放命中旧摘要：返回同一卡，不重写、不新建。
        let replayed = commerce
            .bind_card("alice", &input, "card-legacy")
            .await
            .expect("legacy replay");
        assert_eq!(replayed.id, card.id);
        let count: i64 = commerce
            .with_sqlite(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM commerce_cards WHERE owner_id = 'alice'",
                    [],
                    |r| r.get(0),
                )?;
                Ok::<_, CommerceError>(count)
            })
            .await
            .expect("count");
        assert_eq!(count, 1, "legacy replay must not insert a duplicate row");

        // 同键但 CVV 不同：旧摘要含 CVV，重算不匹配 → 幂等冲突，不静默新建。
        let mut different_cvv = input;
        different_cvv.cvv = "999";
        assert!(matches!(
            commerce
                .bind_card("alice", &different_cvv, "card-legacy")
                .await,
            Err(CommerceError::IdempotencyConflict)
        ));
    }
}
