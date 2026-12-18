//! 预密钥包（PreKeyBundle）：线上 JSON 形状、身份绑定签名校验与结构校验。

use serde::{Deserialize, Serialize};
use vodozemac::Curve25519PublicKey;

use super::{CryptoError, Result};

/// The fetchable key bundle (`POST`/`GET /api/keys`). Keys are base64, matching
/// the Olm wire format so nothing has to be re-encoded per hop.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PreKeyBundle {
    pub user_id: String,
    /// Curve25519 identity key: establishes shared secrets.
    pub identity: String,
    /// Ed25519 identity key: for out-of-band verification (safety numbers).
    pub identity_signing: String,
    /// Unclaimed one-time prekeys.
    #[serde(default)]
    pub one_time_keys: Vec<String>,
    /// Signature (base64) for each entry of `one_time_keys`, same order.
    /// A claim pops one (key, signature) pair, so the subset a sender
    /// receives stays verifiable on its own.
    #[serde(default)]
    pub one_time_key_signatures: Vec<String>,
    /// Ed25519 signature (base64) by the owner's `identity_signing` key over
    /// `(user_id, identity)` — the binding that stops a zero-trust directory
    /// from swapping someone's identity key. A bundle without valid
    /// signatures is **rejected** by `Crypto::encrypt_dm`: "the server
    /// returned this key" is not evidence the key is the owner's.
    ///
    /// `#[serde(default)]` keeps old JSON parseable at the transport layer;
    /// verification still fails closed on the empty value.
    #[serde(default)]
    pub signature: String,
}

/// Length-prefixed field framing for signing inputs: no delimiter that could
/// appear inside a field, so no crafted (user_id, identity) pair can be
/// rearranged into another bundle's signing input.
fn push_field(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(&(s.len() as u64).to_be_bytes());
    buf.extend_from_slice(s.as_bytes());
}

/// Domain-separated signing input for a single one-time key.
pub(super) fn one_time_key_input(key: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity(24 + key.len());
    buf.extend_from_slice(b"wxlike-otk-v1");
    push_field(&mut buf, key);
    buf
}

impl PreKeyBundle {
    /// Canonical byte string covered by `signature`: user id + Curve25519
    /// identity key. The OTKs are covered individually (see
    /// [`PreKeyBundle::one_time_key_signatures`]) because a claim hands a
    /// sender only a subset of them.
    pub fn signing_input(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(96);
        buf.extend_from_slice(b"wxlike-prekey-bundle-v1");
        push_field(&mut buf, &self.user_id);
        push_field(&mut buf, &self.identity);
        buf
    }

    /// 验签并把包绑定到调用方请求的目标 `user_id`（issue #634 P0-1）。
    ///
    /// [`PreKeyBundle::verify_signature`] 只证明包由其自带的签名钥自签，
    /// 零信任密钥目录模型下恶意服务端仍可把**攻击者自己的合法签名包**返回给
    /// 发起方。这里额外要求包内 `user_id` 与请求的 `peer_user_id` 完全一致，
    /// 否则一律 [`CryptoError::UnverifiedBundle`]，绝不开始会话。
    pub fn verify_for_user(&self, expected_user_id: &str) -> Result<()> {
        self.verify_signature()?;
        if self.user_id != expected_user_id {
            return Err(CryptoError::UnverifiedBundle);
        }
        Ok(())
    }

    /// Fail-closed signature check: the identity binding must verify, and
    /// every one-time key must carry a valid signature by the same Ed25519
    /// key (this is what stops the directory from splicing a fresh-looking
    /// OTK onto someone else's identity). Empty/garbage signature, wrong key,
    /// length mismatch, or any tampered field ⇒ [`CryptoError::UnverifiedBundle`].
    pub fn verify_signature(&self) -> Result<()> {
        let signing = vodozemac::Ed25519PublicKey::from_base64(&self.identity_signing)
            .map_err(|e| CryptoError::BadKey(format!("identity_signing malformed: {e}")))?;
        let signature = vodozemac::Ed25519Signature::from_base64(&self.signature)
            .map_err(|_| CryptoError::UnverifiedBundle)?;
        signing
            .verify(&self.signing_input(), &signature)
            .map_err(|_| CryptoError::UnverifiedBundle)?;
        if self.one_time_keys.len() != self.one_time_key_signatures.len() {
            return Err(CryptoError::UnverifiedBundle);
        }
        for (key, sig) in self.one_time_keys.iter().zip(&self.one_time_key_signatures) {
            let sig = vodozemac::Ed25519Signature::from_base64(sig)
                .map_err(|_| CryptoError::UnverifiedBundle)?;
            signing
                .verify(&one_time_key_input(key), &sig)
                .map_err(|_| CryptoError::UnverifiedBundle)?;
        }
        Ok(())
    }

    /// Structural check: every Curve25519/Ed25519 field must decode to a real
    /// curve point. Keeps garbage out of the server-side directory so a
    /// poisoned bundle cannot make a user unreachable ("publishes keys nobody
    /// can start a session with").
    pub fn validate_shape(&self) -> Result<()> {
        parse_pub(&self.identity).map_err(|e| CryptoError::BadKey(format!("identity: {e}")))?;
        vodozemac::Ed25519PublicKey::from_base64(&self.identity_signing)
            .map_err(|e| CryptoError::BadKey(format!("identity_signing: {e}")))?;
        for (i, key) in self.one_time_keys.iter().enumerate() {
            parse_pub(key).map_err(|e| CryptoError::BadKey(format!("one_time_keys[{i}]: {e}")))?;
        }
        Ok(())
    }
}

pub(super) fn parse_pub(key: &str) -> Result<Curve25519PublicKey> {
    Curve25519PublicKey::from_base64(key).map_err(|e| CryptoError::BadKey(e.to_string()))
}
