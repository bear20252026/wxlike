//! 会话读权限、端到端加密/TOTP 与发送前内容审核闸门。

use crate::error::Result;
use crate::Platform;

/// Messaging 门面的会话读权限切片：消息落库前的最后一道授权。
#[async_trait::async_trait]
pub trait ConversationAccess {
    /// 该用户能否读这个会话（直聊参与者 / 群成员 / 频道可见性）。
    async fn may_read_conv(&self, user_id: &str, conv_id: &str) -> bool;

    /// 这个会话是否开启秘密聊天（决定字段脱敏与密钥协商路径）。
    async fn is_secret_conv(&self, conv_id: &str) -> Result<bool>;
}

#[async_trait::async_trait]
impl ConversationAccess for Platform {
    async fn may_read_conv(&self, user_id: &str, conv_id: &str) -> bool {
        Platform::may_read_conv(self, user_id, conv_id).await
    }

    async fn is_secret_conv(&self, conv_id: &str) -> Result<bool> {
        Platform::is_secret_conv(self, conv_id).await
    }
}

/// Governance 门面的端到端加密与权限切片。
#[async_trait::async_trait]
pub trait AccountSecurity {
    async fn set_secret_chat(
        &self,
        user_id: &str,
        conv_id: &str,
        enabled: bool,
        ttl_ms: u64,
    ) -> Result<crate::SecretState>;
    async fn safety_number(&self, a: &str, b: &str) -> Result<String>;
    async fn verify_peer(&self, user_id: &str, peer_id: &str, peer_identity: &str) -> Result<()>;
    async fn verification_of(&self, user_id: &str, peer_id: &str) -> Result<Option<i64>>;
    async fn effective_perms(&self, community: &str, user: &str) -> Result<Vec<&'static str>>;

    /// 该用户是否已开启 TOTP。
    async fn totp_enabled(&self, user_id: &str) -> Result<bool>;

    /// 校验一次 TOTP 码（开启两步验证时的确认动作）。
    async fn totp_confirm(&self, user_id: &str, code: &str) -> Result<()>;

    /// 关闭 TOTP，必须带当前有效码。
    async fn totp_disable(&self, user_id: &str, code: &str) -> Result<()>;
}

#[async_trait::async_trait]
impl AccountSecurity for Platform {
    async fn set_secret_chat(
        &self,
        user_id: &str,
        conv_id: &str,
        enabled: bool,
        ttl_ms: u64,
    ) -> Result<crate::SecretState> {
        Platform::set_secret_chat(self, user_id, conv_id, enabled, ttl_ms).await
    }

    async fn safety_number(&self, a: &str, b: &str) -> Result<String> {
        Platform::safety_number(self, a, b).await
    }

    async fn verify_peer(&self, user_id: &str, peer_id: &str, peer_identity: &str) -> Result<()> {
        Platform::verify_peer(self, user_id, peer_id, peer_identity).await
    }

    async fn verification_of(&self, user_id: &str, peer_id: &str) -> Result<Option<i64>> {
        Platform::verification_of(self, user_id, peer_id).await
    }

    async fn effective_perms(&self, community: &str, user: &str) -> Result<Vec<&'static str>> {
        Platform::effective_perms(self, community, user).await
    }

    async fn totp_enabled(&self, user_id: &str) -> Result<bool> {
        Platform::totp_enabled(self, user_id).await
    }

    async fn totp_confirm(&self, user_id: &str, code: &str) -> Result<()> {
        Platform::totp_confirm(self, user_id, code).await
    }

    async fn totp_disable(&self, user_id: &str, code: &str) -> Result<()> {
        Platform::totp_disable(self, user_id, code).await
    }
}

/// Governance 门面的发送闸门切片：秘密会话 TTL 与内容审核裁决。
#[async_trait::async_trait]
pub trait GovernanceGate {
    async fn secret_state(&self, conv_id: &str) -> Result<crate::SecretState>;
    async fn moderate_for_send(
        &self,
        sender: &str,
        conv_id: &str,
        text: &str,
    ) -> Result<crate::SendVerdict>;
}

#[async_trait::async_trait]
impl GovernanceGate for Platform {
    async fn secret_state(&self, conv_id: &str) -> Result<crate::SecretState> {
        Platform::secret_state(self, conv_id).await
    }

    async fn moderate_for_send(
        &self,
        sender: &str,
        conv_id: &str,
        text: &str,
    ) -> Result<crate::SendVerdict> {
        Platform::moderate_for_send(self, sender, conv_id, text).await
    }
}
