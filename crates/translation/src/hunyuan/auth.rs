//! 匿名登录凭据缓存与并发登录去重。

use super::error::HunyuanError;
use super::transport::{HttpTransport, TransportErrorKind, USER_AGENT, X_SOURCE};
use super::{HunyuanProvider, DEFAULT_AUTH_TTL_MS, TOKEN_REFRESH_LEAD_MS};

/// 进程内凭据缓存（token 只存内存，不落盘、不打日志）。
#[derive(Clone, Debug)]
pub(super) struct AuthCache {
    pub(super) user_id: String,
    pub(super) token: String,
    pub(super) expires_at_ms: i64,
}

impl<T: HttpTransport> HunyuanProvider<T> {
    pub(super) fn cached_auth(&self) -> Option<AuthCache> {
        self.auth.lock().ok().and_then(|guard| guard.clone())
    }

    /// 取有效凭据；`force=true` 时跳过缓存直接重登。并发调用经 login_lock 去重。
    pub(super) fn ensure_auth(&self, force: bool) -> Result<AuthCache, HunyuanError> {
        if !force {
            if let Some(auth) = self.cached_auth() {
                if auth.expires_at_ms > (self.now_ms)() + TOKEN_REFRESH_LEAD_MS {
                    return Ok(auth);
                }
            }
        }
        let _guard = self
            .login_lock
            .lock()
            .map_err(|_| HunyuanError::internal())?;
        // 拿到锁后双重检查：可能前一个调用已经完成登录。
        if !force {
            if let Some(auth) = self.cached_auth() {
                if auth.expires_at_ms > (self.now_ms)() + TOKEN_REFRESH_LEAD_MS {
                    return Ok(auth);
                }
            }
        }
        self.login()
    }

    fn login(&self) -> Result<AuthCache, HunyuanError> {
        let body = serde_json::json!({"deviceId": self.device_id}).to_string();
        let headers = vec![
            ("accept", "application/json".to_string()),
            ("content-type", "application/json".to_string()),
            ("user-agent", USER_AGENT.to_string()),
            ("x-source", X_SOURCE.to_string()),
        ];
        let response = self
            .transport
            .post_json(&self.login_url(), &headers, body.as_bytes(), self.timeout)
            .map_err(|error| match error.kind {
                TransportErrorKind::Timeout => HunyuanError::timeout(),
                TransportErrorKind::Connect => HunyuanError::transport(),
            })?;
        if !(200..300).contains(&response.status) {
            return Err(HunyuanError::auth_failed());
        }
        let value: serde_json::Value =
            serde_json::from_slice(&response.body).map_err(|_| HunyuanError::bad_response())?;
        let user_id = value
            .get("userId")
            .or_else(|| value.get("user_id"))
            .and_then(|v| v.as_str())
            .ok_or_else(HunyuanError::bad_response)?;
        let token = value
            .get("token")
            .and_then(|v| v.as_str())
            .ok_or_else(HunyuanError::bad_response)?;
        let max_age = value
            .get("maxAge")
            .or_else(|| value.get("max_age"))
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let now = (self.now_ms)();
        let expires_at_ms = if max_age > 0 {
            now + max_age * 1000
        } else {
            now + DEFAULT_AUTH_TTL_MS
        };
        let auth = AuthCache {
            user_id: user_id.to_string(),
            token: token.to_string(),
            expires_at_ms,
        };
        *self.auth.lock().map_err(|_| HunyuanError::internal())? = Some(auth.clone());
        Ok(auth)
    }
}
