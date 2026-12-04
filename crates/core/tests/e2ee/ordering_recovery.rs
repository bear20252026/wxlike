//! ordering_recovery：由 crates/core/tests/e2ee.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：乱序窗口/反转/缺口滞留/缓冲上限。

use super::*;

/// A1: 乱序到达（≥64 条窗口）在重排缓冲的帮助下全部解出。
#[test]
fn out_of_order_within_sixtyfour_recovers() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");

    let open = alice.encrypt_dm("bob", &bob_bundle, b"open").unwrap();
    bob.decrypt_dm("alice", &open).unwrap();

    let msgs: Vec<Sealed> = (0..64u32)
        .map(|i| {
            alice
                .encrypt_dm("bob", &bob_bundle, format!("m{i}").as_bytes())
                .unwrap()
        })
        .collect();

    // message 63 lands first: out of turn, so it parks instead of being fed
    // to the ratchet (which would destroy the skipped keys in between)
    assert!(matches!(
        bob.decrypt_dm("alice", &msgs[63]),
        Err(CryptoError::NotNext)
    ));
    assert_eq!(
        bob.parked_for("alice"),
        1,
        "the early message is parked, not dropped"
    );

    // now the first 63 arrive in order; each success releases the parked one
    for i in 0..63u32 {
        assert_eq!(
            bob.decrypt_dm("alice", &msgs[i as usize]).unwrap(),
            format!("m{i}").as_bytes()
        );
    }

    let recovered = bob.take_recovered("alice");
    assert_eq!(
        recovered.len(),
        1,
        "m63 came loose once the gap filled: {recovered:?}"
    );
    assert_eq!(recovered[0], b"m63".to_vec());
    assert_eq!(bob.parked_for("alice"), 0);
    assert!(
        bob.take_recovered("alice").is_empty(),
        "recovered is drained"
    );
}

/// The hostile version: the whole window arrives fully reversed. Strict-order
/// parking turns it back into in-order delivery; everything decrypts.
#[test]
fn fully_reversed_window_all_decrypts() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let open = alice.encrypt_dm("bob", &bob_bundle, b"open").unwrap();
    bob.decrypt_dm("alice", &open).unwrap();

    let msgs: Vec<Sealed> = (0..64u32)
        .map(|i| {
            alice
                .encrypt_dm("bob", &bob_bundle, format!("m{i}").as_bytes())
                .unwrap()
        })
        .collect();

    // deliver m63 down to m1 (everything but the first), fully reversed
    for sealed in msgs[1..].iter().rev() {
        let _ = bob.decrypt_dm("alice", sealed);
    }
    assert_eq!(bob.parked_for("alice"), 63, "63 parked, none consumed yet");

    // the first message arrives last and unlocks the whole queue in order
    assert_eq!(bob.decrypt_dm("alice", &msgs[0]).unwrap(), b"m0");
    let recovered = bob.take_recovered("alice");
    let texts: Vec<String> = recovered
        .iter()
        .map(|v| String::from_utf8(v.clone()).unwrap())
        .collect();
    assert_eq!(
        texts,
        (1..64u32).map(|i| format!("m{i}")).collect::<Vec<_>>()
    );
    assert_eq!(bob.parked_for("alice"), 0);
}

/// A gap that never fills (lost messages) must stay parked and fail cleanly,
/// not block the stream or pretend success.
#[test]
fn out_of_order_gap_that_never_fills_stays_parked() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let open = alice.encrypt_dm("bob", &bob_bundle, b"open").unwrap();
    bob.decrypt_dm("alice", &open).unwrap();

    let msgs: Vec<Sealed> = (0..200u32)
        .map(|i| {
            alice
                .encrypt_dm("bob", &bob_bundle, format!("m{i}").as_bytes())
                .unwrap()
        })
        .collect();

    assert!(matches!(
        bob.decrypt_dm("alice", &msgs[199]),
        Err(CryptoError::NotNext)
    ));
    // only the first 51 ever arrive; 52..=198 are lost forever
    for i in 0..51u32 {
        assert_eq!(
            bob.decrypt_dm("alice", &msgs[i as usize]).unwrap(),
            format!("m{i}").as_bytes()
        );
    }
    assert_eq!(bob.parked_for("alice"), 1, "m199 cannot catch up");
    assert!(
        bob.take_recovered("alice").is_empty(),
        "nothing may be invented for messages that never arrived"
    );
    // a later in-order message still flows through the same session
    assert_eq!(bob.decrypt_dm("alice", &msgs[51]).unwrap(), b"m51");
}

/// The reorder buffer is bounded: an attacker flooding undecryptable traffic
/// cannot grow it without limit or push out the messages still recoverable.
#[test]
fn pending_buffer_is_bounded_under_flood() {
    let (mut alice, mut bob) = pair();
    let bob_bundle = bob.bundle("bob");
    let open = alice.encrypt_dm("bob", &bob_bundle, b"open").unwrap();
    bob.decrypt_dm("alice", &open).unwrap();

    let real = alice.encrypt_dm("bob", &bob_bundle, b"real").unwrap();
    let flood: Vec<Sealed> = (0..600usize)
        .map(|i| {
            alice
                .encrypt_dm("bob", &bob_bundle, format!("flood {i}").as_bytes())
                .unwrap()
        })
        .collect();

    // every flood message is ahead of its turn: all park, the cap evicts the
    // furthest-ahead ones first
    for sealed in &flood {
        let _ = bob.decrypt_dm("alice", sealed);
    }
    assert_eq!(
        bob.parked_for("alice"),
        PENDING_WINDOW,
        "the park queue hit its cap"
    );

    // the in-order message still goes through, and the parked window that
    // fits (128 > 64) recovers; the rest is documented loss
    assert!(bob.decrypt_dm("alice", &real).is_ok());
    let recovered = bob.take_recovered("alice");
    assert!(
        recovered.len() >= 64,
        "at least the 64-message reorder window survives the flood: {}",
        recovered.len()
    );
    assert!(bob.parked_for("alice") <= PENDING_WINDOW);
}
