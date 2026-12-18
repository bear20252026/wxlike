//! M-05：`EncryptedEnvelope` 的路由元数据在 AEAD 之外，打开端必须把它和
//! 已认证的对端身份绑定，而不是相信信封自报的 sender。

use wxlike_core::e2ee::{Crypto, Device};

fn pair() -> (Crypto, Crypto) {
    (Crypto::new(Device::new()), Crypto::new(Device::new()))
}

#[test]
fn envelope_round_trips_and_binds_the_second_message_to_the_session() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");

    // 第一条：预密钥建链
    let first = alice
        .seal_envelope(
            "alice",
            "a1",
            "bob",
            "b1",
            0,
            Some(&bob_bundle),
            b"hello bob",
        )
        .unwrap();
    assert_eq!(first.sender_user, "alice");
    assert_eq!(
        bob.open_envelope("b1", "alice", 0, &first).unwrap(),
        b"hello bob"
    );

    // 第二条：走已有会话，双方 session_id 必须一致
    let second = alice
        .seal_envelope("alice", "a1", "bob", "b1", 0, None, b"again")
        .unwrap();
    let local = bob
        .session_id_for_device("alice", "a1")
        .expect("session established");
    assert_eq!(
        second.session_id, local,
        "seal/open agree on the session id"
    );
    assert_eq!(
        bob.open_envelope("b1", "alice", 0, &second).unwrap(),
        b"again"
    );
}

#[test]
fn rewritten_sender_user_is_refused() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let env = alice
        .seal_envelope("alice", "a1", "bob", "b1", 0, Some(&bob_bundle), b"hi")
        .unwrap();
    assert_eq!(bob.open_envelope("b1", "alice", 0, &env).unwrap(), b"hi");

    // 中继把 sender 改成 mallory：解密本身照样成功（sender 不在 AEAD 里），
    // 但调用方按信封显示发送者就会张冠李戴。必须在这里拒绝。
    let mut forged = env.clone();
    forged.sender_user = "mallory".into();
    assert!(
        bob.open_envelope("b1", "alice", 0, &forged).is_err(),
        "sender_user outside the AEAD must match the authenticated peer"
    );
}

#[test]
fn rewritten_session_id_is_refused() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let first = alice
        .seal_envelope("alice", "a1", "bob", "b1", 0, Some(&bob_bundle), b"one")
        .unwrap();
    bob.open_envelope("b1", "alice", 0, &first).unwrap();

    let second = alice
        .seal_envelope("alice", "a1", "bob", "b1", 0, None, b"two")
        .unwrap();
    let mut forged = second.clone();
    forged.session_id = "some-other-session".into();
    assert!(
        bob.open_envelope("b1", "alice", 0, &forged).is_err(),
        "a session id that disagrees with the local session must be refused"
    );

    // 原样的第二条仍然可解（拒绝的是改过的副本，不是整条链）
    assert_eq!(
        bob.open_envelope("b1", "alice", 0, &second).unwrap(),
        b"two"
    );
}

#[test]
fn wrong_recipient_device_and_epoch_are_refused() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let env = alice
        .seal_envelope("alice", "a1", "bob", "b1", 3, Some(&bob_bundle), b"hi")
        .unwrap();

    assert!(
        bob.open_envelope("b2", "alice", 3, &env).is_err(),
        "other device"
    );
    assert!(
        bob.open_envelope("b1", "alice", 4, &env).is_err(),
        "stale epoch"
    );
    assert!(bob.open_envelope("b1", "alice", 3, &env).is_ok());
}
