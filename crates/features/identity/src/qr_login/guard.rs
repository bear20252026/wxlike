//! 公开绑定守卫：secret+PKCE 校验、幂等/冲突状态迁移与条件持久化。

use super::*;

pub(super) fn check_verifier(verifier: &str) -> Result<()> {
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
pub async fn bind_with<E: QrExec + ?Sized>(exec: &E, input: &QrBindInput<'_>) -> Result<()> {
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
    let row = load_with(exec, id, now).await?;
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
    ).await?;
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

/// 公开绑定凭据校验：PKCE verifier 形状 + 一次性 secret 非空（纯校验，不落库）。
fn validate_bind_credentials(verifier: &str, secret: &str) -> std::result::Result<(), QrBindError> {
    if check_verifier(verifier).is_err() {
        return Err(QrBindError::BadVerifier);
    }
    if secret.is_empty() {
        return Err(QrBindError::BadSecret);
    }
    Ok(())
}

/// 公开绑定读取到的票据行（列序对齐 `BIND_COLS`）。
struct BindRow {
    state_raw: String,
    secret_hash: String,
    pkce_hash: String,
    expires_at: i64,
    consumed_at: Option<i64>,
}

/// 读取公开绑定所需的票据行（secret/pkce/状态/过期/消费标记）；不存在 → 404。
async fn load_bind_row<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
) -> std::result::Result<BindRow, QrBindError> {
    const BIND_COLS: &str = "id, state, secret_hash, pkce_hash, expires_at, consumed_at";
    const BIND_KINDS: [QrKind; 6] = [
        QrKind::Text,
        QrKind::Text,
        QrKind::Text,
        QrKind::Text,
        QrKind::Int,
        QrKind::OptInt,
    ];
    exec.query(
        &format!("SELECT {BIND_COLS} FROM identity_qr WHERE id = ?1"),
        &[QrParam::Text(id.to_string())],
        &BIND_KINDS,
    )
    .await
    .map_err(QrBindError::from)?
    .map(|values| {
        let mut it = values.into_iter();
        let _id = take_text(&mut it)?;
        let state_raw = take_text(&mut it)?;
        let secret_hash = take_text(&mut it)?;
        let pkce_hash = take_text(&mut it)?;
        let expires_at = take_int(&mut it)?;
        let consumed_at = it
            .next()
            .ok_or(IdError::Corrupt("identity_qr.consumed_at.width"))?
            .into_opt_int()?;
        Ok::<_, IdError>(BindRow {
            state_raw,
            secret_hash,
            pkce_hash,
            expires_at,
            consumed_at,
        })
    })
    .transpose()
    .map_err(QrBindError::from)?
    .ok_or(QrBindError::NotFound)
}

/// 首次绑定的条件 UPDATE 持久化：仅 `pending` 且 `pkce_hash=''` 可抢占，n!=1 即冲突。
async fn persist_first_bind<E: QrExec + ?Sized>(
    exec: &E,
    id: &str,
    verifier: &str,
    device_id: &str,
    platform: &str,
    label: &str,
    ip_hint: &str,
) -> std::result::Result<(), QrBindError> {
    let n = exec
        .exec(
            "UPDATE identity_qr SET pkce_hash = ?2, device_id = ?3, platform = ?4, label = ?5, ip_hint = ?6 WHERE id = ?1 AND state = 'pending' AND pkce_hash = ''",
            &[
                QrParam::Text(id.to_string()),
                QrParam::Text(digest(verifier)),
                QrParam::Text(device_id.to_string()),
                QrParam::Text(platform.to_string()),
                QrParam::Text(label.to_string()),
                QrParam::Text(ip_hint.to_string()),
            ],
        )
        .await
        .map_err(QrBindError::from)?;
    if n != 1 {
        return Err(QrBindError::AlreadyBound);
    }
    Ok(())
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
pub async fn bind_with_secret_with<E: QrExec + ?Sized>(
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
    validate_bind_credentials(verifier, secret)?;
    let row = load_bind_row(exec, id).await?;
    let state = QrState::parse(&row.state_raw).map_err(QrBindError::from)?;

    if row.consumed_at.is_some() || state == QrState::Consumed {
        return Err(QrBindError::AlreadyConsumed);
    }
    if row.expires_at <= now
        && matches!(
            state,
            QrState::Pending | QrState::Scanned | QrState::Approved
        )
    {
        let _ = exec.exec(
            "UPDATE identity_qr SET state = 'expired' WHERE id = ?1 AND state IN ('pending','scanned','approved')",
            &[QrParam::Text(id.to_string())],
        ).await;
        return Err(QrBindError::Expired);
    }
    if !crate::ct_eq(row.secret_hash.as_bytes(), digest(secret).as_bytes()) {
        return Err(QrBindError::BadSecret);
    }

    if !row.pkce_hash.is_empty() {
        // 重复 bind：同一 verifier 幂等；不同 verifier 拒绝覆盖。
        if crate::ct_eq(row.pkce_hash.as_bytes(), digest(verifier).as_bytes()) {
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
    persist_first_bind(exec, id, verifier, device_id, platform, &label, ip_hint).await?;
    Ok(QrBindOutcome { newly_bound: true })
}
