//! session_basic：由 crates/core/tests/e2ee.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：预密钥/首条消息/单向流/千条交替。

use super::*;

#[test]
fn fresh_device_publishes_a_prekey_batch() {
    let device = Device::new();
    let bundle = device.bundle("alice");
    assert_eq!(
        bundle.one_time_keys.len(),
        PREKEY_BATCH,
        "a fresh device must be contactable without a warm-up round trip"
    );
    assert!(!bundle.identity.is_empty());
    assert!(!bundle.identity_signing.is_empty());
}

#[test]
fn first_message_opens_sessions_both_ways() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");

    let sealed = alice.encrypt_dm("bob", &bob_bundle, b"hello bob").unwrap();
    assert!(sealed.pre_key, "the opening message is a pre-key message");
    assert_eq!(bob.decrypt_dm("alice", &sealed).unwrap(), b"hello bob");
    assert!(
        bob.has_session_with("alice"),
        "bob now holds an inbound session"
    );
    assert!(
        alice.has_session_with("bob"),
        "alice holds the outbound session"
    );

    // bob replies: no pre-key needed any more, on either side
    let alice_bundle = alice.bundle("alice");
    let back = bob.encrypt_dm("alice", &alice_bundle, b"hi").unwrap();
    assert!(!back.pre_key, "replies are ordinary messages");
    assert_eq!(alice.decrypt_dm("bob", &back).unwrap(), b"hi");

    // and alice's next message is ordinary too, even though bob's reply is
    // the only thing that "established" her session
    let next = alice
        .encrypt_dm("bob", &bob_bundle, b"established")
        .unwrap();
    assert!(!next.pre_key);
    assert_eq!(bob.decrypt_dm("alice", &next).unwrap(), b"established");
}

/// vodozemac wraps every send in a pre-key until it hears back; we unwrap the
/// repeats so a one-way stream (no reply yet) still decrypts message by message.
#[test]
fn one_way_stream_before_reply_decrypts() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");

    for i in 0..50u32 {
        let sealed = alice
            .encrypt_dm("bob", &bob_bundle, format!("note {i}").as_bytes())
            .unwrap();
        assert_eq!(
            sealed.pre_key,
            i == 0,
            "only the opening message carries the pre-key"
        );
        assert_eq!(
            bob.decrypt_dm("alice", &sealed).unwrap(),
            format!("note {i}").as_bytes()
        );
    }
}

/// A1: 双向 1000 条交替消息全部解出。
#[test]
fn one_thousand_alternating_messages_all_decrypt() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let alice_bundle = alice.bundle("alice");

    for i in 0..1_000u32 {
        let to_bob = alice
            .encrypt_dm("bob", &bob_bundle, format!("a{i}").as_bytes())
            .unwrap();
        assert_eq!(
            bob.decrypt_dm("alice", &to_bob).unwrap(),
            format!("a{i}").as_bytes()
        );

        let to_alice = bob
            .encrypt_dm("alice", &alice_bundle, format!("b{i}").as_bytes())
            .unwrap();
        assert_eq!(
            alice.decrypt_dm("bob", &to_alice).unwrap(),
            format!("b{i}").as_bytes()
        );
    }
}
