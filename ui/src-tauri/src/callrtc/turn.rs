//! TURN 中继凭据：coturn REST 拉取、进程内缓存、到期刷新与 UDP URI 解析。
//!
//! 仅服务于同模块树内的 [`super::transport`]；`RelayCfg` 等公开类型仍由
//! `callrtc` 根模块暴露，本文件不扩大公开面。

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use wxlike_rtc::ice::TurnConfig;

use super::RelayCfg;

/// TURN 短期凭据（coturn REST）。只活在内存里：不写盘、不进日志。
#[derive(Clone)]
pub(super) struct TurnCredentials {
    username: String,
    password: String,
    uris: Vec<String>,
    pub(super) expires_at: Instant,
}

/// 到期前这个窗口内重新取一次凭据（合同要求 5 分钟）。
const TURN_REFRESH_WINDOW: Duration = Duration::from_secs(300);
const TURN_CRED_TIMEOUT: Duration = Duration::from_secs(5);
const TURN_DEFAULT_PORT: u16 = 3478;

/// 进程内凭据缓存：同一登录态复用，换账号/换服务端自然失配。
struct TurnCache {
    base: String,
    token: String,
    credentials: TurnCredentials,
}

static TURN_CACHE: Mutex<Option<TurnCache>> = Mutex::new(None);

fn turn_credentials_url(base: &str) -> String {
    format!("{}/api/turn/credentials", base.trim_end_matches('/'))
}

/// 服务端 `GET /api/turn/credentials` 的响应语义：
/// * 200 → 凭据；
/// * **501 + `error=TURN_NOT_CONFIGURED`** → 路由始终挂载但没配
///   `WXLIKE_TURN_SECRET`（`server/src/routes/dev.rs` 的 G09 契约："缺凭据 → 501，
///   而不是让桥拿到 404"），调用方走直连降级；
/// * 404 → 兼容更早的服务端（那时未配置即不挂路由），同样走直连降级。
fn parse_turn_credentials(
    status: u16,
    body: &serde_json::Value,
) -> Result<Option<TurnCredentials>, String> {
    if status == 404 || (status == 501 && body["error"] == "TURN_NOT_CONFIGURED") {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(format!("TURN 凭据接口返回 HTTP {status}"));
    }
    let username = body["username"].as_str().unwrap_or_default();
    let password = body["password"].as_str().unwrap_or_default();
    if username.is_empty() || password.is_empty() {
        return Err("TURN 凭据响应缺少 username/password".into());
    }
    let ttl_seconds = body["ttl_seconds"]
        .as_u64()
        .filter(|ttl| *ttl > 0)
        .unwrap_or(3_600);
    let uris = body["uris"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Ok(Some(TurnCredentials {
        username: username.to_string(),
        password: password.to_string(),
        uris,
        expires_at: Instant::now() + Duration::from_secs(ttl_seconds),
    }))
}

fn fetch_turn_credentials(cfg: &RelayCfg) -> Result<Option<TurnCredentials>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TURN_CRED_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let mut resp = agent
        .get(&turn_credentials_url(&cfg.base))
        .header("Authorization", format!("Bearer {}", cfg.token))
        .call()
        .map_err(|e| format!("TURN 凭据请求失败: {e}"))?;
    let status = resp.status().as_u16();
    let body = if (200..300).contains(&status) {
        resp.body_mut()
            .read_json()
            .unwrap_or(serde_json::Value::Null)
    } else {
        serde_json::Value::Null
    };
    parse_turn_credentials(status, &body)
}

pub(super) fn needs_refresh(expires_at: Instant, now: Instant) -> bool {
    expires_at <= now + TURN_REFRESH_WINDOW
}

/// 内存缓存 + 到期前 5 分钟重取。404（未配置）不缓存，下次通话再问一次。
pub(super) fn turn_credentials(cfg: &RelayCfg) -> Result<Option<TurnCredentials>, String> {
    let now = Instant::now();
    {
        let cache = TURN_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = cache.as_ref() {
            if hit.base == cfg.base
                && hit.token == cfg.token
                && !needs_refresh(hit.credentials.expires_at, now)
            {
                return Ok(Some(hit.credentials.clone()));
            }
        }
    }
    let fetched = fetch_turn_credentials(cfg)?;
    let mut cache = TURN_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    *cache = fetched.as_ref().map(|credentials| TurnCache {
        base: cfg.base.clone(),
        token: cfg.token.clone(),
        credentials: credentials.clone(),
    });
    Ok(fetched)
}

/// 服务端可能给多个 URI；这里只认 UDP 的 `turn:`（TurnClient 不支持 TLS/TCP）。
pub(super) fn turn_config_from(creds: &TurnCredentials) -> Option<TurnConfig> {
    for uri in &creds.uris {
        let Some(rest) = uri.strip_prefix("turn:") else {
            continue;
        };
        let (authority, query) = match rest.split_once('?') {
            Some((a, q)) => (a, Some(q)),
            None => (rest, None),
        };
        if query.is_some_and(|q| q.split('&').any(|kv| kv == "transport=tcp")) {
            continue;
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => match port.parse::<u16>() {
                Ok(port) => (host.to_string(), port),
                Err(_) => continue,
            },
            None => (authority.to_string(), TURN_DEFAULT_PORT),
        };
        if host.is_empty() {
            continue;
        }
        return Some(TurnConfig {
            host,
            port,
            user: creds.username.clone(),
            password: creds.password.clone(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creds(uris: &[&str]) -> TurnCredentials {
        TurnCredentials {
            username: "1700003600:u1".into(),
            password: "c2VjcmV0".into(),
            uris: uris.iter().map(|u| (*u).to_string()).collect(),
            expires_at: Instant::now() + Duration::from_secs(3_600),
        }
    }

    #[test]
    fn refresh_window_is_five_minutes() {
        let now = Instant::now();
        assert!(needs_refresh(now + Duration::from_secs(299), now));
        assert!(!needs_refresh(now + Duration::from_secs(301), now));
    }

    #[test]
    fn missing_turn_secret_degrades_to_direct() {
        // 服务端现行契约：路由挂载但没配 secret → 501 + 稳定码 TURN_NOT_CONFIGURED。
        assert!(
            parse_turn_credentials(
                501,
                &serde_json::json!({"error": "TURN_NOT_CONFIGURED", "message": "..."})
            )
            .unwrap()
            .is_none()
        );
        // 更早的服务端不挂路由，返回 404：同样降级，不算错误。
        assert!(parse_turn_credentials(404, &serde_json::Value::Null)
            .unwrap()
            .is_none());
        // 其它 5xx 仍然如实报错，不能被当成"没配"吞掉。
        assert!(parse_turn_credentials(500, &serde_json::json!({})).is_err());
        assert!(parse_turn_credentials(501, &serde_json::json!({"error": "OTHER"})).is_err());
        let configured_without_uri = parse_turn_credentials(
            200,
            &serde_json::json!({
                "username": "1:u", "password": "p", "ttl_seconds": 3600, "uris": []
            }),
        )
        .unwrap()
        .unwrap();
        assert!(turn_config_from(&configured_without_uri).is_none());
    }

    #[test]
    fn parses_coturn_rest_credentials() {
        let body = serde_json::json!({
            "username": "1700003600:u1",
            "password": "c2VjcmV0",
            "ttl_seconds": 3600,
            "uris": ["turn:relay.example.com:3478"]
        });
        let parsed = parse_turn_credentials(200, &body).unwrap().unwrap();
        assert_eq!(parsed.username, "1700003600:u1");
        assert_eq!(parsed.password, "c2VjcmV0");
        let cfg = turn_config_from(&parsed).unwrap();
        assert_eq!(cfg.host, "relay.example.com");
        assert_eq!(cfg.port, 3478);
        assert_eq!(cfg.user, "1700003600:u1");
    }

    #[test]
    fn only_udp_turn_uris_are_used() {
        let cfg = turn_config_from(&creds(&[
            "turns:relay.example.com:5349",
            "turn:relay.example.com:3478?transport=tcp",
            "turn:relay.example.com:3478?transport=udp",
        ]))
        .unwrap();
        assert_eq!(cfg.host, "relay.example.com");
        assert_eq!(cfg.port, 3478);
    }

    #[test]
    fn rejects_malformed_or_failed_responses() {
        assert!(parse_turn_credentials(500, &serde_json::Value::Null).is_err());
        assert!(
            parse_turn_credentials(200, &serde_json::json!({"username": "", "password": ""}))
                .is_err()
        );
    }
}
