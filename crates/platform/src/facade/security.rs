//! 会话读权限、端到端加密/TOTP 与发送前内容审核闸门。

use crate::error::Result;
use crate::Platform;

/// Messaging 门面的会话读权限切片：消息落库前的最后一道授权。
pub trait ConversationAccess {
    /// 该用户能否读这个会话（直聊参与者 / 群成员 / 频道可见性）。
    fn may_read_conv(&self, user_id: &str, conv_id: &str) -> bool;

    /// 这个会话是否开启秘密聊天（决定字段脱敏与密钥协商路径）。
    fn is_secret_conv(&self, conv_id: &str) -> Result<bool>;
}

impl ConversationAccess for Platform {
    fn may_read_conv(&self, user_id: &str, conv_id: &str) -> bool {
        Platform::may_read_conv(self, user_id, conv_id)
    }

    fn is_secret_conv(&self, conv_id: &str) -> Result<bool> {
        Platform::is_secret_conv(self, conv_id)
    }
}

/// Governance 门面的端到端加密与权限切片。
pub trait AccountSecurity {
    fn set_secret_chat(
        &self,
        user_id: &str,
        conv_id: &str,
        enabled: bool,
        ttl_ms: u64,
    ) -> Result<crate::SecretState>;
    fn safety_number(&self, a: &str, b: &str) -> Result<String>;
    fn verify_peer(&self, user_id: &str, peer_id: &str, peer_identity: &str) -> Result<()>;
    fn verification_of(&self, user_id: &str, peer_id: &str) -> Result<Option<i64>>;
    fn effective_perms(&self, community: &str, user: &str) -> Result<Vec<&'static str>>;

    /// 该用户是否已开启 TOTP。
    fn totp_enabled(&self, user_id: &str) -> Result<bool>;

    /// 校验一次 TOTP 码（开启两步验证时的确认动作）。
    fn totp_confirm(&self, user_id: &str, code: &str) -> Result<()>;

    /// 关闭 TOTP，必须带当前有效码。
    fn totp_disable(&self, user_id: &str, code: &str) -> Result<()>;
}

impl AccountSecurity for Platform {
    fn set_secret_chat(
        &self,
        user_id: &str,
        conv_id: &str,
        enabled: bool,
        ttl_ms: u64,
    ) -> Result<crate::SecretState> {
        Platform::set_secret_chat(self, user_id, conv_id, enabled, ttl_ms)
    }

    fn safety_number(&self, a: &str, b: &str) -> Result<String> {
        Platform::safety_number(self, a, b)
    }

    fn verify_peer(&self, user_id: &str, peer_id: &str, peer_identity: &str) -> Result<()> {
        Platform::verify_peer(self, user_id, peer_id, peer_identity)
    }

    fn verification_of(&self, user_id: &str, peer_id: &str) -> Result<Option<i64>> {
        Platform::verification_of(self, user_id, peer_id)
    }

    fn effective_perms(&self, community: &str, user: &str) -> Result<Vec<&'static str>> {
        Platform::effective_perms(self, community, user)
    }

    fn totp_enabled(&self, user_id: &str) -> Result<bool> {
        Platform::totp_enabled(self, user_id)
    }

    fn totp_confirm(&self, user_id: &str, code: &str) -> Result<()> {
        Platform::totp_confirm(self, user_id, code)
    }

    fn totp_disable(&self, user_id: &str, code: &str) -> Result<()> {
        Platform::totp_disable(self, user_id, code)
    }
}

/// Governance 门面的发送闸门切片：秘密会话 TTL 与内容审核裁决。
pub trait GovernanceGate {
    fn secret_state(&self, conv_id: &str) -> Result<crate::SecretState>;
    fn moderate_for_send(
        &self,
        sender: &str,
        conv_id: &str,
        text: &str,
    ) -> Result<crate::SendVerdict>;
}

impl GovernanceGate for Platform {
    fn secret_state(&self, conv_id: &str) -> Result<crate::SecretState> {
        Platform::secret_state(self, conv_id)
    }

    fn moderate_for_send(
        &self,
        sender: &str,
        conv_id: &str,
        text: &str,
    ) -> Result<crate::SendVerdict> {
        Platform::moderate_for_send(self, sender, conv_id, text)
    }
}
