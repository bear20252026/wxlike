//! prekeys_groups：由 crates/core/tests/e2ee.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：未知对端/空包/预密钥补充/群聊/轮换/索引重放/权限。

use super::*;

#[test]
fn unknown_peer_normal_message_needs_a_pre_key() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    // establish alice -> bob so alice produces a genuine normal message
    let open = alice.encrypt_dm("bob", &bob_bundle, b"open").unwrap();
    bob.decrypt_dm("alice", &open).unwrap();
    let normal = alice.encrypt_dm("bob", &bob_bundle, b"x").unwrap();
    assert!(!normal.pre_key);

    let mut carol = Crypto::new(Device::new());
    assert!(matches!(
        carol.decrypt_dm("stranger", &normal),
        Err(CryptoError::NoSession)
    ));
}

#[test]
fn empty_prekey_bundle_is_refused_loudly() {
    let (alice, mut bob) = pair();
    let mut bundle = alice.bundle("alice");
    // consistent-but-empty (both arrays cleared): the refusal must be the
    // "no prekey" one; an *inconsistent* empty is UnverifiedBundle (covered
    // by signature_length_mismatch_is_rejected).
    bundle.one_time_keys.clear();
    bundle.one_time_key_signatures.clear();
    let err = bob.encrypt_dm("alice", &bundle, b"x");
    assert!(
        matches!(err, Err(CryptoError::NoPreKey)),
        "must not silently degrade to a weaker handshake: {err:?}"
    );
}

/// A1: 预密钥耗尽自动补充。Each distinct peer claims a distinct one-time key
/// (that is what a claiming key directory does); after enough claims the stock
/// drops below the floor and tops back up.
#[test]
fn prekey_stock_replenishes_when_it_runs_low() {
    let mut alice = Crypto::new(Device::new());
    let full = alice.bundle("alice");
    assert_eq!(full.one_time_keys.len(), PREKEY_BATCH);

    // peers 0..16 each claim a different key and open a session to alice
    for claimed in 0..(PREKEY_BATCH - PREKEY_FLOOR + 1) {
        let mut peer = Crypto::new(Device::new());
        let single_key = PreKeyBundle {
            user_id: full.user_id.clone(),
            identity: full.identity.clone(),
            identity_signing: full.identity_signing.clone(),
            one_time_keys: vec![full.one_time_keys[claimed].clone()],
            one_time_key_signatures: vec![full.one_time_key_signatures[claimed].clone()],
            signature: full.signature.clone(),
        };
        let sealed = peer
            .encrypt_dm("alice", &single_key, format!("ping {claimed}").as_bytes())
            .unwrap_or_else(|e| panic!("claim {claimed}: {e}"));
        assert_eq!(
            alice
                .decrypt_dm(&format!("peer{claimed}"), &sealed)
                .unwrap(),
            format!("ping {claimed}").as_bytes()
        );
    }

    // the stock is now below the floor, so publishing must replenish it
    let before = alice.device().one_time_key_count();
    assert!(before < PREKEY_FLOOR, "drained to {before}");
    let refilled = alice.bundle_refilled("alice");
    assert!(
        refilled.one_time_keys.len() >= PREKEY_FLOOR,
        "replenished to {}",
        refilled.one_time_keys.len()
    );
    assert!(alice.device().one_time_key_count() >= PREKEY_FLOOR);

    // and a replenished account can still open sessions with a fresh peer
    let mut zoe = Crypto::new(Device::new());
    let one = PreKeyBundle {
        user_id: refilled.user_id.clone(),
        identity: refilled.identity.clone(),
        identity_signing: refilled.identity_signing.clone(),
        one_time_keys: vec![refilled.one_time_keys[0].clone()],
        one_time_key_signatures: vec![refilled.one_time_key_signatures[0].clone()],
        signature: refilled.signature.clone(),
    };
    let sealed = zoe.encrypt_dm("alice", &one, b"after refill").unwrap();
    assert_eq!(alice.decrypt_dm("zoe", &sealed).unwrap(), b"after refill");
}

// ---------------------------------------------------------------------------
// groups (Megolm sender keys)
// ---------------------------------------------------------------------------

/// A1 增补: 10 人群，每人一把 sender key 且都能听能说，所有人的消息都要能解。
#[test]
fn ten_person_group_all_members_decrypt() {
    let mut members: Vec<Crypto> = (0..10).map(|_| Crypto::new(Device::new())).collect();
    let identities: Vec<String> = members
        .iter()
        .map(|m| m.device().identity_fingerprint())
        .collect();

    // each member creates a sender key and shares it with the other nine
    let mut shares = Vec::new();
    for member in &mut members {
        shares.push(member.start_group("g1"));
    }
    for (i, member) in members.iter_mut().enumerate() {
        for j in 0..10 {
            if i == j {
                continue;
            }
            member
                .import_group_key("g1", &identities[j], &shares[j])
                .expect("speakers must also be able to listen");
        }
    }

    // every member broadcasts once; every other member must decrypt it
    let broadcasts: Vec<_> = members
        .iter_mut()
        .enumerate()
        .map(|(sender, member)| {
            (
                sender,
                member
                    .encrypt_group("g1", format!("from {sender}").as_bytes())
                    .unwrap(),
            )
        })
        .collect();
    for (sender, sealed) in &broadcasts {
        for (reader, other) in members.iter_mut().enumerate() {
            if reader == *sender {
                continue;
            }
            let (who, pt) = other.decrypt_group("g1", sealed).unwrap();
            assert_eq!(who, identities[*sender], "message attributed to its sender");
            assert_eq!(pt, format!("from {sender}").as_bytes());
        }
    }
    assert!(members[0].can_read_group("g1"));
}

/// New members must not read history; rotation is what enforces it.
#[test]
fn rotation_excludes_new_members_from_history() {
    let mut alice = Crypto::new(Device::new());
    let mut bob = Crypto::new(Device::new());
    let alice_id = alice.device().identity_fingerprint();

    let key = alice.start_group("g1");
    bob.import_group_key("g1", &alice_id, &key).unwrap();

    let history = alice
        .encrypt_group("g1", b"secret before rotation")
        .unwrap();
    assert_eq!(
        bob.decrypt_group("g1", &history).unwrap().1,
        b"secret before rotation".to_vec(),
        "bob could read while he held the current key"
    );

    // carol joins → rotate; she gets the *new* key only
    let mut carol = Crypto::new(Device::new());
    let new_key = alice.rotate_group("g1").unwrap();
    carol.import_group_key("g1", &alice_id, &new_key).unwrap();
    bob.import_group_key("g1", &alice_id, &new_key).unwrap();

    let after = alice.encrypt_group("g1", b"after rotation").unwrap();
    assert_eq!(
        carol.decrypt_group("g1", &after).unwrap().1,
        b"after rotation"
    );
    assert_eq!(
        bob.decrypt_group("g1", &after).unwrap().1,
        b"after rotation"
    );

    // carol cannot reach back into the pre-rotation history
    let err = carol.decrypt_group("g1", &history);
    assert!(
        matches!(err, Err(CryptoError::DecryptFailed)),
        "history must stay closed to a member who joined after it: {err:?}"
    );
}

#[test]
fn group_message_index_replay_is_rejected() {
    let mut alice = Crypto::new(Device::new());
    let mut bob = Crypto::new(Device::new());
    let alice_id = alice.device().identity_fingerprint();
    let key = alice.start_group("g1");
    bob.import_group_key("g1", &alice_id, &key).unwrap();

    let sealed = alice.encrypt_group("g1", b"once").unwrap();
    assert!(bob.decrypt_group("g1", &sealed).is_ok());
    let replayed = bob.decrypt_group("g1", &sealed);
    assert!(
        matches!(replayed, Err(CryptoError::Replay)),
        "the same Megolm index cannot be replayed: {replayed:?}"
    );
}

#[test]
fn a_reader_cannot_send_and_an_unknown_group_fails() {
    let mut alice = Crypto::new(Device::new());
    let mut bob = Crypto::new(Device::new());
    let alice_id = alice.device().identity_fingerprint();
    bob.import_group_key("g1", &alice_id, &alice.start_group("g1"))
        .unwrap();

    assert!(matches!(
        bob.encrypt_group("g1", b"x"),
        Err(CryptoError::ReadOnlyGroup)
    ));
    assert!(matches!(
        bob.encrypt_group("nope", b"x"),
        Err(CryptoError::UnknownGroup)
    ));
    let sealed = alice.encrypt_group("g1", b"x").unwrap();
    assert!(matches!(
        alice.decrypt_group("g1", &sealed),
        Err(CryptoError::ReadOnlyGroup)
    ));
}
