//! 一台设备的 Olm 账户：预密钥库存、身份指纹、口令密封与重建。

use vodozemac::olm::{Account, AccountPickle};

use super::bundle::{one_time_key_input, PreKeyBundle};
use super::snapshot::{open_snapshot, seal_snapshot};
use super::{CryptoError, Result, PREKEY_BATCH, PREKEY_FLOOR};

/// One device's Olm account.
pub struct Device {
    pub(super) account: Account,
}

impl Device {
    pub fn new() -> Self {
        let mut account = Account::new();
        // Publish a first batch immediately: a fresh device must be
        // contactable without anyone having to ask it to top up first.
        account.generate_one_time_keys(PREKEY_BATCH);
        Self { account }
    }

    /// The bundle other users fetch to start a session with us.
    pub fn bundle(&self, user_id: &str) -> PreKeyBundle {
        self.bundle_limited(user_id, usize::MAX)
    }

    /// Same as [`Device::bundle`], publishing at most `max_otks` one-time keys.
    /// Exists so callers (and the drained-directory tests) can publish a thin
    /// bundle; signatures cover whichever keys are actually published.
    pub fn bundle_limited(&self, user_id: &str, max_otks: usize) -> PreKeyBundle {
        let keys = self.account.identity_keys();
        let otks: Vec<String> = self
            .account
            .one_time_keys()
            .values()
            .take(max_otks)
            .map(|k| k.to_base64())
            .collect();
        // Each OTK is signed on its own: a claim pops one (key, signature)
        // pair, and the subset must still verify standalone.
        let otk_sigs = otks
            .iter()
            .map(|k| self.account.sign(one_time_key_input(k)).to_base64())
            .collect();
        let mut bundle = PreKeyBundle {
            user_id: user_id.to_string(),
            identity: keys.curve25519.to_base64(),
            identity_signing: keys.ed25519.to_base64(),
            one_time_keys: otks,
            one_time_key_signatures: otk_sigs,
            signature: String::new(),
        };
        // The Ed25519 half of the account signs the identity binding.
        // `Account::sign` is Matrix's own device-key signing operation.
        bundle.signature = self.account.sign(bundle.signing_input()).to_base64();
        bundle
    }

    pub fn one_time_key_count(&self) -> usize {
        // The unpublished set is what we hand out; a key leaves it the moment
        // a peer's pre-key message consumes it, which is exactly the signal
        // to replenish. We never call `mark_keys_as_published` — in Matrix
        // that flags keys already synced to the server, a distinction our
        // key directory (`POST /api/keys`) does not need.
        self.account.one_time_keys().len()
    }

    /// Refills the one-time prekey stock when it runs low.
    ///
    /// Without this a busy account eventually publishes an empty bundle and
    /// every new peer's handshake is silently weaker (or fails outright).
    pub fn top_up_one_time_keys(&mut self) -> bool {
        if self.one_time_key_count() >= PREKEY_FLOOR {
            return false;
        }
        self.account.generate_one_time_keys(PREKEY_BATCH);
        true
    }

    pub fn identity_fingerprint(&self) -> String {
        self.account.identity_keys().curve25519.to_base64()
    }

    /// Human-comparable safety number over the Ed25519 signing key: the value
    /// two users compare out-of-band to confirm no MITM sits between them
    /// (the TOFU first-connect window in `docs/threat-model.md`). Grouped
    /// hex of SHA-256 over the public key, so a transcription error breaks the
    /// check instead of silently matching.
    pub fn safety_number(&self) -> String {
        use sha2::{Digest as _, Sha256};
        let keys = self.account.identity_keys();
        let digest = hex::encode(Sha256::digest(keys.ed25519.as_bytes()));
        digest
            .as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).unwrap_or_default().to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Rebuilds a device from a stored account pickle (restart / new process).
    pub fn from_account(account: Account) -> Self {
        Self { account }
    }

    /// 用口令派生密钥密封本设备的 Olm 账户（WXSC2）。
    ///
    /// 口令不落盘：盐与 Argon2id 参数随密文头存储，32 字节密钥只在内存里
    /// 从口令现算。旧 `seal_at_rest`（裸设备密钥）留给桌面端迁移期使用。
    pub fn seal_with_passphrase(&self, passphrase: &str) -> Result<Vec<u8>> {
        let plain = serde_json::to_vec(&self.account.pickle())
            .map_err(|e| CryptoError::Snapshot(e.to_string()))?;
        seal_snapshot(passphrase, &plain)
    }

    /// [`Device::seal_with_passphrase`] 的逆操作。
    ///
    /// 口令错 → [`CryptoError::WrongPassphrase`]；文件被改/截断/旧 WXSC1
    /// → [`CryptoError::CorruptedSnapshot`]（消息里注明具体原因）。
    pub fn open_with_passphrase(passphrase: &str, blob: &[u8]) -> Result<Self> {
        let plain = open_snapshot(passphrase, blob)?;
        let pickle: AccountPickle = serde_json::from_slice(&plain)
            .map_err(|e| CryptoError::CorruptedSnapshot(e.to_string()))?;
        Ok(Self::from_account(Account::from_pickle(pickle)))
    }
}

impl Default for Device {
    fn default() -> Self {
        Self::new()
    }
}
