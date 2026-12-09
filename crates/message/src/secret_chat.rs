//! 秘密聊天桌面域（G03 桌面三块之三：秘密聊天）。
//!
//! 诚实口径（任务硬要求）：
//! * **没有真实 E2EE 会话密钥协商通道**：本模块只定义 [`SecretKeyAgreementPort`]
//!   adapter trait，缺省实现 [`NotImplementedAgreement`] 对 propose/accept/rotate
//!   一律返回 [`SecretError::NotImplemented`]，**绝不返回伪造的会话密钥或
//!   `active` 状态**。`wxlike-core::e2ee` 里有密码学原语，但"原语存在"不等于
//!   "协商/传输通道已接通"；在桥侧 action 与服务端密钥交换路由接通前，秘密聊天
//!   入口必须如实显示"尚未接入"。
//! * **阅后即焚**：[`SecretBurnRegistry`] 是进程内存计时器，[`EphemeralSecretStore`]
//!   只在内存持有秘密消息明文，到期/退出即 drop；**不写 `local_history_message`
//!   或任何消息库表**，密钥与明文都不落盘。
//! * **截图/转发禁用标记**：[`SecretPolicy`] 是产品侧强制标记，UI 据此禁用入口；
//!   原生截图拦截/转发闸门待平台能力接入，当前 `enforcement` 如实标为 UI 级。
//! * **退出即清**：[`SecretChatService::exit_clear`] 清空全部内存计时器与明文。

use std::collections::HashMap;
use std::sync::Mutex;

use thiserror::Error;

/// 秘密聊天域错误。
#[derive(Debug, Error)]
pub enum SecretError {
    /// 真实协商通道未接入（adapter 显式拒绝），不是参数错误。
    #[error("秘密聊天密钥协商通道未接入：{0}")]
    NotImplemented(String),
    #[error("秘密会话状态非法：{0}")]
    InvalidState(String),
    #[error("阅后即焚 TTL 不合法：{0}")]
    InvalidTtl(String),
    #[error("秘密会话不存在：{0}")]
    NotFound(String),
}

pub type SecretResult<T> = Result<T, SecretError>;

/// 会话密钥协商端口（adapter trait）。
///
/// 真实实现需要：服务端密钥交换路由 + 端到端加密传输适配器 + 设备身份校验。
/// 在它们落地前，唯一允许的实现是 [`NotImplementedAgreement`]。
pub trait SecretKeyAgreementPort: Send + Sync {
    /// 发起协商：返回提案（proposal_id）。未接入时必须 Err，不得返回假提案。
    fn propose(&self, conv_id: &str, peer_user_id: &str) -> SecretResult<AgreementProposal>;
    /// 接受对方提案并产出会话密钥句柄。未接入时必须 Err。
    fn accept(&self, proposal_id: &str, conv_id: &str) -> SecretResult<SessionKeyHandle>;
    /// 查询协商状态。未接入时返回 `unavailable` 状态而非 `active`。
    fn status(&self, conv_id: &str) -> SecretResult<SecretSessionStatus>;
    /// 轮换会话密钥。未接入时必须 Err。
    fn rotate(&self, conv_id: &str) -> SecretResult<SessionKeyHandle>;
}

/// 协商提案（未接入时 `state="unavailable"`，仅用于错误上下文，不代表成功）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgreementProposal {
    pub proposal_id: String,
    pub conv_id: String,
    pub peer_user_id: String,
    pub state: String,
    pub reason: String,
}

/// 会话密钥句柄。未接入时 `state="unavailable"`，`key` 字段刻意不存在——
/// 任何情况下都不在这里编造密钥字节。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionKeyHandle {
    pub conv_id: String,
    pub epoch: u64,
    pub state: String,
    pub reason: String,
}

/// 秘密会话状态投影。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretSessionStatus {
    pub conv_id: String,
    pub enabled: bool,
    /// `unavailable`（协商通道未接入）| `negotiating` | `active`。
    pub agreement: String,
    pub reason: String,
    pub ttl_ms: u64,
    pub policy: SecretPolicy,
}

/// 秘密聊天产品策略标记（UI 与桥共同遵守；原生强制待平台接入）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SecretPolicy {
    /// 禁止截图（UI 级标记；原生截图拦截未接入前不宣称系统级阻止）。
    pub screenshot_blocked: bool,
    /// 禁止转发。
    pub forward_disabled: bool,
    /// 禁止复制明文。
    pub copy_disabled: bool,
    /// 退出应用即清空内存秘密消息与计时器。
    pub exit_clear: bool,
    /// 阅后即焚（读取后按 TTL 计时销毁）。
    pub burn_after_read: bool,
}

impl Default for SecretPolicy {
    fn default() -> Self {
        Self {
            screenshot_blocked: true,
            forward_disabled: true,
            copy_disabled: true,
            exit_clear: true,
            burn_after_read: true,
        }
    }
}

/// 诚实 adapter：无真实 E2EE 通道，所有协商方法显式 NOT_IMPLEMENTED。
///
/// 这是任务要求的 "adapter + NOT_IMPLEMENTED，不伪造加密"：调用方拿到的是
/// 可展示的中文原因，而不是一个假装协商成功的句柄。
#[derive(Debug, Default)]
pub struct NotImplementedAgreement;

impl SecretKeyAgreementPort for NotImplementedAgreement {
    fn propose(&self, conv_id: &str, _peer_user_id: &str) -> SecretResult<AgreementProposal> {
        Err(SecretError::NotImplemented(format!(
            "会话 {conv_id} 的密钥协商通道尚未接入（无真实 E2EE 传输适配器）；不会伪造密钥或加密成功"
        )))
    }

    fn accept(&self, _proposal_id: &str, conv_id: &str) -> SecretResult<SessionKeyHandle> {
        Err(SecretError::NotImplemented(format!(
            "会话 {conv_id} 的密钥接受通道尚未接入；不会伪造会话密钥"
        )))
    }

    fn status(&self, conv_id: &str) -> SecretResult<SecretSessionStatus> {
        Ok(SecretSessionStatus {
            conv_id: conv_id.to_string(),
            enabled: false,
            agreement: "unavailable".to_string(),
            reason: "桌面桥尚未接入真实 E2EE 会话密钥协商通道；当前仅提供阅后即焚计时与策略标记"
                .to_string(),
            ttl_ms: 0,
            policy: SecretPolicy::default(),
        })
    }

    fn rotate(&self, conv_id: &str) -> SecretResult<SessionKeyHandle> {
        Err(SecretError::NotImplemented(format!(
            "会话 {conv_id} 的密钥轮换通道尚未接入"
        )))
    }
}

/// 阅后即焚计时器条目（只存 id 与时间，不存明文）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BurnEntry {
    pub conv_id: String,
    pub msg_id: String,
    pub ttl_ms: u64,
    pub armed_at_ms: u64,
    pub burn_at_ms: u64,
    pub state: BurnState,
}

/// 计时器状态机：Armed（已计时）→ Burning（到期，等待销毁信号）→ Destroyed。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BurnState {
    Armed,
    Burning,
    Destroyed,
}

/// 阅后即焚内存计时器注册表（进程内，不持久化）。
#[derive(Debug, Default)]
pub struct SecretBurnRegistry {
    entries: Mutex<HashMap<String, BurnEntry>>,
}

fn burn_key(conv_id: &str, msg_id: &str) -> String {
    format!("{conv_id}\u{1}{msg_id}")
}

impl SecretBurnRegistry {
    /// 武装一条消息的销毁计时。TTL 合法区间 1 秒 ~ 7 天。幂等：同消息重复武装
    /// 以最新 TTL/时间覆盖（重新计时）。
    pub fn arm(
        &self,
        conv_id: &str,
        msg_id: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> SecretResult<BurnEntry> {
        if msg_id.trim().is_empty() || conv_id.trim().is_empty() {
            return Err(SecretError::InvalidState("缺少 conv_id/msg_id".into()));
        }
        if !(1_000..=7 * 24 * 3600 * 1000).contains(&ttl_ms) {
            return Err(SecretError::InvalidTtl(
                "阅后即焚 TTL 必须在 1 秒到 7 天之间".into(),
            ));
        }
        let entry = BurnEntry {
            conv_id: conv_id.to_string(),
            msg_id: msg_id.to_string(),
            ttl_ms,
            armed_at_ms: now_ms,
            burn_at_ms: now_ms + ttl_ms,
            state: BurnState::Armed,
        };
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.insert(burn_key(conv_id, msg_id), entry.clone());
        Ok(entry)
    }

    /// 到期扫描：把到期条目置为 Burning 并返回（调用方据此从内存消息库移除明文）。
    /// 已 Burning 的条目不重复返回。
    pub fn tick(&self, now_ms: u64) -> Vec<BurnEntry> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut due = Vec::new();
        for entry in entries.values_mut() {
            if entry.state == BurnState::Armed && entry.burn_at_ms <= now_ms {
                entry.state = BurnState::Burning;
                due.push(entry.clone());
            }
        }
        due
    }

    /// 确认销毁：从注册表移除并返回是否存在。
    pub fn confirm_destroyed(&self, conv_id: &str, msg_id: &str) -> bool {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.remove(&burn_key(conv_id, msg_id)).is_some()
    }

    /// 清空某会话的全部计时器（退出会话/禁用秘密聊天）。返回清除条数。
    pub fn clear_conv(&self, conv_id: &str) -> usize {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = entries.len();
        entries.retain(|k, _| !k.starts_with(&format!("{conv_id}\u{1}")));
        before - entries.len()
    }

    /// 退出应用：清空全部计时器。
    pub fn exit_clear(&self) -> usize {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = entries.len();
        entries.clear();
        n
    }

    pub fn active_count(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

/// 仅存于内存的秘密消息明文（阅后即焚）。**绝不落盘**。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EphemeralSecretMessage {
    pub conv_id: String,
    pub msg_id: String,
    pub plaintext: String,
    pub armed_at_ms: u64,
    pub burn_at_ms: u64,
    pub ttl_ms: u64,
}

/// 进程内秘密消息库：到期 drop 明文，退出即清空。
#[derive(Debug, Default)]
pub struct EphemeralSecretStore {
    messages: Mutex<HashMap<String, EphemeralSecretMessage>>,
}

impl EphemeralSecretStore {
    /// 放入一条秘密消息并武装计时（ttl_ms 合法区间同 [`SecretBurnRegistry::arm`]）。
    pub fn put(
        &self,
        conv_id: &str,
        msg_id: &str,
        plaintext: String,
        ttl_ms: u64,
        now_ms: u64,
    ) -> SecretResult<EphemeralSecretMessage> {
        if plaintext.is_empty() {
            return Err(SecretError::InvalidState("秘密消息明文不能为空".into()));
        }
        if !(1_000..=7 * 24 * 3600 * 1000).contains(&ttl_ms) {
            return Err(SecretError::InvalidTtl("TTL 必须在 1 秒到 7 天之间".into()));
        }
        let msg = EphemeralSecretMessage {
            conv_id: conv_id.to_string(),
            msg_id: msg_id.to_string(),
            plaintext,
            armed_at_ms: now_ms,
            burn_at_ms: now_ms + ttl_ms,
            ttl_ms,
        };
        let mut messages = self
            .messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        messages.insert(msg_id.to_string(), msg.clone());
        Ok(msg)
    }

    /// 读取一条消息（不改变计时；"阅后"武装由调用方在首次展示时调 [`Self::arm_read`]）。
    pub fn get(&self, msg_id: &str) -> Option<EphemeralSecretMessage> {
        self.messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(msg_id)
            .cloned()
    }

    /// 首次阅读：把销毁时间压到 now+ttl（阅后即焚）。返回更新后的消息。
    pub fn arm_read(&self, msg_id: &str, now_ms: u64) -> SecretResult<EphemeralSecretMessage> {
        let mut messages = self
            .messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let msg = messages
            .get_mut(msg_id)
            .ok_or_else(|| SecretError::NotFound(msg_id.to_string()))?;
        msg.armed_at_ms = now_ms;
        msg.burn_at_ms = now_ms + msg.ttl_ms;
        Ok(msg.clone())
    }

    /// 到期清理：drop 所有 burn_at <= now 的明文，返回被销毁的 msg_id 列表。
    pub fn expire(&self, now_ms: u64) -> Vec<String> {
        let mut messages = self
            .messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut expired = Vec::new();
        messages.retain(|id, msg| {
            if msg.burn_at_ms <= now_ms {
                expired.push(id.clone());
                false
            } else {
                true
            }
        });
        expired
    }

    pub fn clear_conv(&self, conv_id: &str) -> usize {
        let mut messages = self
            .messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = messages.len();
        messages.retain(|_, m| m.conv_id != conv_id);
        before - messages.len()
    }

    pub fn exit_clear(&self) -> usize {
        let mut messages = self
            .messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = messages.len();
        messages.clear();
        n
    }

    pub fn len(&self) -> usize {
        self.messages
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 秘密聊天桌面服务门面：组合协商 adapter、计时器与内存消息库。
///
/// 协商通道未接入时 `enable`  fail-closed 返回 [`SecretError::NotImplemented`]，
/// 但本地策略/计时/退出清理仍可真实工作（不伪造加密）。
pub struct SecretChatService {
    agreement: Box<dyn SecretKeyAgreementPort>,
    pub burns: SecretBurnRegistry,
    pub ephemeral: EphemeralSecretStore,
}

impl Default for SecretChatService {
    fn default() -> Self {
        Self::new(Box::new(NotImplementedAgreement))
    }
}

impl SecretChatService {
    pub fn new(agreement: Box<dyn SecretKeyAgreementPort>) -> Self {
        Self {
            agreement,
            burns: SecretBurnRegistry::default(),
            ephemeral: EphemeralSecretStore::default(),
        }
    }

    /// 启用秘密聊天：协商通道未接入时显式失败，绝不返回假 enabled。
    pub fn enable(&self, conv_id: &str, peer_user_id: &str) -> SecretResult<SecretSessionStatus> {
        // 先尝试真实协商；NotImplemented 直接向上传播（fail-closed）。
        let _proposal = self.agreement.propose(conv_id, peer_user_id)?;
        self.agreement.status(conv_id)
    }

    pub fn status(&self, conv_id: &str) -> SecretResult<SecretSessionStatus> {
        self.agreement.status(conv_id)
    }

    /// 禁用/退出某会话：清该会话计时器与内存明文（本地清理，不碰消息库）。
    pub fn disable_conv(&self, conv_id: &str) -> SecretResult<u64> {
        let burns = self.burns.clear_conv(conv_id) as u64;
        let messages = self.ephemeral.clear_conv(conv_id) as u64;
        Ok(burns + messages)
    }

    /// 退出应用：清空全部秘密内存状态。
    pub fn exit_clear(&self) -> u64 {
        let burns = self.burns.exit_clear() as u64;
        let messages = self.ephemeral.exit_clear() as u64;
        burns + messages
    }

    /// 到期扫描：返回应销毁的消息 id（计时器 + 内存明文双清理）。
    pub fn tick(&self, now_ms: u64) -> Vec<String> {
        let due = self.burns.tick(now_ms);
        let mut destroyed: Vec<String> = due.iter().map(|e| e.msg_id.clone()).collect();
        destroyed.extend(self.ephemeral.expire(now_ms));
        for id in &destroyed {
            self.burns.confirm_destroyed(
                // 计时器 key 需要 conv_id；到期条目里有，逐个确认。
                &due.iter()
                    .find(|e| &e.msg_id == id)
                    .map(|e| e.conv_id.as_str())
                    .unwrap_or(""),
                id,
            );
        }
        destroyed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agreement_is_honestly_not_implemented() {
        let adapter = NotImplementedAgreement;
        assert!(matches!(
            adapter.propose("c-1", "u-2"),
            Err(SecretError::NotImplemented(_))
        ));
        assert!(matches!(
            adapter.accept("p-1", "c-1"),
            Err(SecretError::NotImplemented(_))
        ));
        assert!(matches!(
            adapter.rotate("c-1"),
            Err(SecretError::NotImplemented(_))
        ));
        let status = adapter.status("c-1").unwrap();
        assert_eq!(status.agreement, "unavailable");
        assert!(!status.enabled);
        assert!(status.policy.forward_disabled);
    }

    #[test]
    fn burn_timer_arms_then_expires_and_is_confirmed() {
        let registry = SecretBurnRegistry::default();
        let entry = registry.arm("c-1", "m-1", 1_000, 1_000_000).unwrap();
        assert_eq!(entry.burn_at_ms, 1_001_000);
        assert!(registry.tick(1_000_500).is_empty());
        let due = registry.tick(1_001_000);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].state, BurnState::Burning);
        assert!(registry.confirm_destroyed("c-1", "m-1"));
        assert_eq!(registry.active_count(), 0);
    }

    #[test]
    fn burn_ttl_rejects_out_of_range() {
        let registry = SecretBurnRegistry::default();
        assert!(matches!(
            registry.arm("c-1", "m", 500, 0),
            Err(SecretError::InvalidTtl(_))
        ));
        assert!(matches!(
            registry.arm("c-1", "m", 8 * 24 * 3600 * 1000, 0),
            Err(SecretError::InvalidTtl(_))
        ));
    }

    #[test]
    fn ephemeral_messages_are_dropped_on_expiry_and_exit() {
        let store = EphemeralSecretStore::default();
        store
            .put("c-1", "m-1", "secret".to_string(), 1_000, 1_000)
            .unwrap();
        assert_eq!(store.len(), 1);
        let expired = store.expire(2_000);
        assert_eq!(expired, vec!["m-1"]);
        assert!(store.is_empty());

        store
            .put("c-1", "m-2", "secret2".to_string(), 60_000, 1_000)
            .unwrap();
        assert_eq!(store.exit_clear(), 1);
        assert!(store.is_empty());
    }

    #[test]
    fn service_enable_fails_closed_and_exit_clears() {
        let service = SecretChatService::default();
        assert!(matches!(
            service.enable("c-1", "u-2"),
            Err(SecretError::NotImplemented(_))
        ));
        service
            .ephemeral
            .put("c-1", "m-1", "x".to_string(), 60_000, 0)
            .unwrap();
        assert_eq!(service.exit_clear(), 1);
    }
}
