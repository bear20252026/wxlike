//! G02-01 刷新令牌链：轮换 + 重放检测。
//!
//! 每次刷新**作废旧令牌、签发新令牌**，形成一条 `generation` 递增的链。旧令牌
//! 被再次使用通常只有两种解释：客户端重试竞态，或令牌已泄露。
//!
//! 这两者在**短窗口内无法区分**，而按重放一律吊销的代价是：服务端轮换成功、
//! 响应在回程丢了（移动网络切基站、超时、进程被杀）这种必然事件，会把用户的
//! 整条链废掉、强制重新登录。因此轮换带一个 `REFRESH_GRACE_MS` 宽限：
//!
//! * 旧令牌在 `used_at` 之后的宽限窗口内再次到达，且该行**尚未发放过宽限**：
//!   就地补发一枚新后继（新值、新过期时间），不吊销任何东西；
//! * 同一枚旧令牌只能用一次宽限（`grace_at` 标记）；第二次重试、或超出窗口，
//!   仍按重放处理，整条链作废。
//!
//! 这样"响应丢了"能自愈，"令牌真被盗"依然在窗口外被连根拔起。
//!
//! 库里只存 `sha256(token)`：备份/快照泄露不产生可用凭据。

use hmac::Mac as _;

pub use crate::refresh_grace::REFRESH_GRACE_MS;
use crate::refresh_grace::{mint_grace_successor_with, mint_successor_with, within_grace};
use crate::session::Features;
use crate::sqlport::{ColKind, SqlExec, SqlParam, SqlValue};
use crate::{digest, random_hex, Audience, IdError, Result, REFRESH_TTL_MS, TOKEN_BYTES};

/// 链上一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainRow {
    pub token_hash: String,
    pub sid: String,
    pub user_id: String,
    pub device_id: String,
    pub audience: Audience,
    pub generation: i64,
    pub created_at: i64,
    pub expires_at: i64,
    pub used_at: Option<i64>,
    pub revoked_at: Option<i64>,
    /// 宽限补发的标记：非空表示这枚旧令牌已经用过唯一一次宽限。
    pub grace_at: Option<i64>,
}

/// 轮换结果：新令牌 + 该链的归属信息（调用方据此重建访问令牌）。
#[derive(Clone, PartialEq, Eq)]
pub struct Rotated {
    pub sid: String,
    pub user_id: String,
    pub device_id: String,
    pub audience: Audience,
    pub generation: i64,
    pub refresh_token: String,
    pub expires_at: i64,
}

impl std::fmt::Debug for Rotated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rotated")
            .field("sid", &self.sid)
            .field("user_id", &self.user_id)
            .field("device_id", &self.device_id)
            .field("audience", &self.audience)
            .field("generation", &self.generation)
            .field("refresh_token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// 链上一行的**原文**读法（文本列先按字符串取，状态判定留到 [`decode`]）。
struct RawChain {
    token_hash: String,
    sid: String,
    user_id: String,
    device_id: String,
    audience: String,
    generation: i64,
    created_at: i64,
    expires_at: i64,
    used_at: Option<i64>,
    revoked_at: Option<i64>,
    grace_at: Option<i64>,
}

const RAW_KINDS: [ColKind; 11] = [
    ColKind::Text,
    ColKind::Text,
    ColKind::Text,
    ColKind::Text,
    ColKind::Text,
    ColKind::Int,
    ColKind::Int,
    ColKind::Int,
    ColKind::OptInt,
    ColKind::OptInt,
    ColKind::OptInt,
];

fn chain_text<I: Iterator<Item = SqlValue>>(it: &mut I) -> Result<String> {
    it.next()
        .ok_or(IdError::Corrupt("identity_refresh.row width"))?
        .into_text()
}

fn chain_int<I: Iterator<Item = SqlValue>>(it: &mut I) -> Result<i64> {
    it.next()
        .ok_or(IdError::Corrupt("identity_refresh.row width"))?
        .into_int()
}

fn chain_opt_int<I: Iterator<Item = SqlValue>>(it: &mut I) -> Result<Option<i64>> {
    it.next()
        .ok_or(IdError::Corrupt("identity_refresh.row width"))?
        .into_opt_int()
}

fn raw_values(values: Vec<SqlValue>) -> Result<RawChain> {
    let mut it = values.into_iter();
    let token_hash = chain_text(&mut it)?;
    let sid = chain_text(&mut it)?;
    let user_id = chain_text(&mut it)?;
    let device_id = chain_text(&mut it)?;
    let audience = chain_text(&mut it)?;
    let generation = chain_int(&mut it)?;
    let created_at = chain_int(&mut it)?;
    let expires_at = chain_int(&mut it)?;
    let used_at = chain_opt_int(&mut it)?;
    let revoked_at = chain_opt_int(&mut it)?;
    let grace_at = chain_opt_int(&mut it)?;
    Ok(RawChain {
        token_hash,
        sid,
        user_id,
        device_id,
        audience,
        generation,
        created_at,
        expires_at,
        used_at,
        revoked_at,
        grace_at,
    })
}

/// 原文 → 链上行。`audience` 读不懂**必须报错**：`rotate()` 用这里的 audience
/// 决定轮换后签发哪一面令牌，折成 `User` 会让一条本来属于管理面的刷新链在库里
/// 悄悄降级成用户面——用户面与管理面令牌分开（#103 要求 4）这件事就此失效，
/// 而且失效是静默的。与 `session::authenticate` 同口径，宁可失败。
fn decode(raw: RawChain) -> Result<ChainRow> {
    Ok(ChainRow {
        audience: Audience::parse(&raw.audience).ok_or(IdError::Corrupt("audience"))?,
        token_hash: raw.token_hash,
        sid: raw.sid,
        user_id: raw.user_id,
        device_id: raw.device_id,
        generation: raw.generation,
        created_at: raw.created_at,
        expires_at: raw.expires_at,
        used_at: raw.used_at,
        revoked_at: raw.revoked_at,
        grace_at: raw.grace_at,
    })
}

const SELECT_ROW: &str = "SELECT token_hash, sid, user_id, device_id, audience, generation, \
     created_at, expires_at, used_at, revoked_at, grace_at FROM identity_refresh";

/// 端口版 `issue`。
pub async fn issue_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    sid: &str,
    device_id: &str,
    audience: Audience,
    ttl_ms: i64,
    now: i64,
) -> Result<String> {
    // 上游 `GenSecret` 的 lifetime 规则（与 `session::open_with` 同一条）：
    // 0 = 没表态 → 用缺省 30 天；负数 = 已经死了 → 拒签。
    // 少了这条，`issue(.., -1, ..)` 会写出一行 `expires_at < created_at` 的链上记录，
    // 表面看是「用户拿到的令牌一用就过期」，实际是服务端签了一枚废令牌，
    // 排查方向完全错开。
    let ttl_ms = match ttl_ms {
        0 => REFRESH_TTL_MS,
        n if n < 0 => return Err(IdError::Expired),
        n => n,
    };
    let raw = random_hex(TOKEN_BYTES);
    exec.exec(
        "INSERT INTO identity_refresh(token_hash, sid, user_id, device_id, audience, \
         generation, created_at, expires_at, used_at, revoked_at) \
         VALUES(?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, NULL, NULL)",
        &[
            SqlParam::Text(digest(&raw)),
            SqlParam::Text(sid.to_string()),
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(device_id.to_string()),
            SqlParam::Text(audience.as_str().to_string()),
            SqlParam::Int(now),
            SqlParam::Int(now.saturating_add(ttl_ms)),
        ],
    )
    .await?;
    Ok(raw)
}

/// 端口版 `issue_default`。
pub async fn issue_default_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    sid: &str,
    device_id: &str,
    audience: Audience,
    now: i64,
) -> Result<String> {
    issue_with(exec, user_id, sid, device_id, audience, REFRESH_TTL_MS, now).await
}

/// 端口版 `find`。
pub async fn find_with<E: SqlExec + ?Sized>(exec: &E, raw: &str) -> Result<Option<ChainRow>> {
    let sql = format!("{SELECT_ROW} WHERE token_hash = ?1");
    exec.query(&sql, &[SqlParam::Text(digest(raw))], &RAW_KINDS)
        .await?
        .map(raw_values)
        .transpose()?
        .map(decode)
        .transpose()
}

/// 按摘要读行（并发输家重读同一行用）。
async fn find_by_hash_with<E: SqlExec + ?Sized>(
    exec: &E,
    token_hash: &str,
) -> Result<Option<ChainRow>> {
    let sql = format!("{SELECT_ROW} WHERE token_hash = ?1");
    exec.query(&sql, &[SqlParam::Text(token_hash.to_string())], &RAW_KINDS)
        .await?
        .map(raw_values)
        .transpose()?
        .map(decode)
        .transpose()
}

/// 轮换宽限窗口（毫秒）。
///
/// 轮换结果的二值形态：被拒绝也已“在事务内完成撤销”，提交后再转错误。
#[derive(Clone, Debug)]
pub enum RotateOutcome {
    Rotated(Rotated),
    Rejected(RotateReject),
}

/// 拒绝原因；带 `sid` 表示链已被就地撤销。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RotateReject {
    Unknown,
    Revoked,
    Replay { sid: String },
    Expired { sid: String },
    SessionGone { sid: String },
    TempAuth { sid: String },
}

impl RotateOutcome {
    pub fn into_result(self) -> Result<Rotated> {
        match self {
            Self::Rotated(rotated) => Ok(rotated),
            Self::Rejected(reason) => Err(reason.into()),
        }
    }
}

impl From<RotateReject> for IdError {
    fn from(reason: RotateReject) -> Self {
        match reason {
            RotateReject::Unknown => IdError::Unauthorized("unknown refresh token"),
            RotateReject::Revoked => IdError::Unauthorized("refresh token revoked"),
            RotateReject::Replay { .. } => IdError::Unauthorized("refresh token replay detected"),
            RotateReject::Expired { .. } => IdError::Expired,
            RotateReject::SessionGone { .. } => IdError::Unauthorized("session revoked"),
            RotateReject::TempAuth { .. } => {
                IdError::Unauthorized("temp auth cannot mint a session")
            }
        }
    }
}

/// 端口版 `rotate`：返回**可提交的结果**。
///
/// 重放 / 过期 / 临时认证 / 会话已撤销都已在事务内完成撤销，调用方应提交事务，
/// 再把 [`RotateOutcome::into_result`] 的错误交给上层；只有真正的存储错误才回滚。
pub async fn rotate_outcome_with<E: SqlExec + ?Sized>(
    exec: &E,
    raw: &str,
    now: i64,
) -> Result<RotateOutcome> {
    let Some(row) = find_with(exec, raw).await? else {
        return Ok(RotateOutcome::Rejected(RotateReject::Unknown));
    };
    if row.revoked_at.is_some() {
        return Ok(RotateOutcome::Rejected(RotateReject::Revoked));
    }
    if let Some(outcome) = replay_outcome(exec, &row, now).await? {
        return Ok(outcome);
    }
    if let Some(reason) = dead_chain_reason(exec, &row, now).await? {
        return revoke_and_reject(exec, &row.sid, reason, now).await;
    }
    finish_rotation(exec, &row, now).await
}

/// 旧令牌的收敛：宽限补发，或按重放吊销整链。
///
/// `used_at` 为空表示这枚令牌还没被用过，交给后续检查。
async fn replay_outcome<E: SqlExec + ?Sized>(
    exec: &E,
    row: &ChainRow,
    now: i64,
) -> Result<Option<RotateOutcome>> {
    let Some(used_at) = row.used_at else {
        return Ok(None);
    };
    // 宽限补发：服务端已轮换、响应没到客户端。窗口内且本行没发放过宽限时，
    // 就地再发一枚后继——客户端拿到的仍是可用令牌，链路不受伤。
    let in_window = row.expires_at > now && within_grace(used_at, now) && row.grace_at.is_none();
    if in_window {
        // P2-1：宽限补发不得绕过会话存活检查。登出/设备下线已删掉 access 行时，
        // 即便旧 refresh 仍在 120s 宽限窗口内也不能 mint 新后继；返回 None 交给
        // dead_chain_reason 走 SessionGone 吊销整链（登出优先于丢包宽限）。
        if !access_alive_with(exec, &row.sid, now).await? {
            return Ok(None);
        }
        if let Some(rotated) = mint_grace_successor_with(exec, row, now).await? {
            return Ok(Some(RotateOutcome::Rotated(rotated)));
        }
    }
    let rejected = revoke_and_reject(
        exec,
        &row.sid,
        RotateReject::Replay {
            sid: row.sid.clone(),
        },
        now,
    )
    .await?;
    Ok(Some(rejected))
}

/// 链已经不可用的原因：过期、访问会话消失、临时认证。
///
/// 三者都在返回前吊销整链；`None` 表示链仍可轮换。
async fn dead_chain_reason<E: SqlExec + ?Sized>(
    exec: &E,
    row: &ChainRow,
    now: i64,
) -> Result<Option<RotateReject>> {
    if row.expires_at <= now {
        return Ok(Some(RotateReject::Expired {
            sid: row.sid.clone(),
        }));
    }
    if !access_alive_with(exec, &row.sid, now).await? {
        return Ok(Some(RotateReject::SessionGone {
            sid: row.sid.clone(),
        }));
    }
    if is_temp_auth_with(exec, &row.sid).await? {
        return Ok(Some(RotateReject::TempAuth {
            sid: row.sid.clone(),
        }));
    }
    Ok(None)
}

/// 吊销整条链并给出拒绝结果（事务由调用方提交）。
async fn revoke_and_reject<E: SqlExec + ?Sized>(
    exec: &E,
    sid: &str,
    reason: RotateReject,
    now: i64,
) -> Result<RotateOutcome> {
    revoke_sid_with(exec, sid, now).await?;
    Ok(RotateOutcome::Rejected(reason))
}

/// 正常轮换的最后一跳：抢到 `used_at` 才能发后继，抢输按重放处理。
async fn finish_rotation<E: SqlExec + ?Sized>(
    exec: &E,
    row: &ChainRow,
    now: i64,
) -> Result<RotateOutcome> {
    if let Some(rotated) = mint_successor_with(exec, row, now).await? {
        return Ok(RotateOutcome::Rotated(rotated));
    }
    // 输给并发：重读这一行，对手刚消费掉就走宽限补发；直接吊销会把赢家的新令牌一起废掉。
    if let Some(fresh) = find_by_hash_with(exec, &row.token_hash).await? {
        if let Some(outcome) = replay_outcome(exec, &fresh, now).await? {
            return Ok(outcome);
        }
    }
    revoke_and_reject(
        exec,
        &row.sid,
        RotateReject::Replay {
            sid: row.sid.clone(),
        },
        now,
    )
    .await
}

/// `FeatureNoLogin`（`L`）：临时认证**不得**换出永久会话。
///
/// 命中时由调用方顺手作废整条链：一个带 `L` 的会话出现在刷新链上，
/// 只可能是有人拿错了令牌在试。
async fn is_temp_auth_with<E: SqlExec + ?Sized>(exec: &E, sid: &str) -> Result<bool> {
    let features = exec
        .query(
            "SELECT features FROM identity_session_meta WHERE sid = ?1",
            &[SqlParam::Text(sid.to_string())],
            &[ColKind::Text],
        )
        .await?;
    let Some(values) = features else {
        return Ok(false);
    };
    let raw = values
        .into_iter()
        .next()
        .ok_or(IdError::Corrupt("identity_session_meta.row width"))?
        .into_text()?;
    Ok(Features::parse(&raw)?.contains(Features::NO_LOGIN))
}

/// 访问会话已被删除（设备被移除 / 已登出）时，刷新令牌一并失效。
async fn access_alive_with<E: SqlExec + ?Sized>(exec: &E, sid: &str, now: i64) -> Result<bool> {
    let alive = exec
        .query(
            "SELECT expires_at FROM sessions WHERE sid = ?1",
            &[SqlParam::Text(sid.to_string())],
            &[ColKind::Int],
        )
        .await?;
    let expires_at = alive
        .map(|values| {
            values
                .into_iter()
                .next()
                .ok_or(IdError::Corrupt("sessions.row width"))?
                .into_int()
        })
        .transpose()?;
    Ok(matches!(expires_at, Some(at) if at > now))
}

/// 票据载荷（上游 `tokenLayout` 的等价字段集）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub user_id: String,
    pub sid: String,
    pub generation: i64,
    /// 到期时刻，**unix 秒**（上游同样用秒：`Expires uint32`）。
    pub expires_at: i64,
    pub level: crate::session::AuthLevel,
    pub features: crate::session::Features,
    pub serial: i64,
}

/// 密钥最短长度：SHA-256 的分组长度，与上游同一条下限。
pub const MIN_TICKET_KEY_BYTES: usize = 32;
/// 上游 `expire_in <= 0` 视为配置错误；这里同样要求正数秒。
pub const MIN_TICKET_LIFETIME_SECS: i64 = 1;

/// 签名器：一把密钥 + 当前序列号 + 缺省寿命（上游 config 的三件套）。
#[derive(Clone)]
pub struct TicketSigner {
    key: Vec<u8>,
    serial: i64,
    lifetime_secs: i64,
}

/// 签发一枚票据所需的全部字段。
pub struct TicketMintInput<'a> {
    pub user_id: &'a str,
    pub sid: &'a str,
    pub generation: i64,
    pub level: crate::session::AuthLevel,
    pub features: crate::session::Features,
    pub lifetime_secs: i64,
    pub now_secs: i64,
}

impl TicketSigner {
    /// `Init`：把上游两条启动期检查原样搬过来。
    pub fn new(key: &[u8], serial: i64, lifetime_secs: i64) -> Result<Self> {
        if key.len() < MIN_TICKET_KEY_BYTES {
            return Err(IdError::BadInput("ticket key missing or too short"));
        }
        if lifetime_secs < MIN_TICKET_LIFETIME_SECS {
            return Err(IdError::BadInput("ticket expiration value"));
        }
        Ok(Self {
            key: key.to_vec(),
            serial,
            lifetime_secs,
        })
    }

    pub fn serial(&self) -> i64 {
        self.serial
    }

    /// `GenSecret`：签一枚票据，返回 `(令牌, 到期秒)`。
    ///
    /// `lifetime_secs` 走上游同一条三态：`0` = 用配置缺省，负数 = `Expired`
    /// （拒签一枚生下来就死的令牌），正数 = 自定义寿命。
    pub fn mint(&self, input: &TicketMintInput<'_>) -> Result<(String, i64)> {
        let TicketMintInput {
            user_id,
            sid,
            generation,
            level,
            features,
            lifetime_secs,
            now_secs,
        } = *input;
        let lifetime = match lifetime_secs {
            0 => self.lifetime_secs,
            n if n < 0 => return Err(IdError::Expired),
            n => n,
        };
        let expires_at = now_secs.saturating_add(lifetime);
        let body = encode_body(
            user_id,
            sid,
            generation,
            expires_at,
            level,
            features,
            self.serial,
        );
        let mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&self.key)
            .map_err(|_| IdError::BadInput("ticket key"))?;
        let mut mac = mac;
        mac.update(&body);
        let tag = mac.finalize().into_bytes();
        let mut out = hex::encode(&body);
        out.push('.');
        out.push_str(&hex::encode(tag));
        Ok((out, expires_at))
    }

    /// `Authenticate`：**按上游的分支顺序**校验，且错误类别一一对应。
    ///
    /// 定长/十六进制的解析失败一律 `BadInput`（= 上游 `ErrMalformed`）；
    /// 签名与序列号一律 `Unauthorized`（= 上游 `ErrFailed`，同形）；
    /// 过期是 `Expired`（= 上游 `ErrExpired`），判定点前移 `EXPIRY_SKEW_SECS`。
    pub fn verify(&self, token: &str, now_secs: i64) -> Result<Ticket> {
        let (body_hex, tag_hex) = token
            .split_once('.')
            .ok_or(IdError::BadInput("malformed ticket"))?;
        // 上游的"令牌太短"这一条：签名段必须正好是 SHA-256 的长度。
        if tag_hex.len() != TAG_BYTES * 2 {
            return Err(IdError::BadInput("malformed ticket"));
        }
        let body = hex::decode(body_hex).map_err(|_| IdError::BadInput("malformed ticket"))?;
        let tag = hex::decode(tag_hex).map_err(|_| IdError::BadInput("malformed ticket"))?;
        let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(&self.key)
            .map_err(|_| IdError::BadInput("ticket key"))?;
        mac.update(&body);
        if mac.verify_slice(&tag).is_err() {
            return Err(IdError::Unauthorized("invalid ticket"));
        }
        let ticket = decode_body(&body)?;
        // 级别合法性（上游：`auth.Level(tl.AuthLevel) > auth.LevelRoot` → Malformed）。
        if !matches!(
            ticket.level,
            crate::session::AuthLevel::Auth
                | crate::session::AuthLevel::Root
                | crate::session::AuthLevel::Anon
        ) {
            return Err(IdError::BadInput("ticket auth level"));
        }
        if ticket.serial != self.serial {
            // 与签名不符**同一条消息**：见函数头。
            return Err(IdError::Unauthorized("invalid ticket"));
        }
        if ticket.expires_at <= now_secs.saturating_add(crate::session::EXPIRY_SKEW_SECS) {
            return Err(IdError::Expired);
        }
        Ok(ticket)
    }
}

/// 规范化编码：每个字段都带长度前缀，杜绝 `"a|b"` 与 `"a|b"` 拼接歧义。
fn encode_body(
    user_id: &str,
    sid: &str,
    generation: i64,
    expires_at: i64,
    level: crate::session::AuthLevel,
    features: crate::session::Features,
    serial: i64,
) -> Vec<u8> {
    let mut out = Vec::new();
    for field in [user_id, sid] {
        out.extend_from_slice(&(field.len() as u64).to_be_bytes());
        out.extend_from_slice(field.as_bytes());
    }
    for number in [generation, expires_at, serial] {
        out.extend_from_slice(&number.to_be_bytes());
    }
    out.extend_from_slice(&[level_code(level), features.bits() as u8]);
    out
}

fn decode_body(body: &[u8]) -> Result<Ticket> {
    // 长度前缀全部要先验证再切片：宁可报 Malformed，也不要 panic。
    let need = |offset: usize, take: usize| {
        offset
            .checked_add(take)
            .is_some_and(|end| end <= body.len())
    };
    let mut i = 0usize;
    let mut strings = Vec::with_capacity(2);
    for _ in 0..2 {
        if !need(i, 8) {
            return Err(IdError::BadInput("malformed ticket"));
        }
        let mut len = [0u8; 8];
        len.copy_from_slice(&body[i..i + 8]);
        let len = usize::try_from(u64::from_be_bytes(len))
            .map_err(|_| IdError::BadInput("malformed ticket"))?;
        i += 8;
        if !need(i, len) {
            return Err(IdError::BadInput("malformed ticket"));
        }
        strings.push(
            String::from_utf8(body[i..i + len].to_vec())
                .map_err(|_| IdError::BadInput("malformed ticket"))?,
        );
        i += len;
    }
    let mut numbers = Vec::with_capacity(3);
    for _ in 0..3 {
        if !need(i, 8) {
            return Err(IdError::BadInput("malformed ticket"));
        }
        let mut buf = [0u8; 8];
        buf.copy_from_slice(&body[i..i + 8]);
        numbers.push(i64::from_be_bytes(buf));
        i += 8;
    }
    if !need(i, 2) {
        return Err(IdError::BadInput("malformed ticket"));
    }
    let level = level_from_code(body[i]);
    let features = crate::session::Features::from_bits(body[i + 1] as u16);
    Ok(Ticket {
        user_id: strings.remove(0),
        sid: strings.remove(0),
        generation: numbers[0],
        expires_at: numbers[1],
        serial: numbers[2],
        level,
        features,
    })
}

/// 会话认证级别在 refresh ticket 二进制布局中的线上编码（与 `session::AuthLevel` 一一对应）。
const LEVEL_CODE_NONE: u8 = 0;
const LEVEL_CODE_ANON: u8 = 10;
const LEVEL_CODE_AUTH: u8 = 20;
const LEVEL_CODE_ROOT: u8 = 30;

fn level_code(level: crate::session::AuthLevel) -> u8 {
    match level {
        crate::session::AuthLevel::None => LEVEL_CODE_NONE,
        crate::session::AuthLevel::Anon => LEVEL_CODE_ANON,
        crate::session::AuthLevel::Auth => LEVEL_CODE_AUTH,
        crate::session::AuthLevel::Root => LEVEL_CODE_ROOT,
    }
}

fn level_from_code(code: u8) -> crate::session::AuthLevel {
    match code {
        LEVEL_CODE_ANON => crate::session::AuthLevel::Anon,
        LEVEL_CODE_AUTH => crate::session::AuthLevel::Auth,
        LEVEL_CODE_ROOT => crate::session::AuthLevel::Root,
        // 上游用 `LevelNone` 承载"没认证"，未知字节在这里同样落到它，
        // 由 `verify` 的级别白名单当场拒掉——不在解码阶段猜。
        _ => crate::session::AuthLevel::None,
    }
}

/// SHA-256 摘要长度：上游 `tokenLayout` 末尾那 32 字节签名段的等价物。
const TAG_BYTES: usize = 32;

/// 端口版 `revoke_sid`。
pub async fn revoke_sid_with<E: SqlExec + ?Sized>(exec: &E, sid: &str, now: i64) -> Result<usize> {
    exec.exec(
        "UPDATE identity_refresh SET revoked_at = ?2 WHERE sid = ?1 AND revoked_at IS NULL",
        &[SqlParam::Text(sid.to_string()), SqlParam::Int(now)],
    )
    .await
}

/// 端口版 `revoke_device`。
pub async fn revoke_device_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    device_id: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        "UPDATE identity_refresh SET revoked_at = ?3 \
         WHERE user_id = ?1 AND device_id = ?2 AND revoked_at IS NULL",
        &[
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(device_id.to_string()),
            SqlParam::Int(now),
        ],
    )
    .await
}

/// 端口版 `revoke_user`。
pub async fn revoke_user_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        "UPDATE identity_refresh SET revoked_at = ?2 WHERE user_id = ?1 AND revoked_at IS NULL",
        &[SqlParam::Text(user_id.to_string()), SqlParam::Int(now)],
    )
    .await
}

/// 端口版 `chain_of`。
pub async fn chain_of_with<E: SqlExec + ?Sized>(exec: &E, sid: &str) -> Result<Vec<ChainRow>> {
    let sql = format!("{SELECT_ROW} WHERE sid = ?1 ORDER BY generation ASC");
    exec.query_many(&sql, &[SqlParam::Text(sid.to_string())], &RAW_KINDS)
        .await?
        .into_iter()
        .map(raw_values)
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .map(decode)
        .collect()
}

#[cfg(test)]
mod tests;
