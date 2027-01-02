//! 生产用的会话解析端口：media 与 service-catalog 两个挂载点共用一份。
//!
//! #680 PR-A：实现共享鉴权脊柱 `wxlike_api::SessionResolver`。DB 错误不再被吞成
//! `Ok(None)`（旧实现把 `lookup_token` 错误折叠成“未登录”，会让后端故障误返回 401），
//! 而是记录日志后返回 `Err(AuthError::Backend)`，由提取器 / HTTP 层映射为 503。

use wxlike_api::{Audience, AuthError, SessionInfo, SessionResolver};
use wxlike_platform::{AccountSessions, PlatformState};

/// 包着平台的 `sessions` 表，没有任何“临时放行”分支。
pub struct PlatformSessions(PlatformState);

impl PlatformSessions {
    pub fn new(platform: PlatformState) -> Self {
        Self(platform)
    }
}

#[async_trait::async_trait]
impl SessionResolver for PlatformSessions {
    async fn resolve(&self, token: &str) -> Result<Option<SessionInfo>, AuthError> {
        match AccountSessions::lookup_token(self.0.as_ref(), token).await {
            Ok(Some(user_id)) => Ok(Some(SessionInfo {
                user_id,
                audience: Audience::User,
            })),
            Ok(None) => Ok(None),
            Err(err) => {
                tracing::error!(error = %err, "lookup_token failed");
                Err(AuthError::Backend(format!("session lookup failed: {err}")))
            }
        }
    }
}
