//! 多设备信封（`EncryptedEnvelope`）：路由元数据校验与 `Crypto` 的信封密封/打开。

use serde::{Deserialize, Serialize};

use super::bundle::PreKeyBundle;
use super::{validate_device_id, Crypto, CryptoError, Result, Sealed};

// ---------------------------------------------------------------------------
// G02-03: 多设备信封（EncryptedEnvelope）
// ---------------------------------------------------------------------------

/// 信封格式版本。换字段语义就升版本，旧版本明确拒绝而不是猜。
pub const ENVELOPE_VERSION: u8 = 1;
/// 单条信封正文上限：256 KiB。超限直接拒绝，不让一条畸形消息吃满内存。
pub const ENVELOPE_MAX_BODY: usize = 256 * 1024;

/// 带**设备路由**的密封消息。
///
/// `Sealed` 只说"这是给某个 Olm 会话的密文"；多设备下服务端还要知道这条密文
/// 属于谁的哪台设备、基于哪一代设备密钥加密。信封把这些路由信息显式写出来，
/// 并且全部参与校验——服务端改任何一项都会让接收方解不开，而不是悄悄投递给
/// 另一台设备。
///
/// 不变量：
/// * 收件设备不匹配 → 拒绝（`Malformed`），不做"尽力投递"；
/// * `rotation_epoch` 与本地记录的代次不一致 → 拒绝，避免成员变更后拿旧代次
///   的会话继续发（那会让已退群的人仍能解）；
/// * 正文为空或超限 → 拒绝。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EncryptedEnvelope {
    pub v: u8,
    pub sender_user: String,
    pub sender_device: String,
    pub recipient_device: String,
    pub session_id: String,
    /// 群成员/设备集合的代次；单聊固定为 0。
    pub rotation_epoch: u64,
    pub sealed: Sealed,
}

impl EncryptedEnvelope {
    /// 结构校验（不含解密）。fail closed：任何异常都是 `Malformed`。
    pub fn validate(&self) -> Result<()> {
        if self.v != ENVELOPE_VERSION {
            return Err(CryptoError::Malformed);
        }
        if self.sender_user.is_empty() {
            return Err(CryptoError::Malformed);
        }
        // sender_device / recipient_device 都在 AEAD 之外、可被中继改写：
        // 严格校验字符集/长度/分隔符与控制字符，非法直接拒收，绝不回退旧裸 key
        // （issue #653 问题 5）。
        validate_device_id(&self.sender_device)?;
        validate_device_id(&self.recipient_device)?;
        if self.sealed.body.is_empty() || self.sealed.body.len() > ENVELOPE_MAX_BODY {
            return Err(CryptoError::Malformed);
        }
        Ok(())
    }

    /// 收件人校验：信封必须指名本设备，否则不投递。
    pub fn addressed_to(&self, device: &str) -> Result<()> {
        if self.recipient_device == device {
            Ok(())
        } else {
            Err(CryptoError::Malformed)
        }
    }

    /// 代次校验：成员/设备集合变更后必须换新会话，旧代次不再接受。
    pub fn check_epoch(&self, expected: u64) -> Result<()> {
        if self.rotation_epoch == expected {
            Ok(())
        } else {
            Err(CryptoError::Malformed)
        }
    }
}

impl Crypto {
    /// 给某台设备密封一条消息并打包成信封。
    ///
    /// `bundle` 只在**首次**建立会话时使用；之后传 `None` 走已有会话，
    /// 没有会话就是错误——绝不退化成明文。
    pub fn seal_envelope(
        &mut self,
        me: &str,
        my_device: &str,
        peer_user: &str,
        peer_device: &str,
        epoch: u64,
        bundle: Option<&PreKeyBundle>,
        plaintext: &[u8],
    ) -> Result<EncryptedEnvelope> {
        // 会话按 (peer_user, peer_device) 复合键隔离：忽略 peer_device 会让
        // 同一用户的多台设备共用一条 Olm 会话、互发时互相破坏（issue #634 P1-5）。
        let session_key = super::dm::device_session_key(peer_user, peer_device);
        let sealed = match bundle {
            Some(b) if !self.has_session_with(&session_key) => {
                self.encrypt_dm_keyed(&session_key, peer_user, b, plaintext)?
            }
            _ => self.encrypt_dm_existing_keyed(&session_key, plaintext)?,
        };
        let envelope = EncryptedEnvelope {
            v: ENVELOPE_VERSION,
            sender_user: me.to_string(),
            sender_device: my_device.to_string(),
            recipient_device: peer_device.to_string(),
            session_id: self.session_id_with(&session_key).unwrap_or_default(),
            rotation_epoch: epoch,
            sealed,
        };
        envelope.validate()?;
        Ok(envelope)
    }

    /// 打开一条信封。校验顺序：结构 → 收件设备 → 代次 → 身份绑定 → 解密。
    ///
    /// M-05：`sender_user` / `session_id` 这些路由元数据在 AEAD 之外，中继可以
    /// 随便改。所以这里不信任信封自报的身份，而是把它和调用方**已经认证过**
    /// 的 `peer_user` 绑定：
    /// * `sender_user` 必须等于 `peer_user`，否则拒绝——否则调用方按信封显示
    ///   "谁发的"，一条被改过 sender 的密文就会被算到别人头上；
    /// * 本地已有会话时，`session_id` 必须与本地会话一致，避免把别的会话的
    ///   密文塞进这条链上试解密。
    pub fn open_envelope(
        &mut self,
        my_device: &str,
        peer_user: &str,
        expected_epoch: u64,
        envelope: &EncryptedEnvelope,
    ) -> Result<Vec<u8>> {
        envelope.validate()?;
        envelope.addressed_to(my_device)?;
        envelope.check_epoch(expected_epoch)?;
        if envelope.sender_user != peer_user {
            return Err(CryptoError::Malformed);
        }
        // sender_device 在 AEAD 之外、可被中继改写，因此不能只信非空校验：
        // 用它组成 (peer_user, sender_device) 复合会话键，密文只能在对应设备
        // 的 Olm 会话上解开；设备不匹配时本地无会话/会话 id 不符，一律 fail-closed
        // （issue #634 P1-5）。
        let session_key = super::dm::device_session_key(peer_user, &envelope.sender_device);
        if let Some(local_session) = self.session_id_with(&session_key) {
            if envelope.session_id != local_session {
                return Err(CryptoError::Malformed);
            }
        }
        self.decrypt_dm_keyed(&session_key, &envelope.sealed)
    }
}
