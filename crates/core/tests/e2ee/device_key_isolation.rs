//! device_key_isolation：issue #634 P1-5 复合键 `(user_id, device_id)` 隔离。
//!
//! 同一用户的不同设备必须各自持有独立 Olm 会话：发送端 `dm` 表按
//! `device_session_key(user, device)` 分键，会话 id 不同，互不串会话；
//! 接收端按发送方设备复合键解密，串设备的密文必须 fail-closed。

use super::*;

#[test]
fn same_user_different_devices_get_isolated_sessions() {
    let mut alice = Crypto::new(Device::new());
    let mut bob_d1 = Crypto::new(Device::new());
    let mut bob_d2 = Crypto::new(Device::new());

    let bundle_d1 = bob_d1.bundle("bob");
    let bundle_d2 = bob_d2.bundle("bob");

    let key_d1 = device_session_key("bob", "d1");
    let key_d2 = device_session_key("bob", "d2");
    assert_ne!(key_d1, key_d2, "不同设备的复合键必须不同");
    assert!(key_d1.starts_with("bob\u{1f}"));

    // 同一 peer user `bob`，两台设备各建一条出站会话。
    let msg_d1 = alice
        .encrypt_dm_keyed(&key_d1, "bob", &bundle_d1, b"for-device-1")
        .unwrap();
    let msg_d2 = alice
        .encrypt_dm_keyed(&key_d2, "bob", &bundle_d2, b"for-device-2")
        .unwrap();

    assert!(alice.has_session_with(&key_d1));
    assert!(alice.has_session_with(&key_d2));
    assert_ne!(
        alice.session_id_with(&key_d1),
        alice.session_id_with(&key_d2),
        "同一用户不同设备的 Olm 会话 id 不得相同"
    );

    // 两台设备各自用自己的入站复合键解开发给自己的密文。
    let inbound_d1 = device_session_key("alice", "a1");
    let inbound_d2 = device_session_key("alice", "a2");
    assert_eq!(
        bob_d1.decrypt_dm_keyed(&inbound_d1, &msg_d1).unwrap(),
        b"for-device-1"
    );
    assert_eq!(
        bob_d2.decrypt_dm_keyed(&inbound_d2, &msg_d2).unwrap(),
        b"for-device-2"
    );

    // 串设备：d1 解发给 d2 的 pre-key 密文必须失败（fail-closed，不串会话）。
    assert!(
        bob_d1.decrypt_dm_keyed(&inbound_d1, &msg_d2).is_err(),
        "d1 不得解开发给 d2 的密文"
    );
    assert!(
        bob_d2.decrypt_dm_keyed(&inbound_d2, &msg_d1).is_err(),
        "d2 不得解开发给 d1 的密文"
    );

    // 同一 user 下并存两台设备的复合会话时，解析器不得替调用方猜一台。
    assert_eq!(
        alice.dm_session_key_for_user("bob"),
        None,
        "多设备复合键并存时解析器必须返回 None（显式键路径）"
    );
}

#[test]
fn dm_session_key_resolver_prefers_legacy_bare_then_unique_composite() {
    let mut crypto = Crypto::new(Device::new());
    let bundle = crypto.device().bundle("bob");

    // 没有任何会话：None（调用方据此走建链 / fail-closed）。
    assert_eq!(crypto.dm_session_key_for_user("bob"), None);

    // 仅有唯一复合键：解析到它。
    let composite = device_session_key("bob", "d1");
    crypto
        .encrypt_dm_keyed(&composite, "bob", &bundle, b"composite")
        .unwrap();
    assert_eq!(
        crypto.dm_session_key_for_user("bob"),
        Some(composite.clone())
    );

    // 旧 user 维度裸键会话优先沿用（旧快照/旧载荷兼容），保证棘轮状态连续。
    crypto.encrypt_dm("bob", &bundle, b"legacy").unwrap();
    assert_eq!(
        crypto.dm_session_key_for_user("bob"),
        Some("bob".to_string())
    );
}

#[test]
fn keyed_existing_session_keeps_ratchet_chain() {
    let mut alice = Crypto::new(Device::new());
    let mut bob = Crypto::new(Device::new());
    let bundle = bob.bundle("bob");
    let key = device_session_key("bob", "d1");

    let first = alice
        .encrypt_dm_keyed(&key, "bob", &bundle, b"first")
        .unwrap();
    let inbound = device_session_key("alice", "a1");
    assert_eq!(bob.decrypt_dm_keyed(&inbound, &first).unwrap(), b"first");

    // 后续消息走 existing-keyed 路径，棘轮继续前进且仍可解。
    for i in 1..=5u32 {
        let sealed = alice
            .encrypt_dm_existing_keyed(&key, format!("msg-{i}").as_bytes())
            .unwrap();
        assert_eq!(
            bob.decrypt_dm_keyed(&inbound, &sealed).unwrap(),
            format!("msg-{i}").as_bytes()
        );
    }
}
