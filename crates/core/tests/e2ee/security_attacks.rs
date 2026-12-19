//! security_attacks：由 crates/core/tests/e2ee.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：篡改/重放/身份密钥/签名与安全号。

use super::*;

/// A1: any bit flip in the ciphertext must fail authentication.
#[test]
fn tampering_any_byte_fails() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let open = alice.encrypt_dm("bob", &bob_bundle, b"base").unwrap();
    bob.decrypt_dm("alice", &open).unwrap();

    let sealed = alice
        .encrypt_dm("bob", &bob_bundle, b"secret payload")
        .unwrap();
    let mut hits = 0;
    for i in 0..sealed.body.len() {
        // flip one byte of the base64 body (ASCII alphabet, stays valid UTF-8)
        let mut bytes = sealed.body.clone().into_bytes();
        let idx = bytes.len() - 1 - (i % bytes.len().min(40));
        bytes[idx] = if bytes[idx] == b'A' { b'B' } else { b'A' };
        let mutated = String::from_utf8(bytes).unwrap();
        let bad = Sealed {
            pre_key: false,
            body: mutated,
        };
        if bob.decrypt_dm("alice", &bad).is_err() {
            hits += 1;
        }
    }
    assert!(
        hits > 0,
        "tampering must be detectable; base64 edits that decode to the same bytes are fine"
    );
    // the untouched ciphertext still works, so the loop did not corrupt state
    assert_eq!(bob.decrypt_dm("alice", &sealed).unwrap(), b"secret payload");
}

/// A1: a replayed ciphertext is rejected — vodozemac would happily regenerate
/// the message key, so the recently-decrypted set is what stops it.
#[test]
fn replay_is_rejected() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let sealed = alice.encrypt_dm("bob", &bob_bundle, b"one time").unwrap();
    assert_eq!(bob.decrypt_dm("alice", &sealed).unwrap(), b"one time");
    let second = bob.decrypt_dm("alice", &sealed);
    assert!(
        matches!(second, Err(CryptoError::Replay)),
        "replay must fail, got {second:?}"
    );
    // and the rejection does not wedge the session
    let next = alice.encrypt_dm("bob", &bob_bundle, b"next").unwrap();
    assert_eq!(bob.decrypt_dm("alice", &next).unwrap(), b"next");
}

/// The whole point of C-1: a server that swaps the victim's Curve25519
/// identity key for its own must not be able to open a session.
#[test]
fn swapped_identity_key_is_rejected() {
    let (mut alice, bob) = pair();
    let (mallory, _) = pair();
    let mut bundle = bob.bundle("bob");
    // mallory's identity is a *valid* curve point — shape checks pass; only
    // the signature over (user_id, identity) exposes the swap.
    bundle.identity = mallory.bundle("mallory").identity;
    assert_unverified(
        alice.encrypt_dm("bob", &bundle, b"hi"),
        "swapped identity key",
    );
}

/// P0-1: 目录把攻击者自己的**合法自签包**返回给发起方时，签名校验会通过，
/// 但包内 `user_id` 与请求的 `peer_user_id` 不一致——零信任目录 MITM 绕过。
/// 必须在身份绑定这一步拒绝，绝不与错误对端建立会话。
#[test]
fn bundle_user_id_mismatch_is_rejected_even_when_signature_valid() {
    let (mut alice, _bob) = pair();
    let (mallory, _) = pair();
    // mallory 的包签名完全合法，只是它属于 mallory 而不是 bob。
    let mallory_bundle = mallory.bundle("mallory");
    let err = alice.encrypt_dm("bob", &mallory_bundle, b"hi");
    assert!(
        matches!(err, Err(CryptoError::UnverifiedBundle)),
        "wrong-target valid bundle must be rejected, got {err:?}"
    );
    // 被拒后不得留下指向 bob 的会话（fail-closed，不产生半开状态）。
    assert!(!alice.has_session_with("bob"));
}

/// Stripping the signature (legacy/unsigned bundle) must not fall back to
/// trust-the-server.
#[test]
fn unsigned_bundle_is_rejected() {
    let (mut alice, bob) = pair();
    let mut bundle = bob.bundle("bob");
    bundle.signature.clear();
    assert_unverified(alice.encrypt_dm("bob", &bundle, b"hi"), "unsigned bundle");
}

/// Splicing a fresh-looking OTK (e.g. the directory's own) onto someone
/// else's identity breaks the per-key signature.
#[test]
fn spliced_one_time_key_is_rejected() {
    let (mut alice, bob) = pair();
    let (mallory, _) = pair();
    let mut bundle = bob.bundle("bob");
    let mallory_otk = mallory.bundle("mallory").one_time_keys.remove(0);
    bundle.one_time_keys[0] = mallory_otk;
    assert_unverified(
        alice.encrypt_dm("bob", &bundle, b"hi"),
        "spliced one-time key",
    );
}

/// Dropping the parallel signature array (length mismatch) fails closed too.
#[test]
fn signature_length_mismatch_is_rejected() {
    let (mut alice, bob) = pair();
    let mut bundle = bob.bundle("bob");
    bundle.one_time_key_signatures.clear();
    assert_unverified(
        alice.encrypt_dm("bob", &bundle, b"hi"),
        "signature array length mismatch",
    );
}

/// A claim hands the sender a one-key subset; the subset must still verify —
/// this is why OTKs are signed individually rather than as a batch.
#[test]
fn claimed_subset_bundle_still_verifies() {
    let (mut alice, mut bob) = pair();
    let full = bob.bundle("bob");
    let subset = PreKeyBundle {
        user_id: full.user_id.clone(),
        identity: full.identity.clone(),
        identity_signing: full.identity_signing.clone(),
        one_time_keys: vec![full.one_time_keys[0].clone()],
        one_time_key_signatures: vec![full.one_time_key_signatures[0].clone()],
        signature: full.signature.clone(),
    };
    let sealed = alice.encrypt_dm("bob", &subset, b"subset").unwrap();
    assert_eq!(bob.decrypt_dm("alice", &sealed).unwrap(), b"subset");
}

/// Safety numbers (out-of-band fingerprint comparison) are deterministic per
/// device and differ between devices.
#[test]
fn safety_number_is_stable_and_device_specific() {
    let bob = Device::new();
    let snap1 = bob.safety_number();
    let snap2 = bob.safety_number();
    assert_eq!(snap1, snap2, "stable for the same device");
    assert_ne!(Device::new().safety_number(), snap1, "differs per device");
    assert!(
        snap1.split(' ').count() >= 8,
        "grouped for human comparison: {snap1}"
    );
}

/// P1-5（issue #634）：接收方已钉住对端身份钥后，新来的 pre-key 若携带不同
/// Curve25519 身份（换钥/中间人冒充），必须 fail-closed 拒绝，且不得覆盖既有
/// 会话——旧会话上的后续消息仍可正常解密。
#[test]
fn inbound_pre_key_identity_change_is_rejected() {
    let (mut alice, mut bob) = pair();
    let (mut mallory, _) = pair();
    let bob_bundle = bob.bundle("bob");

    // alice 先与 bob 建立会话：bob 侧 "alice" 会话钉住 alice 身份。
    let first = alice.encrypt_dm("bob", &bob_bundle, b"one").unwrap();
    bob.decrypt_dm("alice", &first).unwrap();

    // mallory 用自己的合法 pre-key 密文冒充 alice 发给 bob（peer 键仍写 "alice"）。
    let forged = mallory
        .encrypt_dm("bob", &bob_bundle, b"impersonate")
        .unwrap();
    let err = bob.decrypt_dm("alice", &forged);
    assert!(
        matches!(err, Err(CryptoError::UnverifiedBundle)),
        "changed inbound identity must be rejected, got {err:?}"
    );

    // 既有会话未被覆盖：alice 后续消息照常解密。
    let next = alice.encrypt_dm("bob", &bob_bundle, b"two").unwrap();
    assert_eq!(bob.decrypt_dm("alice", &next).unwrap(), b"two");
}

/// P1-5（issue #634）：低索引/未知链的验密失败帧（伪造、重放、错误会话）不得
/// 写入乱序暂存窗，否则攻击者可灌爆 128 槽位挤掉合法在途消息。
#[test]
fn failed_old_index_frame_is_not_parked() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let first = alice.encrypt_dm("bob", &bob_bundle, b"one").unwrap();
    bob.decrypt_dm("alice", &first).unwrap();

    // 第二条正常消息先解密，把 chain_pos 推进到 idx=1。
    let second = alice.encrypt_dm("bob", &bob_bundle, b"two").unwrap();
    bob.decrypt_dm("alice", &second).unwrap();

    // 篡改第二条密文（仍为合法 base64、pre_key=false）：解密失败且 idx<=水位，
    // 不得进入暂存窗。
    let mut forged = second.clone();
    let mut bytes = forged.body.into_bytes();
    let mid = bytes.len() / 2;
    bytes[mid] = if bytes[mid] == b'A' { b'B' } else { b'A' };
    forged.body = String::from_utf8(bytes).unwrap();
    let err = bob.decrypt_dm("alice", &forged);
    assert!(err.is_err(), "tampered frame must fail decryption");
    assert_eq!(
        bob.parked_for("alice"),
        0,
        "old-index failed frames must not enter the parking window"
    );
}
