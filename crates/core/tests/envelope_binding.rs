//! M-05：`EncryptedEnvelope` 的路由元数据在 AEAD 之外，打开端必须把它和
//! 已认证的对端身份绑定，而不是相信信封自报的 sender。

use wxlike_core::e2ee::{Crypto, Device, DEVICE_ID_MAX_LEN};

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

/// #653 问题 5【HIGH】：`sender_device` 在 AEAD 之外、可被中继改写。
/// 注入 `\u{1f}` 分隔符、超长串、控制字符或空串都必须在结构校验阶段拒收，
/// 不得进入复合键拼接或回退旧裸 key。
#[test]
fn injected_sender_device_separator_oversize_control_and_empty_are_refused() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let mut env = alice
        .seal_envelope("alice", "a1", "bob", "b1", 0, Some(&bob_bundle), b"hi")
        .unwrap();
    assert!(bob.open_envelope("b1", "alice", 0, &env).is_ok());

    // \u{1f} 分隔符注入：试图伪造 (user, device) 复合键绕过钉扎。
    env.sender_device = "a1\u{1f}evil".to_string();
    assert!(
        bob.open_envelope("b1", "alice", 0, &env).is_err(),
        "分隔符注入必须拒收"
    );

    // 超长：制造无界 DmState 内存膨胀。
    env.sender_device = "x".repeat(DEVICE_ID_MAX_LEN + 1);
    assert!(
        bob.open_envelope("b1", "alice", 0, &env).is_err(),
        "超长 sender_device 必须拒收"
    );

    // 控制字符 / 空串。
    env.sender_device = "a1\u{00}".to_string();
    assert!(bob.open_envelope("b1", "alice", 0, &env).is_err());
    env.sender_device = String::new();
    assert!(bob.open_envelope("b1", "alice", 0, &env).is_err());

    // 合法设备标识的新信封仍可正常打开（拒绝的是被篡改的副本；同一密文重放
    // 仍由 replay guard 拒绝，故这里用同一会话再封一条新消息验证正向路径）。
    let fresh = alice
        .seal_envelope("alice", "a1", "bob", "b1", 0, None, b"still works")
        .unwrap();
    assert_eq!(
        bob.open_envelope("b1", "alice", 0, &fresh).unwrap(),
        b"still works"
    );
}
