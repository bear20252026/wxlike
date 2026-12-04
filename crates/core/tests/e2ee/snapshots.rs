//! snapshots：由 crates/core/tests/e2ee.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：会话快照/版本/口令/篡改/旧格式拒绝。

use super::*;

/// 重启不丢会话：快照 → 新进程恢复 → 双向继续收发（issue #15）。
///
/// 这条测试盯的是"进程重启后身份和棘轮还在"。旧实现把 `Device` 只放在内存里，
/// 重启后 `secret_enable` 会新建一个身份，对方的安全码变化、老会话全部解不开。
#[test]
fn snapshot_survives_restart_and_keeps_the_ratchet() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let alice_fp = alice.device().identity_fingerprint();

    let first = alice
        .encrypt_dm("bob", &bob_bundle, b"before restart")
        .unwrap();
    assert_eq!(bob.decrypt_dm("alice", &first).unwrap(), b"before restart");
    let back = bob
        .encrypt_dm("alice", &alice.bundle("alice"), b"ack")
        .unwrap();
    assert_eq!(alice.decrypt_dm("bob", &back).unwrap(), b"ack");

    // 进程退出 → 新进程从磁盘快照恢复
    let alice_blob = alice.snapshot().unwrap();
    let bob_blob = bob.snapshot().unwrap();
    drop((alice, bob));
    let mut alice = Crypto::restore(&alice_blob).unwrap();
    let mut bob = Crypto::restore(&bob_blob).unwrap();

    assert_eq!(
        alice.device().identity_fingerprint(),
        alice_fp,
        "身份必须还是同一个（否则安全码会变）"
    );
    assert!(alice.has_session_with("bob") && bob.has_session_with("alice"));

    // 棘轮继续：双方都不需要重新握手，也不再产生 pre-key 消息
    let after = alice.encrypt_dm_existing("bob", b"after restart").unwrap();
    assert!(!after.pre_key);
    assert_eq!(bob.decrypt_dm("alice", &after).unwrap(), b"after restart");

    let reply = bob.encrypt_dm_existing("alice", b"still here").unwrap();
    assert_eq!(alice.decrypt_dm("bob", &reply).unwrap(), b"still here");
}

/// 快照格式不认识时必须报错，不能"猜着加载一半"。
#[test]
fn snapshot_with_unknown_version_is_refused() {
    let (alice, _) = pair();
    let blob = alice.snapshot().unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&blob).unwrap();
    value["version"] = serde_json::json!(999);
    let tampered = serde_json::to_vec(&value).unwrap();
    match Crypto::restore(&tampered) {
        Err(CryptoError::Snapshot(msg)) => assert!(msg.contains("version"), "{msg}"),
        other => panic!("必须拒绝未知版本：{:?}", other.err()),
    }
    assert!(Crypto::restore(b"not a snapshot").is_err());
}

// ---------------------------------------------------------------------------
// T-A2 (#48): 口令派生快照 WXSC2
// ---------------------------------------------------------------------------

/// 正确口令跨进程恢复：身份不变、棘轮接着走，而不是重新握手。
#[test]
fn passphrase_snapshot_restores_the_whole_ratchet() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let fingerprint = alice.device().identity_fingerprint();

    let first = alice
        .encrypt_dm("bob", &bob_bundle, b"before lock")
        .unwrap();
    assert_eq!(bob.decrypt_dm("alice", &first).unwrap(), b"before lock");
    let ack = bob
        .encrypt_dm("alice", &alice.bundle("alice"), b"ack")
        .unwrap();
    assert_eq!(alice.decrypt_dm("bob", &ack).unwrap(), b"ack");

    let blob = alice.seal_with_passphrase(PASSPHRASE).unwrap();
    assert_eq!(&blob[..5], b"WXSC2", "落盘魔数必须是新格式");
    drop(alice);

    let mut alice = Crypto::open_with_passphrase(PASSPHRASE, &blob).unwrap();
    assert_eq!(
        alice.device().identity_fingerprint(),
        fingerprint,
        "解锁后必须还是同一个身份（否则对方的安全码会变）"
    );
    assert!(alice.has_session_with("bob"));
    let after = alice.encrypt_dm_existing("bob", b"after unlock").unwrap();
    assert!(!after.pre_key, "棘轮应跨解锁继续，而不是重新握手");
    assert_eq!(bob.decrypt_dm("alice", &after).unwrap(), b"after unlock");
}

#[test]
fn device_passphrase_snapshot_keeps_the_identity_and_prekeys() {
    let device = Device::new();
    let fingerprint = device.identity_fingerprint();
    let prekeys = device.one_time_key_count();
    let blob = device.seal_with_passphrase(PASSPHRASE).unwrap();
    assert_eq!(&blob[..5], b"WXSC2");

    let restored = Device::open_with_passphrase(PASSPHRASE, &blob).unwrap();
    assert_eq!(restored.identity_fingerprint(), fingerprint);
    assert_eq!(restored.one_time_key_count(), prekeys);
}

/// 口令错必须与"文件坏了"分开报：D 线 UI 要给出不同提示。
#[test]
fn wrong_passphrase_is_reported_separately_from_corruption() {
    let (alice, _) = pair();
    let blob = alice.seal_with_passphrase(PASSPHRASE).unwrap();
    match Crypto::open_with_passphrase("not the passphrase", &blob) {
        Err(CryptoError::WrongPassphrase) => {}
        other => panic!("错误口令必须报 WrongPassphrase：{:?}", other.err()),
    }
}

#[test]
fn tampered_ciphertext_is_reported_as_corruption() {
    let (alice, _) = pair();
    let mut blob = alice.seal_with_passphrase(PASSPHRASE).unwrap();
    let last = blob.len() - 1;
    blob[last] ^= 0x01;
    match Crypto::open_with_passphrase(PASSPHRASE, &blob) {
        Err(CryptoError::CorruptedSnapshot(msg)) => {
            assert!(msg.contains("authentication"), "{msg}")
        }
        other => panic!("篡改密文必须报 CorruptedSnapshot：{:?}", other.err()),
    }
}

/// 旧 WXSC1（裸设备密钥时代）明确拒绝，不做静默迁移。
#[test]
fn legacy_wxsc1_blob_is_explicitly_refused() {
    let mut blob = Vec::from(*b"WXSC1");
    blob.extend_from_slice(&[0u8; 24 + 16]);
    match Crypto::open_with_passphrase(PASSPHRASE, &blob) {
        Err(CryptoError::CorruptedSnapshot(msg)) => assert!(msg.contains("WXSC1"), "{msg}"),
        other => panic!("旧 WXSC1 必须明确拒绝：{:?}", other.err()),
    }
}

/// 没有 WXSC2 外壳的明文快照（旧 JSON）不能被当成本格式解开。
#[test]
fn unwrapped_json_snapshot_is_refused() {
    let (alice, _) = pair();
    let plain = alice.snapshot().unwrap();
    match Crypto::open_with_passphrase(PASSPHRASE, &plain) {
        Err(CryptoError::CorruptedSnapshot(_)) => {}
        other => panic!("没有 WXSC2 头的快照必须拒绝：{:?}", other.err()),
    }
}

// ---------------------------------------------------------------------------
// AR-1 (audit round 4, C-1): the key directory is zero-trust — a bundle is
// only as good as its signature. Every tamper below must fail closed.
// ---------------------------------------------------------------------------
