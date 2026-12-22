//! 纯策略：1:1 秘密聊天的对端身份钥钉扎（peer identity pinning）。
//!
//! 本模块不依赖 vodozemac：调用方（`wxlike-core` 的 Olm 实现或 UI 宿主）负责
//! 从密钥材料取出规范 base64 身份串，这里只负责「首次钉扎、之后严格相等、
//! 不一致 fail-closed 且绝不覆盖旧钉扎」的状态机，以及可序列化/可恢复语义。
//!
//! 安全语义（issue #634 P1-5 / #653 问题 5）：
//! * 空串、超长或含非 base64 字符的候选身份一律拒绝；
//! * 已钉扎后入站身份必须与旧值**逐字节严格相等**，不一致即换钥/MITM，
//!   返回 [`IdentityPinError::Mismatch`]，旧钉扎保持不变；
//! * 恢复快照时对 `Some` 值重新校验，畸形快照 fail-closed，不静默放行。

use serde::{Deserialize, Serialize};

/// 身份钥字符串最大长度（字节）。Curve25519 公钥的标准 base64 为 44 字符，
/// 128 留足余量，同时阻止中继注入超长字符串制造无界状态。
pub const PEER_IDENTITY_MAX_LEN: usize = 128;

/// 身份钉扎策略错误。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdentityPinError {
    /// 候选身份为空、超长或含非法字符（控制字符/空白/非 base64 字母表）。
    #[error("非法的对端身份钥：{0}")]
    InvalidKey(String),
    /// 入站身份与已钉扎身份不一致（换钥/MITM）；旧钉扎必须保持不变。
    #[error("对端身份与已钉扎身份不一致（疑似换钥或中间人）")]
    Mismatch,
}

impl IdentityPinError {
    /// 构造一个带原因的非法身份错误。
    fn invalid(reason: impl Into<String>) -> Self {
        Self::InvalidKey(reason.into())
    }
}

/// 校验候选身份串：非空、有界、仅标准 base64 字母表（`A-Za-z0-9+/=`）。
///
/// # Errors
/// 空串、超过 [`PEER_IDENTITY_MAX_LEN`] 或含 base64 字母表之外的字符时返回
/// [`IdentityPinError::InvalidKey`]。
pub fn validate_peer_identity(identity: &str) -> Result<(), IdentityPinError> {
    if identity.is_empty() {
        return Err(IdentityPinError::invalid("空身份钥"));
    }
    if identity.len() > PEER_IDENTITY_MAX_LEN {
        return Err(IdentityPinError::invalid(format!(
            "身份钥超长：{} > {PEER_IDENTITY_MAX_LEN}",
            identity.len()
        )));
    }
    let charset_ok = identity
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=');
    if !charset_ok {
        return Err(IdentityPinError::invalid(
            "身份钥含非 base64 字符（控制字符/空白/分隔符均不允许）",
        ));
    }
    Ok(())
}

/// 对端身份钉扎状态。
///
/// 序列化形态就是 `Option<String>`（`#[serde(transparent)]`），与旧快照
/// `peer_identity: Option<String>` 的线格式完全兼容：`None` 表示尚未钉扎，
/// `Some(s)` 表示已钉扎的规范身份串。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PeerIdentityPin(Option<String>);

impl PeerIdentityPin {
    /// 构造一个尚未钉扎的空状态。
    #[must_use]
    pub fn new() -> Self {
        Self(None)
    }

    /// 从持久化快照恢复钉扎；`Some` 值必须通过严格校验，畸形即 fail-closed。
    ///
    /// # Errors
    /// 快照中的身份串为空/超长/含非法字符时返回 [`IdentityPinError::InvalidKey`]。
    pub fn restore(pinned: Option<String>) -> Result<Self, IdentityPinError> {
        match pinned {
            None => Ok(Self(None)),
            Some(value) => {
                validate_peer_identity(&value)?;
                Ok(Self(Some(value)))
            }
        }
    }

    /// 是否已钉扎。
    #[must_use]
    pub fn is_pinned(&self) -> bool {
        self.0.is_some()
    }

    /// 已钉扎的身份串；未钉扎时返回 `None`。
    #[must_use]
    pub fn pinned(&self) -> Option<&str> {
        self.0.as_deref()
    }

    /// 首次钉扎；已钉扎时要求候选与旧值**严格相等**（重复钉同一值幂等）。
    ///
    /// 候选畸形或与已有钉扎不一致时返回 `Err`，且**绝不覆盖**已有钉扎。
    ///
    /// # Errors
    /// * [`IdentityPinError::InvalidKey`]：候选身份未通过 [`validate_peer_identity`]；
    /// * [`IdentityPinError::Mismatch`]：已钉扎且候选与旧值不一致。
    pub fn pin(&mut self, identity: &str) -> Result<(), IdentityPinError> {
        validate_peer_identity(identity)?;
        match &self.0 {
            None => self.0 = Some(identity.to_string()),
            Some(existing) if existing == identity => {}
            Some(_) => return Err(IdentityPinError::Mismatch),
        }
        Ok(())
    }

    /// 只校验入站身份、不修改状态：未钉扎时放行（调用方随后可 [`Self::pin`]），
    /// 已钉扎时必须严格相等，否则返回 [`IdentityPinError::Mismatch`]。
    ///
    /// # Errors
    /// 候选畸形返回 [`IdentityPinError::InvalidKey`]；与已钉扎身份不一致返回
    /// [`IdentityPinError::Mismatch`]。
    pub fn verify(&self, incoming: &str) -> Result<(), IdentityPinError> {
        validate_peer_identity(incoming)?;
        match &self.0 {
            None => Ok(()),
            Some(pinned) if pinned == incoming => Ok(()),
            Some(_) => Err(IdentityPinError::Mismatch),
        }
    }

    /// 取出内部 `Option<String>`，用于快照序列化。
    #[must_use]
    pub fn into_option(self) -> Option<String> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_pin_then_strict_equality_is_idempotent() {
        let mut pin = PeerIdentityPin::new();
        assert!(!pin.is_pinned());
        assert_eq!(pin.pinned(), None);

        pin.pin("ABCdef123+/=").expect("首次钉扎合法身份");
        assert!(pin.is_pinned());
        assert_eq!(pin.pinned(), Some("ABCdef123+/="));

        // 重复钉同一值幂等。
        pin.pin("ABCdef123+/=").expect("重复钉同一身份应幂等");
        assert_eq!(pin.pinned(), Some("ABCdef123+/="));
    }

    #[test]
    fn mismatched_identity_is_rejected_and_never_overwrites() {
        let mut pin = PeerIdentityPin::new();
        let first = "c2FtZS1pZGVudGl0eQ==";
        let other = "b3RoZXItaWRlbnRpdHk=";
        pin.pin(first).expect("首次钉扎");
        let original = pin.pinned().map(str::to_string);

        let err = pin.pin(other).expect_err("换钥必须拒绝");
        assert_eq!(err, IdentityPinError::Mismatch);
        assert_eq!(
            pin.pinned().map(str::to_string),
            original,
            "旧钉扎不得被覆盖"
        );

        // verify 同样 fail-closed，且不修改状态。
        assert_eq!(pin.verify(other), Err(IdentityPinError::Mismatch));
        assert_eq!(pin.pinned().map(str::to_string), original);
        assert!(pin.verify(first).is_ok());
    }

    #[test]
    fn empty_malformed_and_oversize_candidates_are_rejected() {
        let mut pin = PeerIdentityPin::new();
        assert!(pin.pin("").is_err(), "空身份必须拒绝");
        assert!(pin.pin("a b").is_err(), "空白必须拒绝");
        assert!(pin.pin("a\u{1f}b").is_err(), "分隔符注入必须拒绝");
        assert!(pin.pin("café").is_err(), "非 ASCII 必须拒绝");
        assert!(pin.pin(&"x".repeat(PEER_IDENTITY_MAX_LEN + 1)).is_err());
        assert!(!pin.is_pinned(), "畸形候选不得完成首次钉扎");

        // 边界长度恰好允许。
        let exact = "x".repeat(PEER_IDENTITY_MAX_LEN);
        assert!(pin.pin(&exact).is_ok());
    }

    #[test]
    fn restore_validates_and_round_trips() {
        let restored =
            PeerIdentityPin::restore(Some("ABCdef123+/=".to_string())).expect("合法快照恢复");
        assert_eq!(restored.pinned(), Some("ABCdef123+/="));

        assert!(PeerIdentityPin::restore(None).unwrap().pinned().is_none());
        assert!(PeerIdentityPin::restore(Some(String::new())).is_err());
        assert!(PeerIdentityPin::restore(Some("bad identity".into())).is_err());

        // serde 线格式与旧 Option<String> 快照兼容。
        let pin = PeerIdentityPin::new();
        let json = serde_json::to_value(&pin).expect("序列化");
        assert_eq!(json, serde_json::Value::Null);
        let pin = PeerIdentityPin::restore(Some("k".into())).unwrap();
        let json = serde_json::to_value(&pin).expect("序列化");
        assert_eq!(json, serde_json::json!("k"));
        let back: PeerIdentityPin = serde_json::from_value(json).expect("反序列化");
        assert_eq!(back, pin);
    }
}
