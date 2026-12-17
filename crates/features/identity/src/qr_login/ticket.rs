//! 扫码票据与状态机：QrState/Ticket/PollState、建票、行解码与加载。

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrState {
    Pending,
    Scanned,
    Approved,
    Rejected,
    Consumed,
    Expired,
}

impl QrState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Scanned => "scanned",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Consumed => "consumed",
            Self::Expired => "expired",
        }
    }

    /// 原文 → 状态。**绝不能把读不懂的值折成 `Pending`**。
    ///
    /// `refresh()` 用"是否属于 Consumed/Rejected/Expired"判定这条挑战是否已终结。
    /// 一旦损坏的状态被当成 `Pending`，一条**已经被用户拒绝**、或者**已经兑换过**
    /// 的挑战就能被"换码"刷成一条全新的 pending challenge，继承同一份设备绑定与
    /// PKCE，从而获得第二次批准、第二次登录的机会。用户说"不"的那一次必须算数，
    /// 所以这里宁可报损坏。
    pub(super) fn parse(raw: &str) -> Result<Self> {
        match raw {
            "pending" => Ok(Self::Pending),
            "scanned" => Ok(Self::Scanned),
            "approved" => Ok(Self::Approved),
            "rejected" => Ok(Self::Rejected),
            "consumed" => Ok(Self::Consumed),
            "expired" => Ok(Self::Expired),
            _ => Err(IdError::Corrupt("identity_qr.state")),
        }
    }
}

/// 桌面拿到的二维码内容。`secret` 进二维码，`expires_at` 决定什么时候换码。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    pub id: String,
    pub secret: String,
    pub expires_at: i64,
    pub poll_interval_ms: i64,
}

impl Ticket {
    /// 建票 / 刷新换码共用的唯一构造点：统一填充轮询间隔，避免两处结构体字面量逐行复制。
    pub(super) fn from_parts(id: String, secret: String, expires_at: i64) -> Self {
        Self {
            id,
            secret,
            expires_at,
            poll_interval_ms: POLL_INTERVAL_MS,
        }
    }

    /// 统一二维码串（`wxlike://login?qr_id=...&secret=...`）。
    ///
    /// 桌面端**不再自行拼接** scheme/参数，避免各端拼出不一致的内容；
    /// 等价于 [`login_qr_content`]。
    pub fn qr_content(&self) -> String {
        login_qr_content(&self.id, &self.secret)
    }
}

/// `/api/qr/login` create/refresh 响应里 `qr_content` 的**唯一**构造点。
///
/// 契约：`wxlike://login?qr_id=<id>&secret=<one-time-secret>`。
///
/// 安全口径：
/// * `secret` 是一次性扫码凭据，只在票据**签发**（create / refresh 产生新票）时
///   随响应返回一次；poll / scan / approve / exchange 响应绝不回传 secret；
/// * 本函数是纯字符串拼装，**不写日志、不落盘**；调用方不得把返回值或
///   `secret` 字段打进 tracing / 审计 / 错误消息；
/// * `qr_id`/`secret` 均为 [`random_hex`] 产出的 ASCII hex，URL 安全，无需转义。
pub fn login_qr_content(qr_id: &str, secret: &str) -> String {
    format!("wxlike://login?qr_id={qr_id}&secret={secret}")
}

/// 手机扫码后看到的线索：让用户确认"这确实是我面前这台电脑"。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanView {
    pub challenge_id: String,
    pub platform: String,
    pub label: String,
    pub ip_hint: String,
}

/// 桌面轮询结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollState {
    Pending,
    Scanned,
    Approved,
    Rejected,
    Expired,
}

impl PollState {
    pub(super) fn of(state: QrState) -> Self {
        match state {
            QrState::Pending => Self::Pending,
            QrState::Scanned => Self::Scanned,
            QrState::Approved => Self::Approved,
            QrState::Rejected => Self::Rejected,
            QrState::Consumed | QrState::Expired => Self::Expired,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct QrRow {
    pub(super) id: String,
    pub(super) state: QrState,
    pub(super) pkce_hash: String,
    pub(super) device_id: String,
    pub(super) platform: String,
    pub(super) label: String,
    pub(super) ip_hint: String,
    pub(super) expires_at: i64,
    pub(super) scanned_by: String,
}

/// 一行的**原文**读法：`state` 先按字符串取，判定留到 [`decode`]（行闭包里只能
/// 返回 `rusqlite::Result`，在那里折默认值太顺手，坏数据就此假装成功）。
pub(super) struct RawQr {
    id: String,
    state: String,
    pkce_hash: String,
    device_id: String,
    platform: String,
    label: String,
    ip_hint: String,
    expires_at: i64,
    scanned_by: String,
}

pub(super) fn decode(raw: RawQr) -> Result<QrRow> {
    Ok(QrRow {
        state: QrState::parse(&raw.state)?,
        id: raw.id,
        pkce_hash: raw.pkce_hash,
        device_id: raw.device_id,
        platform: raw.platform,
        label: raw.label,
        ip_hint: raw.ip_hint,
        expires_at: raw.expires_at,
        scanned_by: raw.scanned_by,
    })
}

pub(super) fn take_text<I: Iterator<Item = QrValue>>(it: &mut I) -> Result<String> {
    it.next()
        .ok_or(IdError::Corrupt("identity_qr.row width"))?
        .into_text()
}

pub(super) fn take_int<I: Iterator<Item = QrValue>>(it: &mut I) -> Result<i64> {
    it.next()
        .ok_or(IdError::Corrupt("identity_qr.row width"))?
        .into_int()
}

pub(super) fn raw_from_values(values: Vec<QrValue>) -> Result<RawQr> {
    let mut it = values.into_iter();
    let id = take_text(&mut it)?;
    let state = take_text(&mut it)?;
    let pkce_hash = take_text(&mut it)?;
    let device_id = take_text(&mut it)?;
    let platform = take_text(&mut it)?;
    let label = take_text(&mut it)?;
    let ip_hint = take_text(&mut it)?;
    let expires_at = take_int(&mut it)?;
    let scanned_by = take_text(&mut it)?;
    Ok(RawQr {
        id,
        state,
        pkce_hash,
        device_id,
        platform,
        label,
        ip_hint,
        expires_at,
        scanned_by,
    })
}

pub(super) fn load_with<E: QrExec + ?Sized>(exec: &E, id: &str, now: i64) -> Result<QrRow> {
    let sql = format!("SELECT {QR_COLS} FROM identity_qr WHERE id = ?1");
    let raw = exec
        .query(&sql, &[QrParam::Text(id.to_string())], &QR_KINDS)?
        .map(raw_from_values)
        .transpose()?
        .ok_or(IdError::NotFound("challenge"))?;
    let row = decode(raw)?;
    if row.expires_at <= now
        && matches!(
            row.state,
            QrState::Pending | QrState::Scanned | QrState::Approved
        )
    {
        exec.exec(
            "UPDATE identity_qr SET state = 'expired' WHERE id = ?1 AND state IN ('pending','scanned','approved')",
            &[QrParam::Text(id.to_string())],
        )?;
        return Err(IdError::Expired);
    }
    Ok(row)
}

/// 端口版 `create`：同一份 SQL，后端由调用方适配。TTL 用缺省 [`QR_TTL_MS`]。
pub fn create_with<E: QrExec + ?Sized>(exec: &E, now: i64) -> Result<Ticket> {
    create_with_ttl(exec, now, QR_TTL_MS)
}

/// 端口版 `create`，显式 TTL（毫秒）；`ttl_ms <= 0` 时回退缺省 120s。
///
/// 建票只写 `secret_hash`（手机扫码凭据）与 pending 状态；PKCE verifier 由桌面端
/// 生成并在 `bind_with` 提交，设备信息也在 bind 时落库——建票阶段不伪造设备。
pub fn create_with_ttl<E: QrExec + ?Sized>(exec: &E, now: i64, ttl_ms: i64) -> Result<Ticket> {
    let ttl = if ttl_ms > 0 { ttl_ms } else { QR_TTL_MS };
    let id = random_hex(CHALLENGE_ID_BYTES);
    let secret = random_hex(CHALLENGE_BYTES);
    let expires_at = now.saturating_add(ttl);
    exec.exec(
        "INSERT INTO identity_qr(id, secret_hash, state, created_at, expires_at) VALUES(?1, ?2, 'pending', ?3, ?4)",
        &[
            QrParam::Text(id.clone()),
            QrParam::Text(digest(&secret)),
            QrParam::Int(now),
            QrParam::Int(expires_at),
        ],
    )?;
    Ok(Ticket::from_parts(id, secret, expires_at))
}
