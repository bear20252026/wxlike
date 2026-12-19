//! Credentials: PBKDF2-HMAC-SHA256 password hashing and Bearer auth.
//!
//! Passwords are never stored or compared in plaintext: per-user random salt,
//! a round count of at least 100_000 PBKDF2 rounds (persisted per user so it
//! can be raised later without breaking existing logins), and constant-time
//! digest comparison.

use axum::extract::FromRequestParts;
use axum::http::header;
use axum::http::request::Parts;
use axum::http::StatusCode;
use rand::RngCore as _;
use sha2::Sha256;

use crate::error::{ApiError, PlatformError, Result};
use crate::Platform;

/// Legacy-verify floor for PBKDF2 accounts (AR-3/H-3, audit round 4).
/// OWASP 2023 baseline for PBKDF2-HMAC-SHA256. New registrations hash with
/// argon2id (`security.rs`); this constant only governs verification of
/// pre-argon2 rows that recorded `pw_rounds <= 0` — and the transparent
/// login upgrade rewrites those to argon2id on first success anyway.
pub const DEFAULT_ROUNDS: u32 = 600_000;
pub const TOKEN_BYTES: usize = 32;
const SALT_BYTES: usize = 16;
const DIGEST_BYTES: usize = 32;

/// AR-3/H-2 (audit round 4): what the `sessions.token` column actually
/// stores. The token is 32 random bytes, so a plain SHA-256 digest is the
/// right lookup key (no slow hash needed); a leaked DB file — backups,
/// snapshots, container volumes — then no longer contains usable bearer
/// credentials. Raw tokens exist only in the client and in memory.
pub fn token_digest(token: &str) -> String {
    wxlike_core::msgmeta::sha256_hex(token.as_bytes())
}

/// URL-safe-ish random hex of `n` bytes of entropy.
pub fn random_hex(n: usize) -> String {
    let mut buf = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

fn derive(password: &str, salt_hex: &str, rounds: u32) -> Result<[u8; DIGEST_BYTES]> {
    let salt =
        hex::decode(salt_hex).map_err(|_| PlatformError::BadInput("stored salt is malformed"))?;
    Ok(pbkdf2::pbkdf2_hmac_array::<Sha256, DIGEST_BYTES>(
        password.as_bytes(),
        &salt,
        rounds,
    ))
}

/// Returns `(salt_hex, hash_hex)` for a fresh password.
pub fn hash_password(password: &str, rounds: u32) -> Result<(String, String)> {
    let rounds = if rounds == 0 { DEFAULT_ROUNDS } else { rounds };
    let salt = random_hex(SALT_BYTES);
    let digest = derive(password, &salt, rounds)?;
    Ok((salt, hex::encode(digest)))
}

/// Constant-time verification: equal-length compare without early exit.
pub fn verify_password(
    password: &str,
    salt_hex: &str,
    expected_hex: &str,
    rounds: u32,
) -> Result<bool> {
    let expected = hex::decode(expected_hex).unwrap_or_default();
    if expected.len() != DIGEST_BYTES {
        return Ok(false);
    }
    let digest = derive(password, salt_hex, rounds)?;
    let diff = digest
        .iter()
        .zip(expected.iter())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b));
    Ok(diff == 0)
}

/// Authenticated caller, produced by the `Authorization: Bearer <token>` check.
/// Every write endpoint and `/api/me` extracts this, so an unauthenticated
/// request cannot reach business logic.
pub struct Authed {
    pub user_id: String,
    pub token: String,
}

impl Authed {
    /// 从 `Authorization: Bearer <token>` 里取令牌。
    ///
    /// 解析规则只有一份，在 [`wxlike_types::Bearer`]（RFC 6750 §2.1：
    /// scheme 大小写不敏感、分隔符是任意空白、头值两端 OWS 不算凭据）。
    /// 这里只做"从 HeaderMap 里把头值取出来"这一步——各服务的错误类型
    /// 不同，拒绝形状由调用方自己定。
    pub fn bearer_from(headers: &axum::http::HeaderMap) -> Option<&str> {
        let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
        wxlike_types::Bearer::parse(raw).map(wxlike_types::Bearer::token)
    }
}

impl FromRequestParts<std::sync::Arc<Platform>> for Authed {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &std::sync::Arc<Platform>,
    ) -> std::result::Result<Self, Self::Rejection> {
        let Some(token) = Self::bearer_from(&parts.headers) else {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "missing bearer token",
            ));
        };
        let token = token.to_string();
        let token_for_task = token.clone();
        let found = crate::db::offload(state, move |p| p.lookup_token(&token_for_task))
            .await
            .map_err(|_| {
                ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "session lookup failed")
            })?;
        match found {
            Some(user_id) => Ok(Authed { user_id, token }),
            None => Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "invalid or expired token",
            )),
        }
    }
}

/// 可选会话提取器：带有效 Bearer → `Some(Authed)`；缺失 / 过期 / 非法 → `None`
/// （**不**拒绝请求）。
///
/// 用于"权限判定层决定匿名可见性"的端点（S-01/IR-071 的 profile 读面）：
/// 匿名不被提取器挡在门外，而是进入域层 `crate::Platform::profile_view`
/// 拿到统一的 401/最小投影，避免 handler 里散落 `if let Some(authed)`。
/// 与强制 [`Authed`] 的区别：写端点和 `/api/me` 仍用 `Authed`（缺凭据即 401）。
pub struct OptionalAuthed(pub Option<Authed>);

impl FromRequestParts<std::sync::Arc<Platform>> for OptionalAuthed {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &std::sync::Arc<Platform>,
    ) -> std::result::Result<Self, Self::Rejection> {
        let Some(token) = Authed::bearer_from(&parts.headers) else {
            return Ok(OptionalAuthed(None));
        };
        let token = token.to_string();
        // 闭包按 move 捕获一份用于查会话；外层 `token` 还要用于构造 Authed。
        let token_for_lookup = token.clone();
        let found = crate::db::offload(state, move |p| p.lookup_token(&token_for_lookup)).await;
        let actor = found
            .ok()
            .flatten()
            .map(|user_id| Authed { user_id, token });
        Ok(OptionalAuthed(actor))
    }
}

/// #245: admin-surface authentication as an extractor, not a line in
/// the handler body. Axum runs extractors in parameter order, so
/// putting `AdminAuth` before any `ApiJson` body extractor makes the
/// token check happen first: an unauthenticated caller gets 403 and
/// learns nothing about the body contract (field names, action enums),
/// instead of a 422 that enumerates it. The actor rides along because
/// every admin handler needs it for the audit trail anyway.
///
/// # 信任边界（#636 P2：仅文档说明，不引入不存在的校验）
///
/// 本提取器的授权凭据是**静态** `x-admin-token`（[`Platform::admin_ok`]）。
/// `actor` 来自可选请求头 `x-admin-actor`，**只用于审计署名**：在静态 token
/// 契约下平台无法密码学验证该头背后的账号身份，[`sanitize_admin_actor`] 只做
/// 输入形状闸（去空白、限长、拒绝控制字符，防 CRLF/换行注入审计日志），它
/// **不是身份认证**。任何持有静态 token 的调用方都能设置任意合法格式的署名；
/// 真正的“署名不可伪造”需要按账号签发的签名管理员凭据（identity 域 Admin
/// audience 会话，见 [`AdminAuthSession`] 与 G14）。因此 `actor` 不得用于授权
/// 决策，只可写入审计日志。
pub struct AdminAuth {
    pub actor: String,
}

/// G02-09 治理面（identity_admin）的操作者凭证提取器：`x-admin-token` 头 =
/// identity 域签发的 **Admin audience 会话令牌**（与 `AdminAuth` 的静态密钥是
/// 两套口径，互不通用）。这里只做**提取**，不校验令牌——校验在域函数内的
/// `authenticate_operator`（`session::authenticate(.., Audience::Admin)`，服务端
/// 二次鉴权，失败即 401/403）。缺头/空值立即 401：不给调用方任何 body 契约
/// 的探测面（与 `AdminAuth` 同一理由）。
pub struct AdminAuthSession {
    pub token: String,
}

impl FromRequestParts<std::sync::Arc<Platform>> for AdminAuthSession {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &std::sync::Arc<Platform>,
    ) -> std::result::Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get("x-admin-token")
            .and_then(|v| v.to_str().ok())
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "operator token required"))?;
        Ok(AdminAuthSession { token })
    }
}

impl FromRequestParts<std::sync::Arc<Platform>> for AdminAuth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &std::sync::Arc<Platform>,
    ) -> std::result::Result<Self, Self::Rejection> {
        let presented = parts
            .headers
            .get("x-admin-token")
            .and_then(|v| v.to_str().ok());
        if !state.admin_ok(presented) {
            return Err(PlatformError::AdminRequired.into());
        }
        // `x-admin-actor` 只用于审计留痕、不参与授权（授权凭据是上面的静态
        // `x-admin-token`）。它由可信后台 adminx 在 MFA 核验后转发；平台侧无法
        // 密码学验证其身份，因此这里至少做输入形状闸（#636 P1）：去空白、限长、
        // 拒绝控制字符（防 CRLF/换行注入审计日志），非法值直接 400，不把任意
        // 字节写进审计。持有静态 token 者仍可设置任意合法格式的署名；真正的
        // 署名不可伪造需要按账号签发的签名管理员凭据（G14 后续）。
        let actor = match parts
            .headers
            .get("x-admin-actor")
            .and_then(|v| v.to_str().ok())
        {
            Some(raw) => sanitize_admin_actor(raw)?,
            None => "admin".to_string(),
        };
        Ok(AdminAuth { actor })
    }
}

/// 审计署名 `x-admin-actor` 的长度上限（与 adminx 账号名口径一致，≤64 字符）。
const ADMIN_ACTOR_MAX_CHARS: usize = 64;

/// 清洗管理员审计署名：空白/缺失回退 `"admin"`；超长或含控制字符 → 400。
fn sanitize_admin_actor(raw: &str) -> std::result::Result<String, ApiError> {
    let actor = raw.trim();
    if actor.is_empty() {
        return Ok("admin".to_string());
    }
    if actor.chars().count() > ADMIN_ACTOR_MAX_CHARS || actor.chars().any(char::is_control) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid admin actor",
        ));
    }
    Ok(actor.to_string())
}

#[cfg(test)]
mod tests {
    use super::sanitize_admin_actor;

    #[test]
    fn sanitize_admin_actor_defaults_trims_and_rejects_bad_shapes() {
        assert!(matches!(sanitize_admin_actor("   "), Ok(actor) if actor == "admin"));
        assert!(matches!(sanitize_admin_actor("  ops-1  "), Ok(actor) if actor == "ops-1"));
        assert!(sanitize_admin_actor("ops\nforger").is_err());
        assert!(sanitize_admin_actor(&"a".repeat(65)).is_err());
        assert!(sanitize_admin_actor(&"a".repeat(64)).is_ok());
    }
}
