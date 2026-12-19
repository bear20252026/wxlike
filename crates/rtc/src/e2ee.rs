//! G09-04 端到端媒体加密（SFU 不可解密）。
//!
//! DTLS-SRTP 只保护"客户端 ↔ SFU"这一段；SFU 本身能看到明文。本模块把
//! 加密上移到媒体帧：发送端用**只有房间成员知道**的群密钥派生每发送者
//! 子密钥，SFU 只转发密文。
//!
//! 设计要点：
//!
//! * **密钥派发不在服务端**：群密钥走 G02/G03 的端到端消息层；SFU 只广播
//!   "代次变了"，不接触密钥字节。
//! * **退房轮换**：成员集合变化时客户端安装新代次 + 新群密钥；被移除者
//!   没有新密钥，旧代次帧也因 `epoch` 不匹配被拒绝。
//! * **防重放**：每发送者 128 帧滑动窗口；AAD 覆盖 call/epoch/sender/seq，
//!   篡改头部会直接解密失败。
//! * **不落日志**：密钥类型的 Debug 输出恒为 `[redacted]`，Drop 时清零。

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, PoisonError};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// RFC 5869 HKDF-SHA256（extract + expand）。密钥派生只依赖仓库里已有的
/// hmac/sha2，不再为它单独引入 hkdf crate。
mod hkdf_sha256 {
    use super::{HmacSha256, Mac};

    /// SHA-256 摘要与 HMAC 输出宽度。
    const HASH_LEN: usize = 32;

    fn hmac(key: &[u8], data: &[&[u8]]) -> Option<[u8; HASH_LEN]> {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(key).ok()?;
        for part in data {
            mac.update(part);
        }
        Some(mac.finalize().into_bytes().into())
    }

    pub fn extract(salt: &[u8], ikm: &[u8]) -> Option<[u8; HASH_LEN]> {
        hmac(salt, &[ikm])
    }

    /// `okm` 最长 255×32 字节（协议里只取 32 字节，够用）。
    pub fn expand(prk: &[u8], info: &[u8], okm: &mut [u8]) -> Option<()> {
        let mut t = [0u8; HASH_LEN];
        let mut prev_len = 0usize; // T(0) 为空
        let mut filled = 0usize;
        let mut counter: u8 = 1;
        while filled < okm.len() {
            let block: [u8; HASH_LEN] = hmac(prk, &[&t[..prev_len], info, &[counter]])?;
            let n = (okm.len() - filled).min(HASH_LEN);
            okm[filled..filled + n].copy_from_slice(&block[..n]);
            t.copy_from_slice(&block);
            prev_len = HASH_LEN;
            filled += n;
            counter += 1;
        }
        Some(())
    }
}

/// 帧格式版本。
pub const FRAME_VERSION: u8 = 1;
/// 群密钥长度（HKDF 输出）。
pub const KEY_LEN: usize = 32;
/// 每发送者允许的乱序窗口。
pub const REPLAY_WINDOW: u64 = 128;
/// 发送者 id 的长度上限（帧头是单字节长度）。
const MAX_SENDER_LEN: usize = 64;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum E2eeError {
    #[error("a room needs at least one member")]
    EmptyRoom,
    #[error("{0} is not a member of this room")]
    NotMember(String),
    #[error("frame epoch {0} is not the current epoch")]
    UnknownEpoch(u64),
    #[error("malformed encrypted frame")]
    BadFrame,
    #[error("frame authentication failed")]
    Decrypt,
    #[error("replayed or too-old frame")]
    Replay,
    #[error("rotation must increase the epoch")]
    EpochNotIncreasing,
    #[error("sender sequence number reused or out of order")]
    SeqReused,
}

/// 32 字节群密钥；Drop 清零，Debug 脱敏。
struct Secret([u8; KEY_LEN]);

impl Clone for Secret {
    fn clone(&self) -> Self {
        Self(self.0)
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

/// 窗口是 128 bit = 两个 u64；位运算都基于这个宽度。
const WORD_BITS: u64 = 64;
/// ChaCha20-Poly1305 的 nonce 宽度。
const NONCE_LEN: usize = 12;

#[derive(Default)]
struct ReplayWindow {
    highest: u64,
    bits: [u64; 2],
}

impl ReplayWindow {
    /// 接受则置位并返回 true；重复或过旧返回 false。
    fn check_and_mark(&mut self, seq: u64) -> bool {
        if seq > self.highest {
            self.shift(seq - self.highest);
            self.highest = seq;
            self.bits[0] |= 1;
            return true;
        }
        let diff = self.highest - seq;
        if diff >= REPLAY_WINDOW {
            return false;
        }
        let (word, bit) = ((diff / WORD_BITS) as usize, 1u64 << (diff % WORD_BITS));
        if self.bits[word] & bit != 0 {
            return false;
        }
        self.bits[word] |= bit;
        true
    }

    fn shift(&mut self, by: u64) {
        if by >= REPLAY_WINDOW {
            self.bits = [0, 0];
        } else if by >= WORD_BITS {
            let lo = self.bits[0];
            self.bits[0] = 0;
            self.bits[1] = lo << (by - WORD_BITS);
        } else {
            let (lo, hi) = (self.bits[0], self.bits[1]);
            self.bits[0] = lo << by;
            self.bits[1] = (hi << by) | (lo >> (WORD_BITS - by));
        }
    }
}

/// 一端持有的媒体密钥环。一个通话/直播一个实例。
pub struct MediaKeyRing {
    call: String,
    epoch: u64,
    secret: Secret,
    members: BTreeSet<String>,
    replay: HashMap<String, ReplayWindow>,
    /// 每个发送者在当前代次内已成功密封的最大 seq；`seal(&self)` 用内部
    /// 可变性记录，防止调用方复用/回退 seq 造成 nonce 重用（issue #638 P1-8）。
    sent_seq: Mutex<HashMap<String, u64>>,
}

impl std::fmt::Debug for MediaKeyRing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaKeyRing")
            .field("call", &self.call)
            .field("epoch", &self.epoch)
            .field("members", &self.members)
            .field("secret", &"[redacted]")
            .finish()
    }
}

impl MediaKeyRing {
    pub fn new(
        call: impl Into<String>,
        epoch: u64,
        secret: [u8; KEY_LEN],
        members: impl IntoIterator<Item = String>,
    ) -> Result<Self, E2eeError> {
        let call = call.into();
        let members: BTreeSet<String> = members.into_iter().filter(|m| !m.is_empty()).collect();
        if call.is_empty() || members.is_empty() {
            return Err(E2eeError::EmptyRoom);
        }
        Ok(Self {
            call,
            epoch,
            secret: Secret(secret),
            members,
            replay: HashMap::new(),
            sent_seq: Mutex::new(HashMap::new()),
        })
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn call(&self) -> &str {
        &self.call
    }

    pub fn members(&self) -> &BTreeSet<String> {
        &self.members
    }

    pub fn is_member(&self, user: &str) -> bool {
        self.members.contains(user)
    }

    /// 成员变化后安装新代次。代次必须严格递增；被移除者的旧环不会得到这里
    /// 的密钥，因此既解不开新帧，旧代次帧也被拒绝。
    pub fn install_rotation(
        &mut self,
        epoch: u64,
        secret: [u8; KEY_LEN],
        members: impl IntoIterator<Item = String>,
    ) -> Result<(), E2eeError> {
        if epoch <= self.epoch {
            return Err(E2eeError::EpochNotIncreasing);
        }
        let members: BTreeSet<String> = members.into_iter().filter(|m| !m.is_empty()).collect();
        if members.is_empty() {
            return Err(E2eeError::EmptyRoom);
        }
        self.epoch = epoch;
        self.secret = Secret(secret);
        self.members = members;
        self.replay.clear();
        // 新代次的 nonce 派生含 epoch，发送 seq 可重新计数。
        self.sent_seq
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        Ok(())
    }

    /// 加密一帧。`seq` 必须由发送者在当前代次内严格单调递增；重复/回退的
    /// seq 会被拒绝，避免同一把密钥+nonce 加密不同明文（nonce 重用灾难）。
    pub fn seal(&self, sender: &str, seq: u64, plaintext: &[u8]) -> Result<Vec<u8>, E2eeError> {
        if !self.members.contains(sender) {
            return Err(E2eeError::NotMember(sender.to_string()));
        }
        if sender.len() > MAX_SENDER_LEN {
            return Err(E2eeError::BadFrame);
        }
        // 发送方 seq 防重用：检查、加密与水位提交必须在**同一临界区**内完成。
        // 旧实现先在锁外检查、加密成功后再重新加锁用 `insert` 覆盖写回：并发
        // 调用可同时通过 `seq <= last` 检查并复用同一 (epoch, seq) nonce，且乱序
        // 完成时后写的小 seq 会把水位覆盖回退（issue #653 问题 7）。
        let mut sent = self
            .sent_seq
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(&last) = sent.get(sender) {
            if seq <= last {
                return Err(E2eeError::SeqReused);
            }
        }
        let header = self.header(sender, seq);
        let cipher = self.sender_cipher(sender)?;
        let nonce: Nonce = Self::nonce(self.epoch, seq).into();
        let body = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: &header,
                },
            )
            .map_err(|_| E2eeError::Decrypt)?;
        // 提交水位用 max 而非覆盖 insert：即使未来出现乱序完成，也绝不把高水位
        // 回退成较小 seq。检查与写入在同一把锁内，并发同 seq 必有一个被拒。
        match sent.get_mut(sender) {
            Some(last) => {
                if seq > *last {
                    *last = seq;
                }
            }
            None => {
                sent.insert(sender.to_string(), seq);
            }
        }
        drop(sent);
        let mut frame = header;
        frame.extend_from_slice(&body);
        Ok(frame)
    }

    /// 解密一帧并做重放检查。只有解密成功后才推进窗口。
    pub fn open(&mut self, sender: &str, frame: &[u8]) -> Result<Vec<u8>, E2eeError> {
        let (epoch, seq, body) = Self::parse(frame)?;
        if epoch != self.epoch {
            return Err(E2eeError::UnknownEpoch(epoch));
        }
        if !self.members.contains(sender) {
            return Err(E2eeError::NotMember(sender.to_string()));
        }
        let header = &frame[..frame.len() - body.len()];
        let cipher = self.sender_cipher(sender)?;
        let nonce: Nonce = Self::nonce(epoch, seq).into();
        let plaintext = cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: body,
                    aad: header,
                },
            )
            .map_err(|_| E2eeError::Decrypt)?;
        let window = self.replay.entry(sender.to_string()).or_default();
        if !window.check_and_mark(seq) {
            return Err(E2eeError::Replay);
        }
        Ok(plaintext)
    }

    fn header(&self, sender: &str, seq: u64) -> Vec<u8> {
        let mut header = Vec::with_capacity(1 + 8 + 1 + sender.len() + 8);
        header.push(FRAME_VERSION);
        header.extend_from_slice(&self.epoch.to_be_bytes());
        header.push(sender.len() as u8);
        header.extend_from_slice(sender.as_bytes());
        header.extend_from_slice(&seq.to_be_bytes());
        header
    }

    fn parse(frame: &[u8]) -> Result<(u64, u64, &[u8]), E2eeError> {
        if frame.len() < 1 + 8 + 1 + 8 + 16 || frame[0] != FRAME_VERSION {
            return Err(E2eeError::BadFrame);
        }
        let epoch = u64::from_be_bytes(frame[1..9].try_into().map_err(|_| E2eeError::BadFrame)?);
        let sender_len = frame[9] as usize;
        if sender_len == 0 || sender_len > MAX_SENDER_LEN {
            return Err(E2eeError::BadFrame);
        }
        let seq_at = 10 + sender_len;
        if frame.len() < seq_at + 8 + 16 {
            return Err(E2eeError::BadFrame);
        }
        let seq = u64::from_be_bytes(
            frame[seq_at..seq_at + 8]
                .try_into()
                .map_err(|_| E2eeError::BadFrame)?,
        );
        Ok((epoch, seq, &frame[seq_at + 8..]))
    }

    fn sender_cipher(&self, sender: &str) -> Result<ChaCha20Poly1305, E2eeError> {
        let mut key = self.sender_key(sender)?;
        let cipher = ChaCha20Poly1305::new_from_slice(&key).map_err(|_| E2eeError::BadFrame)?;
        // 派生出的子密钥用完即清零。
        key.fill(0);
        Ok(cipher)
    }

    /// 每 `(epoch, sender)` 一把子密钥（HKDF-SHA256，info 带 call/epoch/sender）。
    fn sender_key(&self, sender: &str) -> Result<[u8; KEY_LEN], E2eeError> {
        if !self.members.contains(sender) {
            return Err(E2eeError::NotMember(sender.to_string()));
        }
        let salt = self.call.as_bytes();
        let info = format!("wxlike-media-e2ee-v1|{}|{}", self.epoch, sender);
        let mut key = [0u8; KEY_LEN];
        let prk = hkdf_sha256::extract(salt, &self.secret.0).ok_or(E2eeError::BadFrame)?;
        hkdf_sha256::expand(&prk, info.as_bytes(), &mut key).ok_or(E2eeError::BadFrame)?;
        Ok(key)
    }

    // ---------------- ADR-25：sidecar 只拿指纹，不拿密钥 ----------------

    /// 当前代次群密钥的指纹（SHA-256，域分隔）。这就是要塞进 LiveKit JWT
    /// `sha256` claim 的值：sidecar 能校验"客户端手里的密钥是不是这一代"，
    /// 但**拿不到**密钥本身——密钥只走 IM 的 Megolm 通道（G03）。
    pub fn fingerprint(&self) -> String {
        let mut hasher = <Sha256 as sha2::Digest>::new();
        sha2::Digest::update(&mut hasher, b"wxlike-e2ee-keyfinger-v1|");
        sha2::Digest::update(&mut hasher, self.call.as_bytes());
        sha2::Digest::update(&mut hasher, b"|");
        sha2::Digest::update(&mut hasher, self.epoch.to_be_bytes());
        sha2::Digest::update(&mut hasher, b"|");
        sha2::Digest::update(&mut hasher, self.secret.0);
        hex::encode(<Sha256 as sha2::Digest>::finalize(hasher).as_slice())
    }

    /// 某个发送者子密钥的指纹。非成员没有指纹（也不该有）。
    pub fn sender_fingerprint(&self, sender: &str) -> Result<String, E2eeError> {
        let mut key = self.sender_key(sender)?;
        let mut hasher = <Sha256 as sha2::Digest>::new();
        sha2::Digest::update(&mut hasher, b"wxlike-e2ee-senderfinger-v1|");
        sha2::Digest::update(&mut hasher, self.call.as_bytes());
        sha2::Digest::update(&mut hasher, b"|");
        sha2::Digest::update(&mut hasher, self.epoch.to_be_bytes());
        sha2::Digest::update(&mut hasher, b"|");
        sha2::Digest::update(&mut hasher, sender.as_bytes());
        sha2::Digest::update(&mut hasher, key);
        key.fill(0);
        Ok(hex::encode(
            <Sha256 as sha2::Digest>::finalize(hasher).as_slice(),
        ))
    }

    /// 可以安全交给 sidecar / 日志 / 诊断的部分：零密钥字节。
    pub fn sidecar_view(&self) -> SidecarKeyView {
        SidecarKeyView {
            call: self.call.clone(),
            epoch: self.epoch,
            members: self.members.iter().cloned().collect(),
            fingerprints: self
                .members
                .iter()
                .filter_map(|m| self.sender_fingerprint(m).ok())
                .collect(),
        }
    }

    fn nonce(epoch: u64, seq: u64) -> [u8; NONCE_LEN] {
        let mut nonce = [0u8; NONCE_LEN];
        nonce[..4].copy_from_slice(&(epoch as u32).to_be_bytes());
        nonce[4..].copy_from_slice(&seq.to_be_bytes());
        nonce
    }
}

/// [`MediaKeyRing::sidecar_view`] 的载荷。**不含**任何密钥材料，可以进日志、
/// 可以发给 sidecar、可以被审计。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SidecarKeyView {
    pub call: String,
    pub epoch: u64,
    pub members: Vec<String>,
    pub fingerprints: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hkdf_matches_rfc5869_test_case_1() {
        // https://datatracker.ietf.org/doc/html/rfc5869#appendix-A.1
        let ikm = [0x0b; 22];
        let salt = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c,
        ];
        let info = [0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9];
        let prk = hkdf_sha256::extract(&salt, &ikm).expect("hkdf extract");
        assert_eq!(
            hex::encode(prk),
            "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5"
        );
        let mut okm = [0u8; 42];
        hkdf_sha256::expand(&prk, &info, &mut okm).expect("hkdf expand");
        assert_eq!(
            hex::encode(okm),
            "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf\
             34007208d5b887185865"
        );
    }

    fn secret(byte: u8) -> [u8; KEY_LEN] {
        [byte; KEY_LEN]
    }

    fn ring() -> MediaKeyRing {
        MediaKeyRing::new(
            "call-1",
            1,
            secret(7),
            ["alice".to_string(), "bob".to_string()],
        )
        .unwrap()
    }

    #[test]
    fn ciphertext_round_trips_and_hides_plaintext() {
        let alice = ring();
        let mut bob = ring();
        let plain = b"opus frame: hello".to_vec();
        let frame = alice.seal("alice", 1, &plain).unwrap();
        assert!(
            !frame.windows(plain.len()).any(|w| w == plain),
            "密文不含明文"
        );
        assert_eq!(bob.open("alice", &frame).unwrap(), plain);
    }

    #[test]
    fn tampering_header_or_body_fails_authentication() {
        let alice = ring();
        let mut bob = ring();
        let frame = alice.seal("alice", 1, b"payload").unwrap();

        let mut body = frame.clone();
        *body.last_mut().unwrap() ^= 0x01;
        assert_eq!(bob.open("alice", &body), Err(E2eeError::Decrypt));

        let mut header = frame;
        header[9] = 3; // sender 长度被改，头部 AAD 不再匹配
        assert!(bob.open("alice", &header).is_err());
    }

    #[test]
    fn replay_and_old_frames_are_refused() {
        let alice = ring();
        let mut bob = ring();
        let f1 = alice.seal("alice", 1, b"one").unwrap();
        let f2 = alice.seal("alice", 2, b"two").unwrap();
        assert_eq!(bob.open("alice", &f1).unwrap(), b"one");
        assert_eq!(bob.open("alice", &f2).unwrap(), b"two");
        assert_eq!(bob.open("alice", &f1), Err(E2eeError::Replay));

        let far = alice.seal("alice", 10_000, b"far").unwrap();
        bob.open("alice", &far).unwrap();
        assert_eq!(bob.open("alice", &f1), Err(E2eeError::Replay));
    }

    #[test]
    fn seal_rejects_reused_or_regressed_sender_seq() {
        let alice = ring();
        alice.seal("alice", 1, b"a").unwrap();
        // 相同 seq 重用必须拒绝（ChaCha20-Poly1305 nonce 重用）。
        assert_eq!(alice.seal("alice", 1, b"b"), Err(E2eeError::SeqReused));
        // 回退 seq 同样拒绝。
        assert_eq!(alice.seal("alice", 0, b"c"), Err(E2eeError::SeqReused));
        // 严格递增允许；不同发送者独立计数。
        alice.seal("alice", 2, b"d").unwrap();
        alice.seal("bob", 1, b"e").unwrap();

        // 轮换代次后发送 seq 水位清空，可从 1 重新开始。
        let mut rotated = ring();
        rotated.seal("alice", 9, b"old").unwrap();
        rotated
            .install_rotation(2, secret(9), ["alice".to_string(), "bob".to_string()])
            .unwrap();
        rotated.seal("alice", 1, b"new").unwrap();
    }

    #[test]
    fn rotation_locks_out_a_removed_member() {
        let old = secret(7);
        let mut alice = MediaKeyRing::new("c", 1, old, ["alice".into(), "bob".into()]).unwrap();
        let mut bob = MediaKeyRing::new("c", 1, old, ["alice".into(), "bob".into()]).unwrap();
        let mut mallory = MediaKeyRing::new(
            "c",
            1,
            old,
            ["alice".into(), "bob".into(), "mallory".into()],
        )
        .unwrap();

        let before = alice.seal("alice", 1, b"before").unwrap();
        assert!(mallory.open("alice", &before).is_ok(), "移除前可解");

        let next = secret(9);
        alice
            .install_rotation(2, next, ["alice".to_string(), "bob".to_string()])
            .unwrap();
        bob.install_rotation(2, next, ["alice".to_string(), "bob".to_string()])
            .unwrap();
        let after = alice.seal("alice", 2, b"after").unwrap();
        assert_eq!(bob.open("alice", &after).unwrap(), b"after");
        // 被移除者：没有新密钥，且新代次帧直接拒绝
        assert!(mallory.open("alice", &after).is_err());
        // 旧代次帧也不再被剩余成员接受
        let mut fresh_bob =
            MediaKeyRing::new("c", 2, next, ["alice".into(), "bob".into()]).unwrap();
        assert_eq!(
            fresh_bob.open("alice", &before),
            Err(E2eeError::UnknownEpoch(1))
        );
    }

    #[test]
    fn non_members_cannot_seal_and_debug_redacts_keys() {
        let ring = ring();
        assert_eq!(
            ring.seal("mallory", 1, b"x"),
            Err(E2eeError::NotMember("mallory".into()))
        );
        let rendered = format!("{ring:?}");
        assert!(rendered.contains("redacted"));
        assert!(!rendered.contains("0707"), "{rendered}");
    }

    #[test]
    fn epoch_must_increase() {
        let mut r = ring();
        assert_eq!(
            r.install_rotation(1, secret(1), ["alice".into()]),
            Err(E2eeError::EpochNotIncreasing)
        );
        assert_eq!(
            r.install_rotation(2, secret(1), Vec::<String>::new()),
            Err(E2eeError::EmptyRoom)
        );
    }

    /// ADR-25：sidecar 只拿指纹。指纹可校验代次，但反推不出密钥。
    #[test]
    fn sidecar_gets_fingerprints_never_keys() {
        let r = ring();
        let fp = r.fingerprint();
        assert_eq!(fp.len(), 64, "SHA-256 十六进制");
        assert_eq!(r.fingerprint(), fp, "同一密钥同一代次：指纹稳定");
        let other = MediaKeyRing::new(
            "call-1",
            1,
            secret(8),
            ["alice".to_string(), "bob".to_string()],
        )
        .unwrap();
        assert_ne!(other.fingerprint(), fp, "换密钥必须换指纹");

        let alice_fp = r.sender_fingerprint("alice").unwrap();
        assert_ne!(alice_fp, r.sender_fingerprint("bob").unwrap());
        assert_ne!(alice_fp, fp);
        assert_eq!(
            r.sender_fingerprint("mallory"),
            Err(E2eeError::NotMember("mallory".into()))
        );

        // 交给 sidecar 的视图里没有任何密钥字节。
        let view = r.sidecar_view();
        let json = serde_json::to_string(&view).unwrap();
        assert!(!json.contains("0707"), "{json} 泄漏了群密钥");
        assert!(!json.contains(&fp), "视图里不该再出现群密钥指纹");
        assert_eq!(view.members, vec!["alice".to_string(), "bob".to_string()]);
        assert_eq!(view.fingerprints.len(), 2);
        assert_eq!(view.epoch, 1);
        // 轮换后指纹整代改变（sidecar 因此能拒绝旧代次的连接声明）。
        let mut rotated = ring();
        rotated
            .install_rotation(2, secret(9), ["alice".to_string(), "bob".to_string()])
            .unwrap();
        assert_ne!(rotated.fingerprint(), fp);
        assert_ne!(
            rotated.sender_fingerprint("alice").unwrap(),
            r.sender_fingerprint("alice").unwrap()
        );
    }

    /// 并发同 (sender, seq) 密封：旧实现检查与写入之间释放锁，多个线程可同时
    /// 通过检查并复用同一 nonce；修复后检查+提交在同一临界区，恰好一个成功。
    #[test]
    fn concurrent_same_seq_seals_never_reuse_nonce() {
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 16;
        let ring = Arc::new(ring());
        let barrier = Arc::new(Barrier::new(THREADS));
        let mut handles = Vec::with_capacity(THREADS);
        for _ in 0..THREADS {
            let ring = ring.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                ring.seal("alice", 1, b"same-seq-plaintext")
            }));
        }
        let mut successes = 0usize;
        let mut committed = Vec::new();
        for handle in handles {
            match handle.join().expect("seal thread panicked") {
                Ok(frame) => {
                    successes += 1;
                    let (epoch, seq, _) = MediaKeyRing::parse(&frame).expect("sealed frame parses");
                    committed.push((epoch, seq));
                }
                Err(E2eeError::SeqReused) => {}
                Err(other) => panic!("unexpected seal error: {other:?}"),
            }
        }
        assert_eq!(successes, 1, "并发同 seq 必须恰好一个密封成功");
        assert_eq!(committed.len(), 1);
        assert_eq!(committed[0], (1, 1));
        // 水位已推进到 1，重复 seq 仍被拒。
        assert_eq!(
            ring.seal("alice", 1, b"again"),
            Err(E2eeError::SeqReused)
        );
    }

    /// 并发不同 seq（调用方在 SeqReused 后用新单调 seq 重试）：所有成功帧的
    /// (epoch, seq) 唯一，且最终水位等于最大成功 seq——乱序完成也不回退。
    #[test]
    fn concurrent_distinct_seqs_commit_monotonic_watermark() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::{Arc, Barrier};
        const THREADS: usize = 12;
        let ring = Arc::new(ring());
        let next_seq = Arc::new(AtomicU64::new(1));
        let committed = Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
        let barrier = Arc::new(Barrier::new(THREADS));
        let mut handles = Vec::with_capacity(THREADS);
        for _ in 0..THREADS {
            let ring = ring.clone();
            let next_seq = next_seq.clone();
            let committed = committed.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                loop {
                    let seq = next_seq.fetch_add(1, Ordering::Relaxed);
                    match ring.seal("alice", seq, b"concurrent") {
                        Ok(frame) => {
                            let (_, committed_seq, _) =
                                MediaKeyRing::parse(&frame).expect("sealed frame parses");
                            committed.lock().unwrap().push(committed_seq);
                            break;
                        }
                        Err(E2eeError::SeqReused) => continue,
                        Err(other) => panic!("unexpected seal error: {other:?}"),
                    }
                }
            }));
        }
        for handle in handles {
            handle.join().expect("seal thread panicked");
        }
        let seqs = committed.lock().unwrap().clone();
        assert_eq!(seqs.len(), THREADS, "每个线程最终都应密封成功");
        let mut unique = seqs.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), THREADS, "成功密封的 (epoch,seq) 必须唯一");
        let watermark = ring
            .sent_seq
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get("alice")
            .copied()
            .expect("watermark recorded");
        assert_eq!(watermark, *seqs.iter().max().unwrap(), "水位不得回退");
        for seq in &seqs {
            assert_eq!(
                ring.seal("alice", *seq, b"dup"),
                Err(E2eeError::SeqReused),
                "已成功的 seq {seq} 不得再次密封"
            );
        }
        assert!(ring.seal("alice", watermark + 1, b"next").is_ok());
    }

    /// 确定性乱序不回退：高 seq 提交后，低 seq 被拒且水位停在高值。
    #[test]
    fn seal_watermark_never_regresses_on_out_of_order_commit() {
        let ring = ring();
        ring.seal("alice", 3, b"three").unwrap();
        assert_eq!(ring.seal("alice", 2, b"two"), Err(E2eeError::SeqReused));
        assert_eq!(
            ring.seal("alice", 3, b"three-again"),
            Err(E2eeError::SeqReused)
        );
        assert_eq!(
            ring.sent_seq
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get("alice")
                .copied(),
            Some(3)
        );
        ring.seal("alice", 4, b"four").unwrap();
        assert_eq!(
            ring.sent_seq
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get("alice")
                .copied(),
            Some(4)
        );
    }
}
