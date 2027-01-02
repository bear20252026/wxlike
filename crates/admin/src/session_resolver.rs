//! #683：管理面消费 #680 统一鉴权脊柱 [`wxlike_api::AdminSession`] 的解析端口。
//!
//! 凭据来源仍是 adminx 自己的账号/会话表（含平台签发后桥接的 admin 会话）与
//! 运维静态令牌；但解析结果必须明确标注 `Audience::Admin`，由
//! [`wxlike_api::AdminSession`] 提取器统一拒绝 `Audience::User` 凭据。
//! 这是"同一个会话权威、两条 HTTP 面各自提取器"的收口：嵌入式 admin 监听器
//! 不经公网 router，平台用户 token 也不能在这一面被当作 admin 会话使用。

use std::sync::Arc;

use wxlike_api::{Audience, AuthError, SessionInfo, SessionResolver};

use crate::accounts::AccountStore;
use crate::auth::{constant_time_eq, OPERATOR_ACTOR};

/// admin 本地账号会话 / 平台桥接会话 / 运维静态令牌 → `Audience::Admin`。
#[derive(Clone)]
pub struct AdminAccountSessions {
    accounts: AccountStore,
    operator_token: String,
}

impl AdminAccountSessions {
    pub fn new(accounts: AccountStore, operator_token: impl Into<String>) -> Self {
        Self {
            accounts,
            operator_token: operator_token.into(),
        }
    }
}

#[async_trait::async_trait]
impl SessionResolver for AdminAccountSessions {
    async fn resolve(&self, token: &str) -> Result<Option<SessionInfo>, AuthError> {
        if token.is_empty() {
            return Ok(None);
        }
        // 运维静态令牌没有"人"，但仍是管理面只读凭据：映射到固定操作者标识，
        // 后续 MFA/写权限闸门仍由 AdminAuth::writer() 拒绝它写。
        if !self.operator_token.is_empty() && constant_time_eq(token, &self.operator_token) {
            return Ok(Some(SessionInfo {
                user_id: OPERATOR_ACTOR.to_string(),
                audience: Audience::Admin,
            }));
        }
        match self.accounts.session(token).await {
            Ok(Some(session)) => Ok(Some(SessionInfo {
                user_id: session.account_id,
                audience: Audience::Admin,
            })),
            Ok(None) => Ok(None),
            Err(err) => {
                tracing::error!(error = %err, "admin session lookup failed");
                Err(AuthError::Backend(format!(
                    "admin session lookup failed: {err}"
                )))
            }
        }
    }
}

/// 组合根用的类型别名，避免调用方重复拼 trait object。
pub type SharedAdminSessionResolver = Arc<dyn SessionResolver>;
