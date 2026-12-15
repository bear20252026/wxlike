//! G02-07 桌面扫码登录。
//!
//! # 状态机（每一步都能单独失败，且失败是封闭的）
//!
//! ```text
//! pending --scan--> scanned --approve--> approved --exchange--> consumed
//!    |                 |                    |
//!    +--reject/expire--+--------------------+--> rejected / expired
//! ```
//!
//! # 为什么抄不走会话
//!
//! * 二维码里只有**公开 challenge**，没有 session token；
//! * 待登录设备先交 `pkce_challenge = sha256(verifier)`，`verifier` 只在桌面内存里；
//!   轮询与兑换都要出示 `verifier`——**拍到二维码的第三方拿不到它**；
//! * `scanned` 只是"手机看了一眼"，必须用户**明确批准**才到 `approved`；
//! * 兑换用条件 UPDATE 抢占：两台桌面同时兑换只有一台成功；
//! * 刷新二维码会作废旧 challenge，旧码重放直接失败。
//!
//! # 与设备信任的边界
//!
//! 扫码登录**只**建立一条可撤销的设备会话，不改变任何 E2EE 密钥的信任状态
//! （那是 G02-03 的 `verify`）。"这台电脑登录成功了"不等于"它历史密钥可信"。

pub use crate::sqlport::{
    ColKind as QrKind, SqlExec as QrExec, SqlParam as QrParam, SqlValue as QrValue, SqliteExec,
};

use crate::{digest, random_hex, Audience, IdError, Result};

/// 二维码有效期：2 分钟。
pub const QR_TTL_MS: i64 = 2 * 60 * 1000;
/// 轮询建议间隔：2 秒。
pub const POLL_INTERVAL_MS: i64 = 2 * 1000;
/// challenge 随机字节数。
pub const CHALLENGE_BYTES: usize = 24;
/// challenge 行 id 的随机字节数。
pub const CHALLENGE_ID_BYTES: usize = 12;
/// PKCE verifier 长度区间（RFC 7636 §4.1）。
pub const VERIFIER_MIN: usize = 43;
pub const VERIFIER_MAX: usize = 128;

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
    fn parse(raw: &str) -> Result<Self> {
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
    fn of(state: QrState) -> Self {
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
struct QrRow {
    id: String,
    state: QrState,
    pkce_hash: String,
    device_id: String,
    platform: String,
    label: String,
    ip_hint: String,
    expires_at: i64,
    scanned_by: String,
}

const QR_COLS: &str = "id, state, pkce_hash, device_id, platform, label, ip_hint, expires_at, \
     scanned_by";

/// 一行的**原文**读法：`state` 先按字符串取，判定留到 [`decode`]（行闭包里只能
/// 返回 `rusqlite::Result`，在那里折默认值太顺手，坏数据就此假装成功）。
struct RawQr {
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

fn decode(raw: RawQr) -> Result<QrRow> {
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

fn take_text<I: Iterator<Item = QrValue>>(it: &mut I) -> Result<String> {
    it.next()
        .ok_or(IdError::Corrupt("identity_qr.row width"))?
        .into_text()
}

fn take_int<I: Iterator<Item = QrValue>>(it: &mut I) -> Result<i64> {
    it.next()
        .ok_or(IdError::Corrupt("identity_qr.row width"))?
        .into_int()
}

fn raw_from_values(values: Vec<QrValue>) -> Result<RawQr> {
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

const QR_KINDS: [QrKind; 9] = [
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Int,
    QrKind::Text,
];

fn load_with<E: QrExec + ?Sized>(exec: &E, id: &str, now: i64) -> Result<QrRow> {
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

fn check_verifier(verifier: &str) -> Result<()> {
    let n = verifier.len();
    let ok = (VERIFIER_MIN..=VERIFIER_MAX).contains(&n)
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'));
    if ok {
        Ok(())
    } else {
        Err(IdError::BadInput("pkce verifier"))
    }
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
    Ok(Ticket {
        id,
        secret,
        expires_at,
        poll_interval_ms: POLL_INTERVAL_MS,
    })
}

/// 绑定扫码票据所需的全部字段（`secret` 仅公开版 `bind_with_secret_with` 使用）。
pub struct QrBindInput<'a> {
    pub id: &'a str,
    pub secret: &'a str,
    pub verifier: &'a str,
    pub device_id: &'a str,
    pub platform: &'a str,
    pub label: &'a str,
    pub ip_hint: &'a str,
    pub now: i64,
}

/// 端口版 `bind`。
pub fn bind_with<E: QrExec + ?Sized>(exec: &E, input: &QrBindInput<'_>) -> Result<()> {
    let QrBindInput {
        id,
        verifier,
        device_id,
        platform,
        label,
        ip_hint,
        now,
        ..
    } = *input;
    check_verifier(verifier)?;
    let row = load_with(exec, id, now)?;
    if row.state != QrState::Pending {
        return Err(IdError::Conflict("challenge already used"));
    }
    if !crate::device::PLATFORMS.contains(&platform) {
        return Err(IdError::BadInput("platform"));
    }
    let label = crate::check_label(label, "label")?;
    let n = exec.exec(
        "UPDATE identity_qr SET pkce_hash = ?2, device_id = ?3, platform = ?4, label = ?5, ip_hint = ?6 WHERE id = ?1 AND state = 'pending' AND pkce_hash = ''",
        &[
            QrParam::Text(id.to_string()),
            QrParam::Text(digest(verifier)),
            QrParam::Text(device_id.to_string()),
            QrParam::Text(platform.to_string()),
            QrParam::Text(label),
            QrParam::Text(ip_hint.to_string()),
        ],
    )?;
    if n != 1 {
        return Err(IdError::Conflict("challenge already bound"));
    }
    Ok(())
}

/// 公开 bind（发起端桌面尚未登录）的封闭错误分类；server 逐字映射到冻结 HTTP 码。
#[derive(Debug)]
pub enum QrBindError {
    /// qr_id 不存在 → 404 `QR_NOT_FOUND`。
    NotFound,
    /// 票据已过期 → 410 `QR_EXPIRED`。
    Expired,
    /// 票据已被兑换（`consumed_at` 非空或 `state='consumed'`）→ 409 `QR_ALREADY_CONSUMED`。
    AlreadyConsumed,
    /// 一次性扫码 secret 不匹配 → 401 `QR_SECRET_INVALID`。
    BadSecret,
    /// PKCE verifier 形状非法，或与已绑定 `pkce_hash` 不匹配 → 401 `QR_VERIFIER_INVALID`。
    BadVerifier,
    /// 票据已被不同 verifier 绑定，或当前状态不可首次绑定 → 409 `QR_BIND_CONFLICT`。
    AlreadyBound,
    /// platform/label 形状非法 → 400 `BAD_INPUT`。
    BadInput(&'static str),
    /// 存储/数据完整性错误 → 500（不折成任何客户端状态）。
    Storage(IdError),
}

impl From<IdError> for QrBindError {
    fn from(e: IdError) -> Self {
        Self::Storage(e)
    }
}

/// bind 结果：`newly_bound=false` 表示同一 verifier 重复 bind 的幂等成功。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QrBindOutcome {
    pub newly_bound: bool,
}

/// 公开版 bind：发起端桌面尚未登录，凭建票时返回的一次性 `secret` + 本地 PKCE
/// `verifier` 证明持有该票，**不要求平台 Bearer**。
///
/// 真实约束（不能变成"无凭据改票"）：
/// * `secret` 必须与 `identity_qr.secret_hash` 定长匹配；
/// * 票据未过期、未被消费；
/// * 首次绑定仅允许 `pending` 且 `pkce_hash=''`，条件 UPDATE 抢占；
/// * 重复 bind：同一 `verifier` 幂等返回 `newly_bound=false`；不同 verifier →
///   [`QrBindError::AlreadyBound`]（409），不覆盖既有绑定。
///
/// 旧的 [`bind_with`]（不校验 secret，供域内状态机/测试使用）保持不变；HTTP 公开面走本函数。
pub fn bind_with_secret_with<E: QrExec + ?Sized>(
    exec: &E,
    input: &QrBindInput<'_>,
) -> std::result::Result<QrBindOutcome, QrBindError> {
    let QrBindInput {
        id,
        secret,
        verifier,
        device_id,
        platform,
        label,
        ip_hint,
        now,
    } = *input;
    if check_verifier(verifier).is_err() {
        return Err(QrBindError::BadVerifier);
    }
    if secret.is_empty() {
        return Err(QrBindError::BadSecret);
    }

    const BIND_COLS: &str = "id, state, secret_hash, pkce_hash, expires_at, consumed_at";
    const BIND_KINDS: [QrKind; 6] = [
        QrKind::Text,
        QrKind::Text,
        QrKind::Text,
        QrKind::Text,
        QrKind::Int,
        QrKind::OptInt,
    ];
    let row = exec
        .query(
            &format!("SELECT {BIND_COLS} FROM identity_qr WHERE id = ?1"),
            &[QrParam::Text(id.to_string())],
            &BIND_KINDS,
        )
        .map_err(QrBindError::from)?
        .map(|values| {
            let mut it = values.into_iter();
            let id = take_text(&mut it)?;
            let state_raw = take_text(&mut it)?;
            let secret_hash = take_text(&mut it)?;
            let pkce_hash = take_text(&mut it)?;
            let expires_at = take_int(&mut it)?;
            let consumed_at = it
                .next()
                .ok_or(IdError::Corrupt("identity_qr.consumed_at.width"))?
                .into_opt_int()?;
            Ok::<_, IdError>((
                id,
                state_raw,
                secret_hash,
                pkce_hash,
                expires_at,
                consumed_at,
            ))
        })
        .transpose()
        .map_err(QrBindError::from)?
        .ok_or(QrBindError::NotFound)?;

    let (_id, state_raw, secret_hash, pkce_hash, expires_at, consumed_at) = row;
    let state = QrState::parse(&state_raw).map_err(QrBindError::from)?;

    if consumed_at.is_some() || state == QrState::Consumed {
        return Err(QrBindError::AlreadyConsumed);
    }
    if expires_at <= now
        && matches!(
            state,
            QrState::Pending | QrState::Scanned | QrState::Approved
        )
    {
        let _ = exec.exec(
            "UPDATE identity_qr SET state = 'expired' WHERE id = ?1 AND state IN ('pending','scanned','approved')",
            &[QrParam::Text(id.to_string())],
        );
        return Err(QrBindError::Expired);
    }
    if !crate::ct_eq(secret_hash.as_bytes(), digest(secret).as_bytes()) {
        return Err(QrBindError::BadSecret);
    }

    if !pkce_hash.is_empty() {
        // 重复 bind：同一 verifier 幂等；不同 verifier 拒绝覆盖。
        if crate::ct_eq(pkce_hash.as_bytes(), digest(verifier).as_bytes()) {
            return Ok(QrBindOutcome { newly_bound: false });
        }
        return Err(QrBindError::AlreadyBound);
    }

    // 首次绑定：仅 pending（scan 要求先 bind，故未绑定态不应出现在 scanned/approved）。
    if state != QrState::Pending {
        return Err(QrBindError::AlreadyBound);
    }
    if !crate::device::PLATFORMS.contains(&platform) {
        return Err(QrBindError::BadInput("platform"));
    }
    let label = crate::check_label(label, "label").map_err(|_| QrBindError::BadInput("label"))?;
    let n = exec
        .exec(
            "UPDATE identity_qr SET pkce_hash = ?2, device_id = ?3, platform = ?4, label = ?5, ip_hint = ?6 WHERE id = ?1 AND state = 'pending' AND pkce_hash = ''",
            &[
                QrParam::Text(id.to_string()),
                QrParam::Text(digest(verifier)),
                QrParam::Text(device_id.to_string()),
                QrParam::Text(platform.to_string()),
                QrParam::Text(label),
                QrParam::Text(ip_hint.to_string()),
            ],
        )
        .map_err(QrBindError::from)?;
    if n != 1 {
        return Err(QrBindError::AlreadyBound);
    }
    Ok(QrBindOutcome { newly_bound: true })
}

/// 端口版 `scan`。
pub fn scan_with<E: QrExec + ?Sized>(
    exec: &E,
    secret: &str,
    scanner_user: &str,
    now: i64,
) -> Result<ScanView> {
    let id = exec
        .query(
            "SELECT id FROM identity_qr WHERE secret_hash = ?1",
            &[QrParam::Text(digest(secret))],
            &[QrKind::Text],
        )?
        .ok_or(IdError::NotFound("challenge"))?
        .into_iter()
        .next()
        .ok_or(IdError::Corrupt("identity_qr.row width"))?
        .into_text()?;
    let row = load_with(exec, &id, now)?;
    if row.pkce_hash.is_empty() {
        return Err(IdError::Conflict("challenge not bound to a device"));
    }
    if matches!(row.state, QrState::Expired) {
        return Err(IdError::Expired);
    }
    if row.state != QrState::Pending {
        return Err(IdError::Conflict("challenge not scannable"));
    }
    let n = exec.exec(
        "UPDATE identity_qr SET state = 'scanned', scanned_by = ?2, scanned_at = ?3 WHERE id = ?1 AND state = 'pending'",
        &[
            QrParam::Text(row.id.clone()),
            QrParam::Text(scanner_user.to_string()),
            QrParam::Int(now),
        ],
    )?;
    if n != 1 {
        return Err(IdError::Conflict("challenge not scannable"));
    }
    Ok(ScanView {
        challenge_id: row.id,
        platform: row.platform,
        label: row.label,
        ip_hint: row.ip_hint,
    })
}

/// 端口版 `approve`。
pub fn approve_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    scanner_user: &str,
    now: i64,
) -> Result<()> {
    decide_with(exec, id, scanner_user, QrState::Approved, now)
}

/// 端口版 `reject`。
pub fn reject_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    scanner_user: &str,
    now: i64,
) -> Result<()> {
    decide_with(exec, id, scanner_user, QrState::Rejected, now)
}

fn decide_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    scanner_user: &str,
    target: QrState,
    now: i64,
) -> Result<()> {
    let row = load_with(exec, id, now)?;
    if row.state != QrState::Scanned {
        return Err(IdError::Conflict("challenge not scanned"));
    }
    if row.scanned_by != scanner_user {
        return Err(IdError::Forbidden("not the scanning account"));
    }
    let n = exec.exec(
        "UPDATE identity_qr SET state = ?3, decided_at = ?4 WHERE id = ?1 AND state = 'scanned' AND scanned_by = ?2",
        &[
            QrParam::Text(id.to_string()),
            QrParam::Text(scanner_user.to_string()),
            QrParam::Text(target.as_str().to_string()),
            QrParam::Int(now),
        ],
    )?;
    if n != 1 {
        return Err(IdError::Conflict("challenge already decided"));
    }
    Ok(())
}

/// 端口版 `poll`。
pub fn poll_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    verifier: &str,
    now: i64,
) -> Result<PollState> {
    check_verifier(verifier)?;
    let row = match load_with(exec, id, now) {
        Ok(row) => row,
        Err(IdError::Expired) => return Ok(PollState::Expired),
        Err(other) => return Err(other),
    };
    if !crate::ct_eq(row.pkce_hash.as_bytes(), digest(verifier).as_bytes()) {
        return Err(IdError::Unauthorized("wrong verifier"));
    }
    Ok(PollState::of(row.state))
}

/// 兑换前把设备归属对齐到**批准这次登录的账号**。
///
/// 桌面在扫码之前没有账号，`bind` 只是把 device_id 写进 challenge，设备行还不存在。
/// 批准之后会话是开给扫码方的（`scanned_by`），而 `session::open` 要求设备行属于
/// 这个用户——不对齐就出现两种坏情况：
///
/// * 什么都不做：正常路径直接 403 `device revoked`，整张卡走不通；
/// * 无条件覆盖归属：攻击者先用同一个 device_id 注册自己的设备，等受害者扫码，
///   就把受害者的会话挂到攻击者的设备行上（或者反过来抢走那台设备的信任）。
///
/// 所以规则是：**没有设备行就以批准者名义登记；已被别人登记就拒绝**。宁可让
/// 这次登录失败，也不改变一台已存在设备的归属。
fn adopt_device_with<E: QrExec + ?Sized>(
    exec: &E,
    scanner: &str,
    device_id: &str,
    platform: &str,
    label: &str,
    now: i64,
) -> Result<()> {
    if device_id.is_empty() {
        return Ok(());
    }
    match crate::device::get_with(exec, device_id)? {
        None => {
            let reg = crate::device::Registration {
                platform: platform.to_string(),
                label: label.to_string(),
                ..Default::default()
            };
            crate::device::register_with(exec, scanner, device_id, &reg, now)?;
            Ok(())
        }
        Some(row) if row.user_id == scanner => Ok(()),
        // 与 `device::revoke` 对陌生人给的答案一致：不说"存在但不属于你"。
        Some(_) => Err(IdError::NotFound("device")),
    }
}

/// 端口版 `exchange`：调用方可以把它包进事务，让"抢占 challenge + 登记设备 +
/// 开会话"整体成功或回滚；不包时，challenge 的消费是条件 UPDATE，仍然是
/// 一次性的——后续步骤失败也不会把码退回。
pub fn exchange_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    verifier: &str,
    audience: Audience,
    ip: &str,
    now: i64,
) -> Result<crate::session::SessionGrant> {
    check_verifier(verifier)?;
    let row = load_with(exec, id, now)?;
    if row.state != QrState::Approved {
        return Err(IdError::Conflict("challenge not approved"));
    }
    if !crate::ct_eq(row.pkce_hash.as_bytes(), digest(verifier).as_bytes()) {
        return Err(IdError::Unauthorized("wrong verifier"));
    }
    if row.scanned_by.is_empty() {
        return Err(IdError::Conflict("challenge not approved"));
    }
    let n = exec.exec(
        "UPDATE identity_qr SET state = 'consumed', consumed_at = ?2 WHERE id = ?1 AND state = 'approved'",
        &[QrParam::Text(id.to_string()), QrParam::Int(now)],
    )?;
    if n != 1 {
        return Err(IdError::Conflict("challenge already consumed"));
    }
    adopt_device_with(
        exec,
        &row.scanned_by,
        &row.device_id,
        &row.platform,
        &row.label,
        now,
    )?;
    crate::session::open_default_with(exec, &row.scanned_by, &row.device_id, audience, ip, now)
}

/// 端口版 `refresh`：**调用方负责事务**（作废旧码与写入新码必须一起成功）。
pub fn refresh_with<E: QrExec + ?Sized>(
    exec: &E,
    old_id: &str,
    verifier: &str,
    now: i64,
) -> Result<Ticket> {
    check_verifier(verifier)?;
    let row = load_with(exec, old_id, now)?;
    if row.pkce_hash.is_empty()
        || !crate::ct_eq(row.pkce_hash.as_bytes(), digest(verifier).as_bytes())
    {
        return Err(IdError::Unauthorized("wrong verifier"));
    }
    if matches!(
        row.state,
        QrState::Consumed | QrState::Rejected | QrState::Expired
    ) {
        return Err(IdError::Conflict("challenge finished"));
    }
    exec.exec(
        "UPDATE identity_qr SET state = 'expired' WHERE id = ?1",
        &[QrParam::Text(old_id.to_string())],
    )?;
    let id = random_hex(CHALLENGE_ID_BYTES);
    let secret = random_hex(CHALLENGE_BYTES);
    let expires_at = now.saturating_add(QR_TTL_MS);
    exec.exec(
        "INSERT INTO identity_qr(id, secret_hash, state, pkce_hash, device_id, platform, label, ip_hint, created_at, expires_at) VALUES(?1, ?2, 'pending', ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        &[
            QrParam::Text(id.clone()),
            QrParam::Text(digest(&secret)),
            QrParam::Text(row.pkce_hash),
            QrParam::Text(row.device_id),
            QrParam::Text(row.platform),
            QrParam::Text(row.label),
            QrParam::Text(row.ip_hint),
            QrParam::Int(now),
            QrParam::Int(expires_at),
        ],
    )?;
    Ok(Ticket {
        id,
        secret,
        expires_at,
        poll_interval_ms: POLL_INTERVAL_MS,
    })
}

// ---------------------------------------------------------------------------
// 平台会话兑换（server `POST /api/qr/login/{id}/exchange` 专用）
// ---------------------------------------------------------------------------

/// 兑换成功后交给 server 签发平台会话的票据归属信息。
///
/// 这里**不**签发 identity [`crate::session::SessionGrant`]：平台 HTTP 面的
/// Bearer 会话由 `wxlike-platform` 的 sessions/refresh 链签发，server 必须经
/// `AccountSessions::issue_session_pair` 落真实平台 token，绝不能把 identity
/// 域令牌直接回给客户端。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QrExchangeClaim {
    /// 批准这次登录的手机账号（`identity_qr.scanned_by`）。
    pub user_id: String,
    pub device_id: String,
    pub platform: String,
    pub label: String,
    pub ip_hint: String,
}

/// exchange 请求体里可选的设备覆盖信息。字段缺失时**不编造**：回退到 bind 时
/// 已落库的 `identity_qr` 绑定；仍为空则不登记 `identity_device`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QrExchangeDevice {
    pub device_id: Option<String>,
    pub platform: Option<String>,
    /// 客户端上报的 UA / 设备名；合法时写入 `identity_device.label`。
    pub user_agent: Option<String>,
}

/// 平台兑换的封闭错误分类；server 逐字映射到冻结契约的 HTTP 码。
#[derive(Debug)]
pub enum QrExchangeConsumeError {
    /// 挑战 id 不存在 → 404 `QR_NOT_FOUND`。
    NotFound,
    /// 已过有效期 → 410 `QR_EXPIRED`。
    Expired,
    /// 已被兑换（`consumed_at` 非空或 `state='consumed'`）→ 409 `QR_ALREADY_CONSUMED`。
    AlreadyConsumed,
    /// 尚未被手机批准（pending/scanned/rejected）→ 409 `QR_NOT_CONFIRMED`。
    NotConfirmed,
    /// PKCE verifier 形状非法或不匹配 → 401 `QR_VERIFIER_INVALID`。
    BadVerifier,
    /// 设备 id 已被其它账号登记（归属不可变）→ 409 `QR_DEVICE_CONFLICT`。
    DeviceConflict,
    /// 存储/数据完整性错误 → 500（不折成任何客户端状态）。
    Storage(IdError),
}

impl From<IdError> for QrExchangeConsumeError {
    fn from(e: IdError) -> Self {
        Self::Storage(e)
    }
}

const EXCHANGE_COLS: &str = "id, state, pkce_hash, device_id, platform, label, ip_hint, \
     expires_at, scanned_by, consumed_at";

const EXCHANGE_KINDS: [QrKind; 10] = [
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Int,
    QrKind::Text,
    QrKind::OptInt,
];

struct ExchangeRow {
    state: QrState,
    pkce_hash: String,
    device_id: String,
    platform: String,
    label: String,
    ip_hint: String,
    expires_at: i64,
    scanned_by: String,
    consumed_at: Option<i64>,
}

fn decode_exchange(values: Vec<QrValue>) -> Result<ExchangeRow> {
    let mut it = values.into_iter();
    // 第一列 id 仅用于对齐列序，结构里不需要。
    let _id = take_text(&mut it)?;
    let state_raw = take_text(&mut it)?;
    let pkce_hash = take_text(&mut it)?;
    let device_id = take_text(&mut it)?;
    let platform = take_text(&mut it)?;
    let label = take_text(&mut it)?;
    let ip_hint = take_text(&mut it)?;
    let expires_at = take_int(&mut it)?;
    let scanned_by = take_text(&mut it)?;
    let consumed_at = it
        .next()
        .ok_or_else(|| IdError::Corrupt("identity_qr.consumed_at.width"))?
        .into_opt_int()?;
    Ok(ExchangeRow {
        state: QrState::parse(&state_raw)?,
        pkce_hash,
        device_id,
        platform,
        label,
        ip_hint,
        expires_at,
        scanned_by,
        consumed_at,
    })
}

/// 原子消费一张已批准的扫码票据，返回批准者与设备绑定信息。
///
/// 与 [`exchange_with`] 的区别：本函数**只做抢占式消费与归属读取**，不打开
/// identity 会话；平台会话由 server 经平台门面签发。消费用条件 UPDATE
/// （`state='approved' AND consumed_at IS NULL`），两台桌面并发兑换只有一个
/// 赢家；输家重查后按已消费/过期/未批准分类，绝不假装成功。
///
/// 顺序刻意为：先分类（不存在/已消费/过期/未批准/verifier），最后才 CAS 抢占；
/// CAS 成功即视为票据一次性消费，后续平台签发失败也不把码退回（与
/// [`exchange_with`] 同一口径）。
/// 无设备覆盖的兑换（等价于 [`consume_exchange_with_device`] 传 `None`）。
pub fn consume_exchange_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    verifier: &str,
    now: i64,
) -> std::result::Result<QrExchangeClaim, QrExchangeConsumeError> {
    consume_exchange_with_device(exec, id, verifier, now, None)
}

/// 原子消费已批准票据并登记设备归属；`device` 为 exchange 请求体可选覆盖。
///
/// 设备解析顺序：请求体非空字段优先，否则回退 bind 时落库的 `identity_qr` 绑定；
/// 平台名必须在 [`crate::device::PLATFORMS`] 封闭集合内，UA/label 经长度与控制符
/// 校验，非法时回退票据 label，**不编造**设备。登记复用 `adopt_device_with` 的
/// 归属不可变规则（设备已被他人登记 → `DeviceConflict`）。
pub fn consume_exchange_with_device<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    verifier: &str,
    now: i64,
    device: Option<&QrExchangeDevice>,
) -> std::result::Result<QrExchangeClaim, QrExchangeConsumeError> {
    if check_verifier(verifier).is_err() {
        return Err(QrExchangeConsumeError::BadVerifier);
    }
    let select_sql = format!("SELECT {EXCHANGE_COLS} FROM identity_qr WHERE id = ?1");
    let row = exec
        .query(
            &select_sql,
            &[QrParam::Text(id.to_string())],
            &EXCHANGE_KINDS,
        )
        .map_err(QrExchangeConsumeError::from)?
        .map(decode_exchange)
        .transpose()
        .map_err(QrExchangeConsumeError::from)?
        .ok_or(QrExchangeConsumeError::NotFound)?;

    if row.consumed_at.is_some() || row.state == QrState::Consumed {
        return Err(QrExchangeConsumeError::AlreadyConsumed);
    }
    if row.expires_at <= now {
        // 惰性把仍在活动态的票标过期；已消费/已拒绝不动。
        let _ = exec.exec(
            "UPDATE identity_qr SET state = 'expired' WHERE id = ?1 AND state IN ('pending','scanned','approved')",
            &[QrParam::Text(id.to_string())],
        );
        return Err(QrExchangeConsumeError::Expired);
    }
    if row.state != QrState::Approved || row.scanned_by.is_empty() {
        return Err(QrExchangeConsumeError::NotConfirmed);
    }
    if !crate::ct_eq(row.pkce_hash.as_bytes(), digest(verifier).as_bytes()) {
        return Err(QrExchangeConsumeError::BadVerifier);
    }

    // 原子抢占：只有 approved 且未消费的行能被更新（数据库条件更新，不靠内存）。
    let n = exec
        .exec(
            "UPDATE identity_qr SET state = 'consumed', consumed_at = ?2 WHERE id = ?1 AND state = 'approved' AND consumed_at IS NULL",
            &[QrParam::Text(id.to_string()), QrParam::Int(now)],
        )
        .map_err(QrExchangeConsumeError::from)?;
    if n != 1 {
        // 并发输家：重查分类，绝不假装成功。
        let again = exec
            .query(
                &select_sql,
                &[QrParam::Text(id.to_string())],
                &EXCHANGE_KINDS,
            )
            .map_err(QrExchangeConsumeError::from)?
            .map(decode_exchange)
            .transpose()
            .map_err(QrExchangeConsumeError::from)?;
        return Err(match again {
            Some(r) if r.consumed_at.is_some() || r.state == QrState::Consumed => {
                QrExchangeConsumeError::AlreadyConsumed
            }
            Some(r) if r.expires_at <= now => QrExchangeConsumeError::Expired,
            _ => QrExchangeConsumeError::NotConfirmed,
        });
    }

    // 设备明细：请求体覆盖优先，缺失回退 bind 绑定；不编造。
    let device_id = device
        .and_then(|d| d.device_id.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| row.device_id.clone());
    let platform = device
        .and_then(|d| d.platform.clone())
        .filter(|p| crate::device::PLATFORMS.contains(&p.as_str()))
        .unwrap_or_else(|| row.platform.clone());
    let label = device
        .and_then(|d| d.user_agent.clone())
        .filter(|ua| !ua.is_empty())
        .and_then(|ua| crate::check_label(&ua, "user_agent").ok())
        .unwrap_or_else(|| row.label.clone());

    // 登记 identity_device（归属不可变：已被他人登记则冲突，不抢归属）。
    if !device_id.is_empty() {
        match adopt_device_with(exec, &row.scanned_by, &device_id, &platform, &label, now) {
            Ok(()) => {}
            Err(IdError::NotFound(_)) => return Err(QrExchangeConsumeError::DeviceConflict),
            Err(other) => return Err(QrExchangeConsumeError::Storage(other)),
        }
    }

    Ok(QrExchangeClaim {
        user_id: row.scanned_by,
        device_id,
        platform,
        label,
        ip_hint: row.ip_hint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;
    use rusqlite::Connection;

    const VERIFIER: &str = "0123456789abcdef0123456789abcdef0123456789ab";

    fn desktop(conn: &Connection, now: i64) -> (Ticket, String) {
        let reg = crate::device::Registration {
            platform: "desktop".into(),
            label: "MacBook Pro".into(),
            ..Default::default()
        };
        crate::device::register_with(
            &crate::sqlport::SqliteExec(conn),
            "u1",
            "dev-desk0001",
            &reg,
            now,
        )
        .unwrap();
        let ticket = create_with(&crate::sqlport::SqliteExec(conn), now).unwrap();
        bind_with(
            &crate::sqlport::SqliteExec(conn),
            &QrBindInput {
                id: &ticket.id,
                secret: "",
                verifier: VERIFIER,
                device_id: "dev-desk0001",
                platform: "desktop",
                label: "MacBook Pro",
                ip_hint: "192.0.2.10",
                now,
            },
        )
        .unwrap();
        (ticket, VERIFIER.to_string())
    }

    #[test]
    fn happy_path_grants_a_session() {
        let conn = db();
        let (ticket, verifier) = desktop(&conn, 1_000);
        assert_eq!(
            poll_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.id,
                &verifier,
                1_100
            )
            .unwrap(),
            PollState::Pending
        );
        let view = scan_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.secret,
            "u1",
            1_200,
        )
        .unwrap();
        assert_eq!(view.label, "MacBook Pro");
        assert_eq!(
            poll_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.id,
                &verifier,
                1_300
            )
            .unwrap(),
            PollState::Scanned
        );
        approve_with(&crate::sqlport::SqliteExec(&conn), &ticket.id, "u1", 1_400).unwrap();
        let grant = exchange_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            &verifier,
            Audience::User,
            "192.0.2.10",
            1_500,
        )
        .unwrap();
        let ctx = crate::session::authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            Audience::User,
            1_600,
        )
        .unwrap();
        assert_eq!(ctx.user_id, "u1");
        assert_eq!(ctx.device_id, "dev-desk0001");
    }

    #[test]
    fn qr_copier_cannot_steal_the_session() {
        let conn = db();
        let (ticket, _verifier) = desktop(&conn, 1_000);
        // 第三方拿到二维码内容（secret），能扫，但没有 verifier。
        scan_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.secret,
            "u1",
            1_100,
        )
        .unwrap();
        approve_with(&crate::sqlport::SqliteExec(&conn), &ticket.id, "u1", 1_200).unwrap();
        assert!(matches!(
            poll_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.id,
                "attacker-verifier-012345678901234567890123456789",
                1_300
            ),
            Err(IdError::Unauthorized(_))
        ));
        assert!(matches!(
            exchange_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.id,
                "attacker-verifier-012345678901234567890123456789",
                Audience::User,
                "",
                1_300
            ),
            Err(IdError::Unauthorized(_))
        ));
    }

    #[test]
    fn scan_alone_is_not_approval() {
        let conn = db();
        let (ticket, verifier) = desktop(&conn, 1_000);
        scan_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.secret,
            "u1",
            1_100,
        )
        .unwrap();
        assert!(
            matches!(
                exchange_with(
                    &crate::sqlport::SqliteExec(&conn),
                    &ticket.id,
                    &verifier,
                    Audience::User,
                    "",
                    1_200
                ),
                Err(IdError::Conflict(_))
            ),
            "已扫码 ≠ 已授权"
        );
    }

    #[test]
    fn reject_and_expiry_are_terminal() {
        let conn = db();
        let (ticket, verifier) = desktop(&conn, 1_000);
        scan_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.secret,
            "u1",
            1_100,
        )
        .unwrap();
        reject_with(&crate::sqlport::SqliteExec(&conn), &ticket.id, "u1", 1_200).unwrap();
        assert_eq!(
            poll_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.id,
                &verifier,
                1_300
            )
            .unwrap(),
            PollState::Rejected
        );
        assert!(exchange_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            &verifier,
            Audience::User,
            "",
            1_400
        )
        .is_err());

        let (stale, v2) = desktop(&conn, 2_000);
        assert_eq!(
            poll_with(
                &crate::sqlport::SqliteExec(&conn),
                &stale.id,
                &v2,
                2_000 + QR_TTL_MS + 1
            )
            .unwrap(),
            PollState::Expired
        );
    }

    #[test]
    fn two_desktops_race_only_one_wins() {
        let conn = db();
        let (ticket, verifier) = desktop(&conn, 1_000);
        scan_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.secret,
            "u1",
            1_100,
        )
        .unwrap();
        approve_with(&crate::sqlport::SqliteExec(&conn), &ticket.id, "u1", 1_200).unwrap();
        exchange_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            &verifier,
            Audience::User,
            "",
            1_300,
        )
        .unwrap();
        assert!(matches!(
            exchange_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.id,
                &verifier,
                Audience::User,
                "",
                1_400
            ),
            Err(IdError::Conflict(_))
        ));
    }

    #[test]
    fn refresh_kills_the_old_code() {
        let conn = db();
        let (ticket, verifier) = desktop(&conn, 1_000);
        let fresh = refresh_with(
            &crate::sqlport::SqliteExec(&conn),
            &ticket.id,
            &verifier,
            1_100,
        )
        .unwrap();
        assert_ne!(fresh.id, ticket.id);
        assert!(matches!(
            scan_with(
                &crate::sqlport::SqliteExec(&conn),
                &ticket.secret,
                "u1",
                1_200
            ),
            Err(IdError::Expired) | Err(IdError::NotFound(_))
        ));
        scan_with(
            &crate::sqlport::SqliteExec(&conn),
            &fresh.secret,
            "u1",
            1_300,
        )
        .unwrap();
    }

    #[test]
    fn unbound_and_wrong_scanner_are_rejected() {
        let conn = db();
        let ticket = create_with(&crate::sqlport::SqliteExec(&conn), 1_000).unwrap();
        assert!(
            matches!(
                scan_with(
                    &crate::sqlport::SqliteExec(&conn),
                    &ticket.secret,
                    "u1",
                    1_100
                ),
                Err(IdError::Conflict(_))
            ),
            "没绑设备的码不能扫"
        );
        let (bound, _v) = desktop(&conn, 2_000);
        scan_with(
            &crate::sqlport::SqliteExec(&conn),
            &bound.secret,
            "u1",
            2_100,
        )
        .unwrap();
        assert!(matches!(
            approve_with(&crate::sqlport::SqliteExec(&conn), &bound.id, "u2", 2_200),
            Err(IdError::Forbidden(_))
        ));
    }

    #[test]
    fn bad_verifier_shape() {
        assert!(matches!(
            check_verifier("short"),
            Err(IdError::BadInput("pkce verifier"))
        ));
        assert!(check_verifier(VERIFIER).is_ok());
    }

    #[test]
    fn public_bind_requires_secret_and_is_idempotent() {
        let conn = db();
        let exec = SqliteExec(&conn);
        let ticket = create_with(&exec, 1_000).unwrap();
        // 错误 secret → 401 分类，且不写任何绑定。
        assert!(matches!(
            bind_with_secret_with(
                &exec,
                &QrBindInput {
                    id: &ticket.id,
                    secret: "wrong-secret",
                    verifier: VERIFIER,
                    device_id: "dev-desk0001",
                    platform: "desktop",
                    label: "MBP",
                    ip_hint: "",
                    now: 1_000,
                },
            ),
            Err(QrBindError::BadSecret)
        ));
        // 正确 secret + verifier → 首次绑定。
        let first = bind_with_secret_with(
            &exec,
            &QrBindInput {
                id: &ticket.id,
                secret: &ticket.secret,
                verifier: VERIFIER,
                device_id: "dev-desk0001",
                platform: "desktop",
                label: "MBP",
                ip_hint: "1.2.3.4",
                now: 1_000,
            },
        )
        .unwrap();
        assert!(first.newly_bound);
        // 同 secret+verifier 重复 → 幂等成功（不覆盖、不报错）。
        let again = bind_with_secret_with(
            &exec,
            &QrBindInput {
                id: &ticket.id,
                secret: &ticket.secret,
                verifier: VERIFIER,
                device_id: "dev-desk0001",
                platform: "desktop",
                label: "MBP",
                ip_hint: "1.2.3.4",
                now: 1_001,
            },
        )
        .unwrap();
        assert!(!again.newly_bound);
        // 不同 verifier → 409 冲突，不覆盖既有 pkce_hash。
        let other_v = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        assert!(matches!(
            bind_with_secret_with(
                &exec,
                &QrBindInput {
                    id: &ticket.id,
                    secret: &ticket.secret,
                    verifier: other_v,
                    device_id: "dev-desk0001",
                    platform: "desktop",
                    label: "MBP",
                    ip_hint: "",
                    now: 1_002,
                },
            ),
            Err(QrBindError::AlreadyBound)
        ));
        // 不存在 → NotFound。
        assert!(matches!(
            bind_with_secret_with(
                &exec,
                &QrBindInput {
                    id: "no-such-id",
                    secret: &ticket.secret,
                    verifier: VERIFIER,
                    device_id: "d",
                    platform: "desktop",
                    label: "",
                    ip_hint: "",
                    now: 1_000,
                },
            ),
            Err(QrBindError::NotFound)
        ));
    }

    #[test]
    fn public_bind_rejects_expired_and_consumed() {
        let conn = db();
        let exec = SqliteExec(&conn);
        // 100ms TTL：过期后 bind → Expired。
        let stale = create_with_ttl(&exec, 1_000, 100).unwrap();
        assert!(matches!(
            bind_with_secret_with(
                &exec,
                &QrBindInput {
                    id: &stale.id,
                    secret: &stale.secret,
                    verifier: VERIFIER,
                    device_id: "d",
                    platform: "desktop",
                    label: "",
                    ip_hint: "",
                    now: 1_200,
                },
            ),
            Err(QrBindError::Expired)
        ));
        // 已兑换（consumed）的票再 bind → AlreadyConsumed。
        let (ticket, verifier) = desktop(&conn, 5_000);
        scan_with(&exec, &ticket.secret, "u1", 5_100).unwrap();
        approve_with(&exec, &ticket.id, "u1", 5_200).unwrap();
        exchange_with(&exec, &ticket.id, &verifier, Audience::User, "", 5_300).unwrap();
        assert!(matches!(
            bind_with_secret_with(
                &exec,
                &QrBindInput {
                    id: &ticket.id,
                    secret: &ticket.secret,
                    verifier: &verifier,
                    device_id: "d",
                    platform: "desktop",
                    label: "",
                    ip_hint: "",
                    now: 5_400,
                },
            ),
            Err(QrBindError::AlreadyConsumed)
        ));
    }

    #[test]
    fn qr_content_is_the_single_unified_wire() {
        let content = login_qr_content("abc123", "secretXYZ");
        assert_eq!(content, "wxlike://login?qr_id=abc123&secret=secretXYZ");
        let ticket = Ticket {
            id: "q".to_string(),
            secret: "s".to_string(),
            expires_at: 1,
            poll_interval_ms: 2,
        };
        assert_eq!(ticket.qr_content(), "wxlike://login?qr_id=q&secret=s");
        // secret 在串里只出现一次（query 参数），不附带 verifier 等其它凭据。
        assert_eq!(content.matches("secretXYZ").count(), 1);
        assert!(!content.contains("verifier"));
    }

    /// 服务端 HTTP exchange 走的是 [`consume_exchange_with_device`]（不是
    /// identity 会话版 [`exchange_with`]）。这里把冻结契约的不可兑换状态逐一钉死：
    /// scanned / rejected 一律 `NotConfirmed`，expired `Expired`，已消费 `AlreadyConsumed`。
    #[test]
    fn consume_exchange_rejects_non_approved_states() {
        let conn = db();
        let exec = SqliteExec(&conn);

        // scanned：手机只扫了一眼，尚未批准 → 绝不能兑换。
        let (scanned, v_scanned) = desktop(&conn, 1_000);
        scan_with(&exec, &scanned.secret, "u1", 1_100).unwrap();
        assert!(
            matches!(
                consume_exchange_with_device(&exec, &scanned.id, &v_scanned, 1_200, None),
                Err(QrExchangeConsumeError::NotConfirmed)
            ),
            "scanned 不等于 approved，必须 NotConfirmed"
        );

        // rejected：用户明确拒绝 → NotConfirmed（409 QR_NOT_CONFIRMED）。
        let (rejected, v_rejected) = desktop(&conn, 2_000);
        scan_with(&exec, &rejected.secret, "u1", 2_100).unwrap();
        reject_with(&exec, &rejected.id, "u1", 2_200).unwrap();
        assert!(matches!(
            consume_exchange_with_device(&exec, &rejected.id, &v_rejected, 2_300, None),
            Err(QrExchangeConsumeError::NotConfirmed)
        ));

        // expired：超过 TTL → Expired（410 QR_EXPIRED），不进入批准判定。
        let stale = create_with_ttl(&exec, 3_000, 100).unwrap();
        bind_with(
            &exec,
            &QrBindInput {
                id: &stale.id,
                secret: "",
                verifier: VERIFIER,
                device_id: "dev-desk0001",
                platform: "desktop",
                label: "MBP",
                ip_hint: "",
                now: 3_000,
            },
        )
        .unwrap();
        scan_with(&exec, &stale.secret, "u1", 3_050).unwrap();
        approve_with(&exec, &stale.id, "u1", 3_080).unwrap();
        assert!(matches!(
            consume_exchange_with_device(&exec, &stale.id, VERIFIER, 3_200, None),
            Err(QrExchangeConsumeError::Expired)
        ));

        // consumed：一次性票据第二次兑换 → AlreadyConsumed（409 QR_ALREADY_CONSUMED）。
        let (consumed, v_consumed) = desktop(&conn, 4_000);
        scan_with(&exec, &consumed.secret, "u1", 4_100).unwrap();
        approve_with(&exec, &consumed.id, "u1", 4_200).unwrap();
        consume_exchange_with_device(&exec, &consumed.id, &v_consumed, 4_300, None).unwrap();
        assert!(matches!(
            consume_exchange_with_device(&exec, &consumed.id, &v_consumed, 4_400, None),
            Err(QrExchangeConsumeError::AlreadyConsumed)
        ));
    }

    /// 重复 scan / approve / reject 必须是明确错误（409 语义），不能静默成功或
    /// 把状态回退；客户端可据此做幂等重试或提示。
    #[test]
    fn duplicate_scan_and_decide_are_explicit_conflicts() {
        let conn = db();
        let exec = SqliteExec(&conn);

        let (ticket, _v) = desktop(&conn, 5_000);
        scan_with(&exec, &ticket.secret, "u1", 5_100).unwrap();
        assert!(
            matches!(
                scan_with(&exec, &ticket.secret, "u1", 5_150),
                Err(IdError::Conflict(_))
            ),
            "重复 scan 必须明确冲突"
        );
        approve_with(&exec, &ticket.id, "u1", 5_200).unwrap();
        assert!(
            matches!(
                approve_with(&exec, &ticket.id, "u1", 5_250),
                Err(IdError::Conflict(_))
            ),
            "重复 approve 必须明确冲突"
        );

        let (other, _v2) = desktop(&conn, 6_000);
        scan_with(&exec, &other.secret, "u1", 6_100).unwrap();
        reject_with(&exec, &other.id, "u1", 6_200).unwrap();
        assert!(
            matches!(
                reject_with(&exec, &other.id, "u1", 6_250),
                Err(IdError::Conflict(_))
            ),
            "重复 reject 必须明确冲突"
        );
    }
}
