//! G09-04 E2EE 密钥协商端口与状态门。
//!
//! [`crate::e2ee::MediaKeyRing`] 是算法层（HKDF 派生、seal/open、指纹、轮换），
//! 但"成员之间如何协商并分发密钥、当前通话是否真的处于 E2EE"需要传输通道与状态。
//! 成员认证的私有密钥分发通道对应 REQ-G00-key-distribution，**尚未合入**。
//!
//! 本模块补：
//! * [`KeyDistributionPort`]：提议/分发/轮换/移除成员的端口；
//! * [`UnavailableKeyChannel`]：缺省实现，全部返回 [`KeyDistributionError::NotImplemented`]，
//!   不伪造密钥分发成功；
//! * [`E2eeGate`]：组合密钥环（算法）与分发通道（传输），只有两者都就绪才报告
//!   [`E2eeStatus::Active`]；否则如实报告 `Unavailable` 与原因，UI 不得展示
//!   "端到端加密已开启"的承诺。

use serde::{Deserialize, Serialize};

use crate::e2ee::MediaKeyRing;

/// E2EE 对外状态。`Active` 必须同时满足密钥环就绪与分发通道可用。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum E2eeStatus {
    /// 本端未建立密钥环（通话未要求 E2EE 或尚未初始化）。
    Disabled,
    /// 密钥协商进行中（提议已发出，等待成员密钥）。
    Negotiating,
    /// 密钥环与分发通道均就绪，可宣称 E2EE。
    Active,
    /// 要求 E2EE 但通道/密钥环缺失，明确不可用（不得降级成"假装加密"）。
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eeState {
    pub status: E2eeStatus,
    pub reason: Option<String>,
    pub epoch: u64,
    pub fingerprint: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KeyDistributionError {
    #[error("E2EE 密钥分发通道未实现（REQ-G00-key-distribution）：{0}")]
    NotImplemented(String),
    #[error("密钥协商失败：{0}")]
    NegotiationFailed(String),
    #[error("成员未授权参与密钥协商：{0}")]
    Unauthorized(String),
}

/// 成员认证私有密钥分发通道端口。真实实现由 G00 密钥通道/信令层注入。
pub trait KeyDistributionPort: Send + Sync {
    /// 通道是否已接入（无副作用探测）。
    fn is_available(&self) -> bool;
    /// 发起一次密钥协商，返回协商代次。
    fn propose(&self, call_id: &str, members: &[String]) -> Result<u64, KeyDistributionError>;
    /// 向单个成员分发密钥材料（成员认证通道）。
    fn distribute(
        &self,
        call_id: &str,
        epoch: u64,
        member: &str,
        key_material: &[u8],
    ) -> Result<(), KeyDistributionError>;
    /// 成员变化触发轮换，返回新代次。
    fn rotate(&self, call_id: &str, members: &[String]) -> Result<u64, KeyDistributionError>;
    /// 移除成员（退群/封禁）并使其旧密钥失效。
    fn remove_member(&self, call_id: &str, user: &str) -> Result<(), KeyDistributionError>;
}

/// 缺省密钥通道：REQ-G00 未合入前恒不可用，所有写操作明确 NOT_IMPLEMENTED。
#[derive(Debug, Default)]
pub struct UnavailableKeyChannel;

impl KeyDistributionPort for UnavailableKeyChannel {
    fn is_available(&self) -> bool {
        false
    }

    fn propose(&self, call_id: &str, _members: &[String]) -> Result<u64, KeyDistributionError> {
        Err(KeyDistributionError::NotImplemented(format!(
            "call={call_id}：成员认证密钥分发通道（REQ-G00-key-distribution）未合入，无法发起 E2EE 协商"
        )))
    }

    fn distribute(
        &self,
        call_id: &str,
        epoch: u64,
        member: &str,
        _key_material: &[u8],
    ) -> Result<(), KeyDistributionError> {
        Err(KeyDistributionError::NotImplemented(format!(
            "call={call_id} epoch={epoch} member={member}：密钥分发通道未合入"
        )))
    }

    fn rotate(&self, call_id: &str, _members: &[String]) -> Result<u64, KeyDistributionError> {
        Err(KeyDistributionError::NotImplemented(format!(
            "call={call_id}：密钥轮换通道未合入"
        )))
    }

    fn remove_member(&self, call_id: &str, user: &str) -> Result<(), KeyDistributionError> {
        Err(KeyDistributionError::NotImplemented(format!(
            "call={call_id} user={user}：密钥移除通道未合入"
        )))
    }
}

/// E2EE 状态门：组合算法密钥环与分发通道，向 UI/桥提供唯一可信状态。
pub struct E2eeGate {
    channel: Box<dyn KeyDistributionPort>,
    ring: Option<MediaKeyRing>,
    negotiating: bool,
}

impl E2eeGate {
    pub fn new(channel: Box<dyn KeyDistributionPort>, ring: Option<MediaKeyRing>) -> Self {
        Self {
            channel,
            ring,
            negotiating: false,
        }
    }

    /// 当前 E2EE 状态。判定顺序：
    /// 1. 无密钥环 → Disabled（通话未要求 E2EE）；
    /// 2. 密钥环在但分发通道不可用 → Unavailable（要求 E2EE 却无法协商，禁止宣称加密）；
    /// 3. 协商中 → Negotiating；
    /// 4. 两者就绪 → Active。
    pub fn report(&self) -> E2eeState {
        let Some(ring) = &self.ring else {
            return E2eeState {
                status: E2eeStatus::Disabled,
                reason: Some("本端未建立 E2EE 密钥环".into()),
                epoch: 0,
                fingerprint: None,
            };
        };
        let epoch = ring.epoch();
        let fingerprint = ring.fingerprint();
        if !self.channel.is_available() {
            return E2eeState {
                status: E2eeStatus::Unavailable,
                reason: Some(
                    "密钥分发通道（REQ-G00-key-distribution）未合入，无法完成成员间密钥协商；\
                     当前不得宣称端到端加密"
                        .into(),
                ),
                epoch,
                fingerprint: Some(fingerprint),
            };
        }
        if self.negotiating {
            return E2eeState {
                status: E2eeStatus::Negotiating,
                reason: Some("密钥协商进行中，等待成员密钥确认".into()),
                epoch,
                fingerprint: Some(fingerprint),
            };
        }
        E2eeState {
            status: E2eeStatus::Active,
            reason: None,
            epoch,
            fingerprint: Some(fingerprint),
        }
    }

    /// 发起协商：通道不可用时返回 NOT_IMPLEMENTED，不进入"协商中"假状态。
    pub fn negotiate(
        &mut self,
        call_id: &str,
        members: &[String],
    ) -> Result<u64, KeyDistributionError> {
        if self.ring.is_none() {
            return Err(KeyDistributionError::NegotiationFailed(
                "本端缺少 E2EE 密钥环".into(),
            ));
        }
        let epoch = self.channel.propose(call_id, members)?;
        self.negotiating = true;
        Ok(epoch)
    }

    /// 成员变化轮换。
    pub fn rotate(
        &mut self,
        call_id: &str,
        members: &[String],
    ) -> Result<u64, KeyDistributionError> {
        let epoch = self.channel.rotate(call_id, members)?;
        self.negotiating = true;
        Ok(epoch)
    }

    /// 协商完成（收到全部成员密钥）后由宿主调用，进入 Active 判定。
    pub fn mark_negotiated(&mut self) {
        self.negotiating = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_channel_is_honest() {
        let ch = UnavailableKeyChannel;
        assert!(!ch.is_available());
        assert!(matches!(
            ch.propose("c", &[]),
            Err(KeyDistributionError::NotImplemented(_))
        ));
        assert!(matches!(
            ch.rotate("c", &[]),
            Err(KeyDistributionError::NotImplemented(_))
        ));
    }

    #[test]
    fn gate_without_ring_is_disabled() {
        let gate = E2eeGate::new(Box::new(UnavailableKeyChannel), None);
        assert_eq!(gate.report().status, E2eeStatus::Disabled);
    }

    #[test]
    fn gate_with_ring_but_no_channel_is_unavailable_not_active() {
        let ring = MediaKeyRing::new(
            "call-1",
            1,
            [7u8; 32],
            ["alice".to_string(), "bob".to_string()],
        )
        .expect("key ring");
        let gate = E2eeGate::new(Box::new(UnavailableKeyChannel), Some(ring));
        let state = gate.report();
        assert_eq!(state.status, E2eeStatus::Unavailable);
        assert!(state.reason.is_some());
        assert_eq!(state.epoch, 1);
        assert!(state.fingerprint.is_some());
        // 通道不可用时 negotiate 必须失败，不进入假协商态。
        let mut gate = gate;
        assert!(matches!(
            gate.negotiate("call-1", &["alice".into(), "bob".into()]),
            Err(KeyDistributionError::NotImplemented(_))
        ));
        assert_eq!(gate.report().status, E2eeStatus::Unavailable);
    }
}
