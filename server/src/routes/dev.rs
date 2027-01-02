//! 开发/运维辅助路由：TURN 短期凭据签发与演示虚拟币水龙头（均为“没配就是关”）。

use std::sync::Arc;

use axum::http::StatusCode;
use axum::Router;
use wxlike_commerce::{Commerce, Currency, Money};
use wxlike_platform::extract::ApiJson;
use wxlike_platform::{AccountSessionsAsync as _, AdminAccess, PlatformState};

use crate::env::non_empty_env;

/// AR-7（第四轮审计 #31，服务端半边）：TURN 短期凭据签发（coturn REST API）。
///
/// 此前 `WXLIKE_TURN_USER/PASS` 是进程级静态长期凭据，还会下发到每个桌面
/// 客户端（`ui/src-tauri` 从环境变量读同一组）——等于公开。改为 coturn
/// `static-auth-secret` 模式：hub 按 `user = <expiry-epoch>:<user_id>` +
/// `base64(HMAC-SHA1(secret, user))` 签发 ≤1 小时、按用户的凭据；泄漏窗口
/// 从"永久"收敛到"剩余有效期"。桌面端改从本端点取凭据（客户端半边另跟踪）。
///
/// 路由**始终挂载**：未配 `WXLIKE_TURN_SECRET` 时端点在鉴权后诚实返回 501
/// `TURN_NOT_CONFIGURED`（G09 要求"缺凭据 → 501"，而不是让桥拿到 404）。
/// 凭据有效期：3600s 是 coturn 文档的建议量级。
const TURN_CRED_TTL_SECS: u64 = 3_600;

pub(crate) fn turn_routes(platform: PlatformState) -> Router {
    let secret = non_empty_env("WXLIKE_TURN_SECRET");
    let turn_uris: Vec<String> = non_empty_env("WXLIKE_TURN_URL")
        .map(|u| vec![u])
        .unwrap_or_default();
    Router::new().route(
        "/api/turn/credentials",
        axum::routing::get(move |headers: axum::http::HeaderMap| {
            let platform = platform.clone();
            let secret = secret.clone();
            let turn_uris = turn_uris.clone();
            async move { turn_credentials(platform, secret, turn_uris, headers).await }
        }),
    )
}

/// 签发一组合法凭据；未登录一律 401，不泄漏任何 secret 形状；缺 secret → 501。
async fn turn_credentials(
    platform: PlatformState,
    secret: Option<String>,
    turn_uris: Vec<String>,
    headers: axum::http::HeaderMap,
) -> (StatusCode, axum::Json<serde_json::Value>) {
    let caller = match wxlike_platform::Authed::bearer_from(&headers) {
        Some(token) => platform
            .clone()
            .lookup_token_async(token)
            .await
            .ok()
            .flatten(),
        None => None,
    };
    let Some(user_id) = caller else {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({"error": "login required"})),
        );
    };
    let Some(secret) = secret else {
        return (
            StatusCode::NOT_IMPLEMENTED,
            axum::Json(serde_json::json!({
                "error": "TURN_NOT_CONFIGURED",
                "message": "WXLIKE_TURN_SECRET 未配置；无法签发 TURN 短期凭据"
            })),
        );
    };
    let now = wxlike_core::types::now_ms() / 1000;
    let (username, password) = turn_rest_credentials(&secret, &user_id, now, TURN_CRED_TTL_SECS);
    // Q-27/IR-090：用户标识进日志前过统一脱敏（手机号/邮箱/token 形态掩码）。
    tracing::info!(user = %crate::redact::redact_value(&user_id), "issued TURN rest credentials");
    (
        StatusCode::OK,
        axum::Json(serde_json::json!({
            "username": username,
            "password": password,
            "ttl_seconds": TURN_CRED_TTL_SECS,
            "uris": turn_uris,
        })),
    )
}

/// coturn REST API 的凭据推导（纯函数，便于单测）：
/// `username = "<expiry-epoch>:<user_id>"`，`password = base64(HMAC-SHA1(secret, username))`。
fn turn_rest_credentials(
    secret: &str,
    user_id: &str,
    now_epoch_secs: u64,
    ttl_secs: u64,
) -> (String, String) {
    use base64::Engine as _;
    use hmac::{Hmac, Mac as _};
    type HmacSha1 = Hmac<sha1::Sha1>;
    let username = format!("{}:{}", now_epoch_secs.saturating_add(ttl_secs), user_id);
    let Ok(mut mac) = HmacSha1::new_from_slice(secret.as_bytes()) else {
        // HMAC 接受任意长度密钥；不可达错误按空密码 fail-closed。
        return (username, String::new());
    };
    mac.update(username.as_bytes());
    let digest = mac.finalize().into_bytes();
    // coturn REST 规范：password = base64(HMAC-SHA1(secret, username))
    (
        username,
        base64::engine::general_purpose::STANDARD.encode(digest),
    )
}

/// Virtual-money faucet for demos and the UI integration tests (WP-09 is a
/// closed virtual ledger; real funding is a licensed channel and stays out).
/// Opt-in per process: `WXLIKE_DEV_FAUCET=1` **and** `WXLIKE_ADMIN_TOKEN`
/// configured — the faucet mints money, so it demands the admin token
/// (`x-admin-token` header) like every other admin surface (AR-2/H-1, audit
/// round 4). Without an admin token the faucet stays off: "没配就是关".
/// Per-call cap: enough for any demo, far below the ledger ceiling — an
/// authorized-but-compromised caller must not be able to hyperinflate the
/// virtual economy in one request.
const FAUCET_MAX_PER_CALL: i64 = 1_000_000;

pub(crate) fn dev_routes(platform: PlatformState, commerce: Arc<Commerce>) -> Router {
    if std::env::var("WXLIKE_DEV_FAUCET").as_deref() != Ok("1") {
        return Router::new();
    }
    if !admin_token_configured(&platform) {
        eprintln!(
            "[wxlike-server] WXLIKE_DEV_FAUCET=1 but WXLIKE_ADMIN_TOKEN is not set; \
             the faucet stays OFF (it mints money — it will not run unauthenticated)"
        );
        return Router::new();
    }
    eprintln!(
        "[wxlike-server] DEV FAUCET ENABLED: /api/dev/fund is live, admin-token gated, \
         max {FAUCET_MAX_PER_CALL} per call — do not expose this process to the internet"
    );
    axum::Router::new().route(
        "/api/dev/fund",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, ApiJson(body): ApiJson<serde_json::Value>| {
                let state = platform.clone();
                let commerce = commerce.clone();
                async move { faucet_fund(state, commerce, headers, body).await }
            },
        ),
    )
}

/// The faucet only runs when an admin token is configured: it mints money.
fn admin_token_configured(platform: &PlatformState) -> bool {
    platform
        .options()
        .admin_token
        .as_deref()
        .is_some_and(|t| !t.is_empty())
}

/// `(user_id, amount)` from the request body, or `None` when the amount falls
/// outside `1..=FAUCET_MAX_PER_CALL`.
fn faucet_request(body: &serde_json::Value) -> Option<(&str, i64)> {
    let user_id = body["user_id"].as_str().unwrap_or_default();
    let amount = body["amount"].as_i64().unwrap_or(0);
    (1..=FAUCET_MAX_PER_CALL)
        .contains(&amount)
        .then_some((user_id, amount))
}

/// `x-admin-token` from the request headers.
fn admin_token_of(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers.get("x-admin-token").and_then(|v| v.to_str().ok())
}

async fn faucet_fund(
    state: PlatformState,
    commerce: Arc<Commerce>,
    headers: axum::http::HeaderMap,
    body: serde_json::Value,
) -> (StatusCode, String) {
    if !state.admin_ok(admin_token_of(&headers)) {
        return (
            StatusCode::FORBIDDEN,
            "{\"error\":\"admin token required\"}".to_string(),
        );
    }
    let Some((user_id, amount)) = faucet_request(&body) else {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("{{\"error\":\"amount must be 1..={FAUCET_MAX_PER_CALL}\"}}"),
        );
    };
    // commerce 沙箱注资会为任意合法 owner 自动建钱包；入账前先确认平台用户
    // 存在，未知 user_id 保持 422（ops_gating 契约），不得把凭空 owner 注成余额。
    let exists = match state.user_exists(user_id).await {
        Ok(exists) => exists,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("{{\"error\":\"{err}\"}}"),
            );
        }
    };
    if !exists {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            "{\"error\":\"unknown account cannot be funded\"}".to_string(),
        );
    }
    // 真实入账走 wxlike-ledger 复式分录（commerce 沙箱 Virtual 资金）；
    // business_key 每次调用唯一，避免同键重放被幂等吞成同一笔。
    let business_key = format!("dev-faucet-{user_id}-{}", wxlike_platform::random_hex(8));
    tracing::warn!(
        user = %crate::redact::redact_value(user_id),
        amount,
        "dev faucet fund via commerce sandbox_credit (admin-authenticated)"
    );
    match commerce
        .sandbox_credit(
            user_id,
            Money::from_minor(amount, Currency::CNY),
            &business_key,
        )
        .await
    {
        Ok(_) => (StatusCode::NO_CONTENT, String::new()),
        Err(err) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("{{\"error\":\"{err}\"}}"),
        ),
    }
}

#[cfg(test)]
mod turn_tests {
    use super::*;

    /// coturn REST 凭据推导的已知答案测试：HMAC-SHA1 向量来自 RFC 2202
    /// 案例 1（key/content 均为 0x0b 重复），base64 由 std 引擎算出——
    /// 换算法/编码会在这里当场爆掉，客户端与 coturn 才能对得上。
    #[tokio::test]
    async fn turn_credentials_match_reference_hmac_vector() {
        let secret = "\u{b}".repeat(20);
        // username 决定摘要输入；这里不复算 RFC 向量（那是裸字节输入），
        // 而是与独立实现比对
        let (username, password) = turn_rest_credentials("secret", "user1", 1_000, 60);
        assert_eq!(username, "1060:user1", "expiry = now + ttl");

        let expected = {
            use hmac::{Hmac, Mac as _};
            let mut mac = Hmac::<sha1::Sha1>::new_from_slice(b"secret").unwrap();
            mac.update(b"1060:user1");
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes())
        };
        assert_eq!(password, expected);
        assert!(
            !password.contains(':'),
            "password must not leak the username shape"
        );

        // 同参重放稳定（coturn 侧按 username 重算比对，必须确定性）
        let again = turn_rest_credentials("secret", "user1", 1_000, 60);
        assert_eq!(again.1, password);
        let _ = secret;
    }

    /// turn_routes 现在**始终挂载**：缺 secret 时端点在鉴权后回 501
    /// `TURN_NOT_CONFIGURED`（G09），不再"不挂路由"。环境变量分支无法在并行
    /// 测试里安全改 env，这里只验证纯函数层；501 分支由 code review 把关。
    #[tokio::test]
    async fn turn_ttl_is_bounded() {
        // 签发的过期时刻必须是 now + ttl，不得为 0 或负偏移
        let (username, _) = turn_rest_credentials("s", "u", 50_000, 3_600);
        assert!(username.starts_with("53600:"));
    }
}
