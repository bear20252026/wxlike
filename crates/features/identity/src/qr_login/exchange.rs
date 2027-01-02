//! 扫码生命周期与兑换：scan/approve/reject/poll/refresh 与 exchange/consume。

use super::*;

/// 端口版 `scan`。
pub async fn scan_with<E: QrExec + ?Sized>(
    exec: &E,
    secret: &str,
    scanner_user: &str,
    now: i64,
) -> Result<ScanView> {
    // #636 P1：扫描者必须是已登录账号；空串会把票据置成 scanned_by=""，
    // 而批准要求 scanned_by == 批准者，票据将永久不可扫/不可批。server 层已强制
    // 鉴权，这里在域层再兜底，防止其它调用方绕过 HTTP 鉴权。
    if scanner_user.is_empty() {
        return Err(IdError::Unauthorized("scanner required"));
    }
    let id = exec
        .query(
            "SELECT id FROM identity_qr WHERE secret_hash = ?1",
            &[QrParam::Text(digest(secret))],
            &[QrKind::Text],
        )
        .await?
        .ok_or(IdError::NotFound("challenge"))?
        .into_iter()
        .next()
        .ok_or(IdError::Corrupt("identity_qr.row width"))?
        .into_text()?;
    let row = load_with(exec, &id, now).await?;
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
    ).await?;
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
pub async fn approve_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    scanner_user: &str,
    now: i64,
) -> Result<()> {
    decide_with(exec, id, scanner_user, QrState::Approved, now).await
}

/// 端口版 `reject`。
pub async fn reject_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    scanner_user: &str,
    now: i64,
) -> Result<()> {
    decide_with(exec, id, scanner_user, QrState::Rejected, now).await
}

pub(super) async fn decide_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    scanner_user: &str,
    target: QrState,
    now: i64,
) -> Result<()> {
    let row = load_with(exec, id, now).await?;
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
    ).await?;
    if n != 1 {
        return Err(IdError::Conflict("challenge already decided"));
    }
    Ok(())
}

/// 端口版 `poll`。
pub async fn poll_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    verifier: &str,
    now: i64,
) -> Result<PollState> {
    check_verifier(verifier)?;
    let row = match load_with(exec, id, now).await {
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
pub(super) async fn adopt_device_with<E: QrExec + ?Sized>(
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
    match crate::device::get_with(exec, device_id).await? {
        None => {
            let reg = crate::device::Registration {
                platform: platform.to_string(),
                label: label.to_string(),
                ..Default::default()
            };
            crate::device::register_with(exec, scanner, device_id, &reg, now).await?;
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
pub async fn exchange_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    verifier: &str,
    audience: Audience,
    ip: &str,
    now: i64,
) -> Result<crate::session::SessionGrant> {
    check_verifier(verifier)?;
    let row = load_with(exec, id, now).await?;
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
    ).await?;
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
    )
    .await?;
    crate::session::open_default_with(exec, &row.scanned_by, &row.device_id, audience, ip, now)
        .await
}

/// 端口版 `refresh`：**调用方负责事务**（作废旧码与写入新码必须一起成功）。
pub async fn refresh_with<E: QrExec + ?Sized>(
    exec: &E,
    old_id: &str,
    verifier: &str,
    now: i64,
) -> Result<Ticket> {
    check_verifier(verifier)?;
    let row = load_with(exec, old_id, now).await?;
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
    // #636 P1：作废旧码必须带状态谓词并校验影响行数。此前无条件
    // `SET state='expired' WHERE id=?1` 会覆盖 rejected 等终态，且并发两次刷新都能
    // 通过内存检查、各自 INSERT 一枚新票（重复签发）。谓词只允许仍可刷新的
    // pending/scanned/approved；n!=1 说明并发输家或终态已被改写，拒绝再签发。
    let n = exec.exec(
        "UPDATE identity_qr SET state = 'expired' WHERE id = ?1 AND state IN ('pending','scanned','approved')",
        &[QrParam::Text(old_id.to_string())],
    ).await?;
    if n != 1 {
        return Err(IdError::Conflict("challenge not refreshable"));
    }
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
    ).await?;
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

pub(super) struct ExchangeRow {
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

pub(super) fn decode_exchange(values: Vec<QrValue>) -> Result<ExchangeRow> {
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
pub async fn consume_exchange_with<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    verifier: &str,
    now: i64,
) -> std::result::Result<QrExchangeClaim, QrExchangeConsumeError> {
    consume_exchange_with_device(exec, id, verifier, now, None).await
}

/// 解析兑换设备明细：请求体非空且合法字段优先，否则回退 bind 时落库的绑定；不编造设备。
fn resolve_exchange_device(
    row: &ExchangeRow,
    device: Option<&QrExchangeDevice>,
) -> (String, String, String) {
    // #636 P1：请求体 device_id 必须过长度/字符集校验；非法覆盖（超长、含控制符/
    // 空格/非 ASCII 等）不采纳，回退票据 bind 时已校验的 device_id，避免脏键入库。
    let override_id = device
        .and_then(|d| d.device_id.clone())
        .filter(|s| !s.is_empty());
    let device_id = match override_id {
        Some(id) if crate::device::valid_device_id(&id) => id,
        _ => row.device_id.clone(),
    };
    let platform = device
        .and_then(|d| d.platform.clone())
        .filter(|p| crate::device::PLATFORMS.contains(&p.as_str()))
        .unwrap_or_else(|| row.platform.clone());
    let label = device
        .and_then(|d| d.user_agent.clone())
        .filter(|ua| !ua.is_empty())
        .and_then(|ua| crate::check_label(&ua, "user_agent").ok())
        .unwrap_or_else(|| row.label.clone());
    (device_id, platform, label)
}

/// 原子消费已批准票据并登记设备归属；`device` 为 exchange 请求体可选覆盖。
///
/// 设备解析顺序：请求体非空字段优先，否则回退 bind 时落库的 `identity_qr` 绑定；
/// 平台名必须在 [`crate::device::PLATFORMS`] 封闭集合内，UA/label 经长度与控制符
/// 校验，非法时回退票据 label，**不编造**设备。登记复用 `adopt_device_with` 的
/// 归属不可变规则（设备已被他人登记 → `DeviceConflict`）。
/// 读取待兑换票据行；不存在 → 404。
async fn load_exchange_row<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    select_sql: &str,
) -> std::result::Result<ExchangeRow, QrExchangeConsumeError> {
    exec.query(
        select_sql,
        &[QrParam::Text(id.to_string())],
        &EXCHANGE_KINDS,
    )
    .await
    .map_err(QrExchangeConsumeError::from)?
    .map(decode_exchange)
    .transpose()
    .map_err(QrExchangeConsumeError::from)?
    .ok_or(QrExchangeConsumeError::NotFound)
}

/// CAS 抢占失败（n!=1）后的并发输家重查分类：已消费 / 过期 / 未批准，绝不假装成功。
async fn classify_cas_loss<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    now: i64,
    select_sql: &str,
) -> std::result::Result<QrExchangeConsumeError, QrExchangeConsumeError> {
    let again = exec
        .query(
            select_sql,
            &[QrParam::Text(id.to_string())],
            &EXCHANGE_KINDS,
        )
        .await
        .map_err(QrExchangeConsumeError::from)?
        .map(decode_exchange)
        .transpose()
        .map_err(QrExchangeConsumeError::from)?;
    Ok(match again {
        Some(r) if r.consumed_at.is_some() || r.state == QrState::Consumed => {
            QrExchangeConsumeError::AlreadyConsumed
        }
        Some(r) if r.expires_at <= now => QrExchangeConsumeError::Expired,
        _ => QrExchangeConsumeError::NotConfirmed,
    })
}

/// 登记 identity_device（归属不可变：已被他人登记则冲突，不抢归属）；空 device_id 跳过。
async fn adopt_exchange_device<E: QrExec + ?Sized>(
    exec: &E,
    scanned_by: &str,
    device_id: &str,
    platform: &str,
    label: &str,
    now: i64,
) -> std::result::Result<(), QrExchangeConsumeError> {
    if device_id.is_empty() {
        return Ok(());
    }
    match adopt_device_with(exec, scanned_by, device_id, platform, label, now).await {
        Ok(()) => Ok(()),
        Err(IdError::NotFound(_)) => Err(QrExchangeConsumeError::DeviceConflict),
        Err(other) => Err(QrExchangeConsumeError::Storage(other)),
    }
}

pub async fn consume_exchange_with_device<E: QrExec + ?Sized>(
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
    let row = load_exchange_row(exec, id, &select_sql).await?;

    if row.consumed_at.is_some() || row.state == QrState::Consumed {
        return Err(QrExchangeConsumeError::AlreadyConsumed);
    }
    if row.expires_at <= now {
        // 惰性把仍在活动态的票标过期；已消费/已拒绝不动。
        let _ = exec.exec(
            "UPDATE identity_qr SET state = 'expired' WHERE id = ?1 AND state IN ('pending','scanned','approved')",
            &[QrParam::Text(id.to_string())],
        ).await;
        return Err(QrExchangeConsumeError::Expired);
    }
    if row.state != QrState::Approved || row.scanned_by.is_empty() {
        return Err(QrExchangeConsumeError::NotConfirmed);
    }
    if !crate::ct_eq(row.pkce_hash.as_bytes(), digest(verifier).as_bytes()) {
        return Err(QrExchangeConsumeError::BadVerifier);
    }

    // 设备明细解析 + 归属采纳必须在 CAS 消费**之前**完成（#636 P1）：若设备已被
    // 其它账号登记，`adopt_exchange_device` 会返回 `DeviceConflict`；若先消费票据
    // 再采纳，合法已批票据会被永久置为 consumed 且不可回退。设备登记对同一
    // `scanned_by` 幂等；即便随后 CAS 输掉并发，登记的也是同一批准账号的设备，无害。
    let (device_id, platform, label) = resolve_exchange_device(&row, device);
    adopt_exchange_device(exec, &row.scanned_by, &device_id, &platform, &label, now).await?;

    // 原子抢占：只有 approved 且未消费的行能被更新（数据库条件更新，不靠内存）。
    let n = exec
        .exec(
            "UPDATE identity_qr SET state = 'consumed', consumed_at = ?2 WHERE id = ?1 AND state = 'approved' AND consumed_at IS NULL",
            &[QrParam::Text(id.to_string()), QrParam::Int(now)],
        )
        .await
        .map_err(QrExchangeConsumeError::from)?;
    if n != 1 {
        return Err(classify_cas_loss(exec, id, now, &select_sql).await?);
    }

    Ok(QrExchangeClaim {
        user_id: row.scanned_by,
        device_id,
        platform,
        label,
        ip_hint: row.ip_hint,
    })
}
