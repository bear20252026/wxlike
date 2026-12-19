//! WP-12 end-to-end encryption, built on `vodozemac` (Matrix's Rust Olm/Megolm
//! implementation, Apache-2.0) rather than a hand-rolled ratchet.
//!
//! # Why a library
//!
//! The task book asked for a RustCrypto double ratchet. That is exactly the
//! kind of code where a plausible-looking implementation passes a happy-path
//! test and fails silently in the field: the two sides' root-key sequences must
//! interleave perfectly, and only an alternating-direction test reveals it.
//! `vodozemac` is the same algorithm Matrix ships, in Rust, with the wire format
//! already specified — so the ratchet is audited code and what is *ours* is the
//! session bookkeeping around it.
//!
//! # What this module adds on top
//!
//! vodozemac deliberately leaves three jobs to the embedding (it says so in its
//! docs); this module is those jobs:
//!
//! 1. **Strict-order receiving with a 128-message reorder window.** vodozemac
//!    keeps only 40 skipped message keys per chain, so handing it a message
//!    from 64 indices ahead silently destroys the 24 messages in between. We
//!    park ahead-of-turn messages (keyed by ratchet key + chain index) and only
//!    feed vodozemac the message that is actually next, so a 64-message
//!    shuffle — or fully reversed delivery — decrypts completely.
//! 2. **Replay rejection.** Olm message keys are deterministically
//!    regenerable, so the same ciphertext decrypts twice; we remember recently
//!    decrypted bodies per peer. Megolm message indices are checked for
//!    monotonicity per group sender.
//! 3. **Repeated pre-key handling.** A vodozemac session emits a pre-key
//!    message on *every* send until it hears back, all referencing the same
//!    one-time key. We unwrap repeats to the inner message on the sender side
//!    and tolerate them from libolm-style peers on the receiver side.
//!
//! Routing metadata (`Envelope.conv_id`, `to`, `msg_id`) stays in the clear
//! because the hub must route on it; see `docs/threat-model.md`.
//!
//! 拆分说明：静态加密（`at_rest`）、口令快照 KDF（`snapshot`）、预密钥包
//! （`bundle`）、设备账户（`device`）、1:1 会话（`dm`）、群聊（`group`）、
//! 持久化（`persist`）与多设备信封（`envelope`）分在兄弟子模块（子模块为私有，
//! 这里只写纯文本名，避免公开文档链接到私有项）；公开面仍由
//! `e2ee` 根模块暴露，`crate::lib` 的 `pub mod e2ee` 与外部调用点不需要改。

use std::collections::{BTreeMap, HashMap, VecDeque};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use vodozemac::megolm::{GroupSessionPickle, InboundGroupSessionPickle};
use vodozemac::olm::{AccountPickle, SessionPickle};

mod at_rest;
mod bundle;
mod device;
mod dm;
mod envelope;
mod group;
mod persist;
mod snapshot;

pub use at_rest::{open_at_rest, seal_at_rest, DEVICE_KEY_BYTES};
pub use bundle::PreKeyBundle;
pub use device::Device;
pub use dm::{device_session_key, validate_device_id, DEVICE_ID_MAX_LEN};
pub use envelope::{EncryptedEnvelope, ENVELOPE_MAX_BODY, ENVELOPE_VERSION};
pub use snapshot::{open_secret_blob, seal_secret_blob, SNAPSHOT_MAGIC_V2};

use dm::DmState;
use group::GroupState;

/// One-time prekeys kept in stock.
pub const PREKEY_BATCH: usize = 20;
/// Below this many stored prekeys we replenish.
pub const PREKEY_FLOOR: usize = 5;
/// How many ahead-of-turn messages we hold per peer (the reorder window).
pub const PENDING_WINDOW: usize = 128;
/// How many decrypted bodies we remember per peer for replay detection.
pub const SEEN_WINDOW: usize = 4096;
/// M-6（第四轮审计）：群水位表 (group, sender, session) 键数上限。超过即
/// FIFO 遗忘最久未更新的键——该会话的重放窗口随之重开，这是把内存从
/// 单调增长收敛回来的代价；被驱逐的是最不活跃的会话，最近对话不受影响。
pub const GROUP_SEEN_CAP: usize = 4096;
/// P2-7（issue #634）：群消息乱序回溯跨度（索引差）。低于水位但在该跨度内的
/// 消息视为合法延迟到达并允许投递；超出则按重放/过期拒绝。
pub const GROUP_REPLAY_SPAN: u32 = 128;
/// 每个 `(group, sender, session)` 保留的最近已投递索引数（精确去重窗口）。
pub const GROUP_REPLAY_WINDOW: usize = 256;
/// 每个发送者身份保留的入站 Megolm 会话代数：轮换 sender key 后旧 session_id
/// 的在途消息仍可解密，超出后淘汰最旧一代。
pub const GROUP_INBOUND_GENERATIONS: usize = 4;

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("no session with this peer and no pre-key message to start one")]
    NoSession,
    #[error("decryption failed (wrong session, tampering, or an unrecoverable gap)")]
    DecryptFailed,
    #[error("message kept for later: deliver the earlier messages first")]
    NotNext,
    #[error("replayed ciphertext rejected")]
    Replay,
    #[error("malformed ciphertext")]
    Malformed,
    #[error("unknown group session")]
    UnknownGroup,
    #[error("this device holds no outbound sender key for that group")]
    ReadOnlyGroup,
    #[error("bad key material: {0}")]
    BadKey(String),
    #[error("pre-key bundle failed signature verification: server-supplied keys are not trusted")]
    UnverifiedBundle,
    #[error("peer published no one-time prekey")]
    NoPreKey,
    #[error("stored crypto state is unreadable: {0}")]
    Snapshot(String),
    /// 口令错：KDF 成功但校验标签对不上。与"文件损坏"分开，UI 要分别提示。
    #[error("wrong passphrase")]
    WrongPassphrase,
    /// 文件损坏/被改/不是本格式。旧 WXSC1 也走这里，消息里写明原因。
    #[error("snapshot file is corrupted or not a wxlike snapshot: {0}")]
    CorruptedSnapshot(String),
}

pub type Result<T> = std::result::Result<T, CryptoError>;

/// A sealed payload on the wire. `pre_key == true` means "this opens a session".
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    pub pre_key: bool,
    pub body: String,
}

/// On-disk format version. v2 adds the Megolm replay window; v1 snapshots
/// are still accepted and restore with an empty window (they predate the
/// field, and refusing them would strand every existing device).
const SNAPSHOT_VERSION: u32 = 2;
const MIN_SNAPSHOT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    account: AccountPickle,
    dm: BTreeMap<String, DmSnapshot>,
    groups: BTreeMap<String, GroupSnapshot>,
    /// H-30: replay watermarks are part of the durable crypto state, not a
    /// rebuildable cache. v1 snapshots simply have none.
    #[serde(default)]
    group_seen: Vec<GroupSeenSnapshot>,
    /// #653 问题 5：精确去重窗口（最近投递索引）同样必须持久化。旧快照缺
    /// 字段时为空：恢复后窗口内索引改由水位 fail-closed 拦截，不会丢数据。
    #[serde(default)]
    group_seen_recent: Vec<GroupSeenRecentSnapshot>,
}

#[derive(Serialize, Deserialize)]
struct GroupSeenSnapshot {
    group: String,
    sender: String,
    session: String,
    index: u32,
}

#[derive(Serialize, Deserialize)]
struct GroupSeenRecentSnapshot {
    group: String,
    sender: String,
    session: String,
    /// 该 (group, sender, session) 最近成功投递的索引（有序、有界）。
    indices: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
struct DmSnapshot {
    session: SessionPickle,
    chain_pos: HashMap<String, u64>,
    /// P1-5：钉扎的对端身份钥；旧快照缺字段时为 None（首次入站后补钉）。
    #[serde(default)]
    peer_identity: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct GroupSnapshot {
    outbound: Option<GroupSessionPickle>,
    /// 每个发送者的**最新一代**入站会话（保持旧快照格式）。
    inbound: HashMap<String, InboundGroupSessionPickle>,
    /// P2-7：同一发送者的旧代会话（轮换后在途消息仍可解）；旧快照缺字段为空。
    #[serde(default)]
    inbound_history: HashMap<String, Vec<InboundGroupSessionPickle>>,
}

/// A device's whole crypto state.
pub struct Crypto {
    device: Device,
    dm: HashMap<String, DmState>,
    groups: HashMap<String, GroupState>,
    /// Megolm replay guard: (group, sender identity, session id) -> last index.
    /// The session id is part of the key so a key rotation (new session, index
    /// restarts at 0) is not mistaken for a replay.
    group_seen: HashMap<(String, String, String), u32>,
    /// Insertion order for [`GROUP_SEEN_CAP`] eviction. Snapshotted together
    /// with the watermarks so a restart does not silently reopen old indices.
    group_seen_order: VecDeque<(String, String, String)>,
    /// P2-7：每个群会话最近成功投递的索引窗口（精确去重 + 乱序准入）。
    /// #653 问题 5：随快照持久化（见 [`Snapshot::group_seen_recent`]），
    /// 重启后窗口内（含水位自身 wm）的重放仍被精确拒绝；旧快照缺字段时
    /// 为空，退化为水位 fail-closed，不影响旧数据加载。
    group_seen_recent: HashMap<(String, String, String), VecDeque<u32>>,
}

impl Crypto {
    pub fn new(device: Device) -> Self {
        Self {
            device,
            dm: HashMap::new(),
            groups: HashMap::new(),
            group_seen: HashMap::new(),
            group_seen_order: VecDeque::new(),
            group_seen_recent: HashMap::new(),
        }
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    pub fn bundle(&self, user_id: &str) -> PreKeyBundle {
        self.device.bundle(user_id)
    }

    /// See [`Device::bundle_limited`].
    pub fn bundle_limited(&self, user_id: &str, max_otks: usize) -> PreKeyBundle {
        self.device.bundle_limited(user_id, max_otks)
    }

    /// Publishes a fresh bundle when prekeys run low; returns the bundle.
    pub fn bundle_refilled(&mut self, user_id: &str) -> PreKeyBundle {
        self.device.top_up_one_time_keys();
        self.device.bundle(user_id)
    }
}

#[cfg(test)]
mod audit_round4 {
    use super::*;

    /// M-5：驱逐按链进度距离选，不按键字典序。构造"rk_a 只差 1 步可投递、
    /// rk_z 落后 90 步"的场景——字典序上 rk_z 最大，pop_last 会错杀 rk_a。
    #[test]
    fn eviction_picks_largest_chain_gap_not_lexicographic_order() {
        let mut parked = BTreeMap::new();
        let sealed = || Sealed {
            pre_key: false,
            body: "x".to_string(),
        };
        parked.insert(("rk_a".to_string(), 5), sealed());
        parked.insert(("rk_z".to_string(), 90), sealed());
        let mut chain_pos = HashMap::new();
        chain_pos.insert("rk_a".to_string(), 4u64); // gap 1：马上就绪
        chain_pos.insert("rk_z".to_string(), 0u64); // gap 90：没救的

        let victim = Crypto::evict_furthest_ahead(&parked, &chain_pos);
        assert_eq!(
            victim,
            Some(("rk_z".to_string(), 90)),
            "the furthest-ahead-by-progress message is evicted, not the lexicographic max"
        );
        // 空表与单元素边界
        let mut one = BTreeMap::new();
        one.insert(("k".to_string(), 7), sealed());
        assert_eq!(
            Crypto::evict_furthest_ahead(&one, &HashMap::new()),
            Some(("k".to_string(), 7))
        );
        assert_eq!(
            Crypto::evict_furthest_ahead(&BTreeMap::new(), &HashMap::new()),
            None
        );
    }

    /// M-6：群水位表有上限，长驻进程内存收敛。
    #[test]
    fn group_seen_watermarks_are_capped() {
        let mut crypto = Crypto::new(Device::new());
        for i in 0..(GROUP_SEEN_CAP + 64) {
            crypto.mark_group_seen(
                (
                    format!("g{}", i % 3),
                    format!("sender{}", i),
                    format!("sess{}", i),
                ),
                1,
            );
        }
        assert!(
            crypto.group_seen.len() <= GROUP_SEEN_CAP,
            "watermark table must be capped at {GROUP_SEEN_CAP}, got {}",
            crypto.group_seen.len()
        );
        assert_eq!(crypto.group_seen.len(), crypto.group_seen_order.len());
    }

    /// H-30：重放水位必须随 snapshot 持久化，重启后旧 index 仍被拒。
    #[test]
    fn group_seen_watermarks_survive_snapshot_restore() {
        let mut crypto = Crypto::new(Device::new());
        crypto.mark_group_seen(("g1".into(), "s1".into(), "sess1".into()), 7);
        crypto.mark_group_seen(("g2".into(), "s2".into(), "sess2".into()), 3);
        let snapshot = crypto.snapshot().unwrap();
        let restored = Crypto::restore(&snapshot).unwrap();
        assert_eq!(
            restored
                .group_seen
                .get(&("g1".into(), "s1".into(), "sess1".into())),
            Some(&7)
        );
        assert_eq!(
            restored
                .group_seen
                .get(&("g2".into(), "s2".into(), "sess2".into())),
            Some(&3)
        );
        assert_eq!(restored.group_seen_order.len(), 2);
    }

    /// #653 问题 5【HIGH】：`group_seen_recent` 精确去重窗口必须进快照。
    /// 旧实现仅存内存，重启后 `[wm-128, wm]`（含 wm 自身）全部可重放。
    /// 这里构造 seen → 序列化 → 反序列化 → 重放失败。
    #[test]
    fn group_seen_recent_window_survives_snapshot_restore_and_rejects_replay() {
        let mut crypto = Crypto::new(Device::new());
        let key = ("g1".to_string(), "s1".to_string(), "sess1".to_string());
        // 模拟成功投递：水位推进到 128，精确窗口记录 128 与 127。
        crypto.mark_group_seen(key.clone(), 128);
        crypto.record_group_index(&key, 128);
        crypto.record_group_index(&key, 127);
        assert!(!crypto.admit_group_index(&key, 128));
        assert!(!crypto.admit_group_index(&key, 127));

        let snapshot = crypto.snapshot().unwrap();
        let restored = Crypto::restore(&snapshot).unwrap();

        // 重启后窗口内（含水位自身 wm=128）重放必须被拒，而不是被水位放行。
        assert!(
            !restored.admit_group_index(&key, 128),
            "重启后水位自身（wm）重放必须被 recent 窗口拒绝"
        );
        assert!(
            !restored.admit_group_index(&key, 127),
            "重启后窗口内索引重放必须被拒绝"
        );
        // 高于水位的新索引仍正常放行（窗口不影响正常新消息）。
        assert!(restored.admit_group_index(&key, 129));
        // 窗口内容确实随快照恢复。
        assert_eq!(
            restored
                .group_seen_recent
                .get(&key)
                .map(|d| d.iter().copied().collect::<Vec<_>>()),
            Some(vec![128, 127])
        );
    }

    /// #653 问题 5：旧 v2 快照没有 `group_seen_recent` 字段时仍须正常加载
    /// （`#[serde(default)]`），不能因缺字段导致旧数据恢复失败、丢消息。
    #[test]
    fn snapshot_without_recent_window_still_restores() {
        let mut crypto = Crypto::new(Device::new());
        crypto.mark_group_seen(("g1".into(), "s1".into(), "sess1".into()), 7);
        let snapshot = crypto.snapshot().unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&snapshot).unwrap();
        value.as_object_mut().unwrap().remove("group_seen_recent");
        let old = serde_json::to_vec(&value).unwrap();
        let restored = Crypto::restore(&old).unwrap();
        assert!(restored.group_seen_recent.is_empty());
        assert_eq!(
            restored
                .group_seen
                .get(&("g1".into(), "s1".into(), "sess1".into())),
            Some(&7)
        );
    }

    /// H-30：同一 (group,sender,session) 的新 index 只推进水位，不能把
    /// 另一个仍活跃的会话挤出 FIFO，也不能重复占用 order 槽位。
    #[test]
    fn advancing_an_existing_watermark_does_not_evict_or_duplicate() {
        let mut crypto = Crypto::new(Device::new());
        for i in 0..GROUP_SEEN_CAP {
            crypto.mark_group_seen((format!("g{i}"), format!("s{i}"), format!("sess{i}")), 1);
        }
        let first = ("g0".to_string(), "s0".to_string(), "sess0".to_string());
        crypto.mark_group_seen(first.clone(), 9);
        assert_eq!(crypto.group_seen.len(), GROUP_SEEN_CAP);
        assert_eq!(crypto.group_seen_order.len(), GROUP_SEEN_CAP);
        assert_eq!(crypto.group_seen.get(&first), Some(&9));
        assert!(
            crypto.group_seen.contains_key(&(
                "g1".to_string(),
                "s1".to_string(),
                "sess1".to_string()
            )),
            "an unrelated live watermark must stay"
        );
    }

    /// H-30：旧版 v1 snapshot 没有 replay 字段，仍应能恢复；窗口为空是
    /// 明确的旧格式上限，而不是解析失败。
    #[test]
    fn v1_snapshot_without_replay_window_still_loads() {
        let crypto = Crypto::new(Device::new());
        let snapshot = crypto.snapshot().unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&snapshot).unwrap();
        value["version"] = serde_json::json!(1);
        value.as_object_mut().unwrap().remove("group_seen");
        let v1 = serde_json::to_vec(&value).unwrap();
        let restored = Crypto::restore(&v1).unwrap();
        assert!(restored.group_seen.is_empty());
    }

    /// 在途消息只有两种结局：到点解密成功，或"解不了就丢掉"——坏 base64
    /// 与被篡改的密文都不能永久堵住队列（否则后续消息永远没法投递）。
    #[test]
    fn parked_messages_that_cannot_decode_or_decrypt_are_dropped() {
        let mut alice = Crypto::new(Device::new());
        let mut bob = Crypto::new(Device::new());
        let bundle = alice.bundle("alice");
        let first = bob.encrypt_dm("alice", &bundle, b"hi").unwrap();
        assert_eq!(alice.decrypt_dm("bob", &first).unwrap(), b"hi");

        // 1) body 不是合法 base64：from_base64 失败 → 直接移除
        let state = alice.dm.get_mut("bob").unwrap();
        let bad = Sealed {
            pre_key: false,
            body: "!!!not-base64!!!".to_string(),
        };
        let key = ("rk_bad".to_string(), 1);
        state.parked.insert(key.clone(), bad.clone());
        Crypto::deliver_parked(state, key.clone(), bad);
        assert!(
            !state.parked.contains_key(&key),
            "undecodable parked message must be dropped"
        );

        // 2) 合法 base64 但会话解不开（这里用另一个人的密文冒充）：同样移除
        let mut carol = Crypto::new(Device::new());
        let carol_bundle = alice.bundle("alice");
        let _ = carol.encrypt_dm("alice", &carol_bundle, b"x").unwrap();
        let foreign = carol.encrypt_dm_existing("alice", b"y").unwrap();
        let state = alice.dm.get_mut("bob").unwrap();
        let key = ("rk_foreign".to_string(), 1);
        state.parked.insert(key.clone(), foreign.clone());
        Crypto::deliver_parked(state, key.clone(), foreign);
        assert!(
            !state.parked.contains_key(&key),
            "tampered parked message must be dropped"
        );
    }

    /// P2-7：水位更新按 LRU 移到队尾，活跃会话在容量淘汰时存活，
    /// 最久未更新的会话先被淘汰。
    #[test]
    fn group_seen_lru_touch_keeps_active_session() {
        let mut crypto = Crypto::new(Device::new());
        let k0 = ("g0".to_string(), "s0".to_string(), "e0".to_string());
        let k1 = ("g1".to_string(), "s1".to_string(), "e1".to_string());
        crypto.mark_group_seen(k0.clone(), 1);
        crypto.mark_group_seen(k1.clone(), 1);
        // 再次更新 k0：移到队尾（LRU），水位只增不减。
        crypto.mark_group_seen(k0.clone(), 2);
        assert_eq!(crypto.group_seen_order.back(), Some(&k0));
        assert_eq!(crypto.group_seen.get(&k0), Some(&2));

        // 填到容量上限再插一条：队首 k1（最久未更新）被淘汰，k0 存活。
        // i 从 2 起避免与 k0/k1 撞键；上界含 GROUP_SEEN_CAP 以触发一次容量淘汰。
        for i in 2..=GROUP_SEEN_CAP {
            crypto.mark_group_seen((format!("g{i}"), format!("s{i}"), format!("e{i}")), 1);
        }
        assert!(
            crypto.group_seen.contains_key(&k0),
            "recently touched session survives"
        );
        assert!(
            !crypto.group_seen.contains_key(&k1),
            "LRU victim is evicted first"
        );
        assert_eq!(crypto.group_seen.len(), GROUP_SEEN_CAP);
        assert_eq!(crypto.group_seen_order.len(), GROUP_SEEN_CAP);
    }

    /// P2-7：乱序窗口——精确重复拒绝；水位下有界跨度内的延迟索引接受；
    /// 远超回溯跨度的旧索引拒绝；高于水位的新索引接受。
    #[test]
    fn group_replay_window_admits_late_indices_and_rejects_old() {
        let mut crypto = Crypto::new(Device::new());
        let key = ("g".to_string(), "s".to_string(), "sess".to_string());
        crypto.mark_group_seen(key.clone(), 200);
        crypto.record_group_index(&key, 200);

        assert!(
            !crypto.admit_group_index(&key, 200),
            "exact duplicate is replay"
        );
        assert!(
            crypto.admit_group_index(&key, 199),
            "one-step-late index is admitted"
        );
        assert!(
            crypto.admit_group_index(&key, 100),
            "within span is admitted"
        );
        assert!(
            !crypto.admit_group_index(&key, 50),
            "far-below watermark is rejected"
        );
        assert!(
            crypto.admit_group_index(&key, 201),
            "new index above watermark is admitted"
        );
    }

    /// P2-7：同一发送者的多代 Megolm 入站会话有界保留，重复导入同 session_id
    /// 就地替换而不是堆积。
    #[test]
    fn group_inbound_generations_are_bounded_and_deduped() {
        let mut alice = Crypto::new(Device::new());
        let mut bob = Crypto::new(Device::new());
        let sender = alice.device().identity_fingerprint();

        let mut latest = String::new();
        for _ in 0..(GROUP_INBOUND_GENERATIONS + 3) {
            latest = alice.start_group("g1");
            bob.import_group_key("g1", &sender, &latest).unwrap();
        }
        let sessions = bob.groups.get("g1").unwrap().inbound.get(&sender).unwrap();
        assert_eq!(
            sessions.len(),
            GROUP_INBOUND_GENERATIONS,
            "oldest generations are evicted past the cap"
        );

        // 重复导入最新一代：同 session_id 替换，长度不变。
        bob.import_group_key("g1", &sender, &latest).unwrap();
        let sessions = bob.groups.get("g1").unwrap().inbound.get(&sender).unwrap();
        assert_eq!(sessions.len(), GROUP_INBOUND_GENERATIONS);
    }

    /// P1-5/P2-7：对端身份钉扎与群多代会话都要随快照持久化，重启后不丢。
    #[test]
    fn dm_peer_identity_and_group_history_survive_snapshot() {
        let mut alice = Crypto::new(Device::new());
        let mut bob = Crypto::new(Device::new());
        let bob_bundle = bob.bundle("bob");
        let first = alice.encrypt_dm("bob", &bob_bundle, b"hi").unwrap();
        bob.decrypt_dm("alice", &first).unwrap();
        // bob 作为接收方，其 "alice" 会话在解密 pre-key 时钉住了 alice 身份。
        let bob_snapshot = bob.snapshot().unwrap();
        let restored = Crypto::restore(&bob_snapshot).unwrap();
        let pinned = restored
            .dm
            .get("alice")
            .and_then(|s| s.peer_identity.clone());
        assert!(
            pinned.is_some() && !pinned.unwrap().is_empty(),
            "peer identity pinned"
        );

        // 群轮换两代：bob 保留旧代 + 新代。
        let sender = alice.device().identity_fingerprint();
        let gkey1 = alice.start_group("g1");
        bob.import_group_key("g1", &sender, &gkey1).unwrap();
        let gkey2 = alice.rotate_group("g1").unwrap();
        bob.import_group_key("g1", &sender, &gkey2).unwrap();
        let snap = bob.snapshot().unwrap();
        let restored = Crypto::restore(&snap).unwrap();
        let sessions = restored
            .groups
            .get("g1")
            .and_then(|g| g.inbound.get(&sender));
        assert_eq!(
            sessions.map(|v| v.len()),
            Some(2),
            "both generations restored"
        );
    }

    /// #653 问题 5【HIGH】：`encrypt_dm_keyed` 创建会话时必须立即钉扎
    /// `peer_identity`（使用已验证的对方身份）。旧实现留 `None`，后续入站
    /// pre_key 的钉扎检查被跳过，中继可注入另一身份的 pre_key 绕过钉扎。
    #[test]
    fn outbound_keyed_session_pins_peer_identity_and_rejects_identity_swap() {
        let mut bob = Crypto::new(Device::new());
        let alice = Crypto::new(Device::new());
        let alice_bundle = alice.bundle("alice");
        let key = device_session_key("alice", "a1");

        bob.encrypt_dm_keyed(&key, "alice", &alice_bundle, b"hi")
            .expect("建链");
        let pinned = bob.dm.get(&key).and_then(|s| s.peer_identity.clone());
        assert_eq!(
            pinned.as_deref(),
            Some(alice_bundle.identity.as_str()),
            "建链即钉扎已验证的对方身份"
        );

        // 攻击者 carol 用自己的身份构造一条 pre_key 密文，投递到同一复合键。
        let mut carol = Crypto::new(Device::new());
        let forged = carol
            .encrypt_dm("alice", &alice.bundle("alice"), b"forged")
            .expect("构造伪造 pre_key");
        let err = bob
            .decrypt_dm_keyed(&key, &forged)
            .expect_err("身份不一致的入站 pre_key 必须被拒");
        assert!(
            matches!(err, CryptoError::UnverifiedBundle),
            "期望 UnverifiedBundle（钉扎不匹配 fail-closed），实际 {err:?}"
        );
        // 钉扎不得被伪造身份覆盖。
        assert_eq!(
            bob.dm.get(&key).and_then(|s| s.peer_identity.clone()),
            pinned,
            "拒绝后原有钉扎必须保持不变"
        );
    }

    /// #653 问题 5：设备标识校验器拒绝分隔符注入、控制字符、空白、非 ASCII、
    /// 空串与超长；接受 base64 身份钥与常见设备 id 字符集。
    #[test]
    fn device_id_validator_rejects_injection_and_oversize() {
        assert!(validate_device_id("a1").is_ok());
        assert!(validate_device_id("ABCdef123+/=").is_ok());
        assert!(validate_device_id("web-device_1.2~x").is_ok());

        assert!(validate_device_id("").is_err(), "空设备标识必须拒绝");
        assert!(
            validate_device_id("a\u{1f}b").is_err(),
            "\\u{{1f}} 分隔符注入必须拒绝"
        );
        assert!(validate_device_id("a\u{00}b").is_err(), "控制字符必须拒绝");
        assert!(validate_device_id("a b").is_err(), "空白必须拒绝");
        assert!(validate_device_id("café").is_err(), "非 ASCII 必须拒绝");
        let long = "x".repeat(DEVICE_ID_MAX_LEN + 1);
        assert!(validate_device_id(&long).is_err(), "超长设备标识必须拒绝");
        // 边界长度恰好允许。
        let exact = "x".repeat(DEVICE_ID_MAX_LEN);
        assert!(validate_device_id(&exact).is_ok());
    }
}
