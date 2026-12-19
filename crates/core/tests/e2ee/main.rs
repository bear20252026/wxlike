//! WP-12 A1: 1:1 Olm sessions (establish, 1000 alternating messages,
//! out-of-order recovery within the 64+ window, tamper, replay, prekey
//! exhaustion and replenishment) and Megolm group sender keys (10 members,
//! rotation on membership change, index replay).

// 根文件位于 tests/e2ee/main.rs；由 crates/core/tests/e2ee.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

use wxlike_core::e2ee::{
    device_session_key, Crypto, CryptoError, Device, PreKeyBundle, Sealed, PENDING_WINDOW,
    PREKEY_BATCH, PREKEY_FLOOR,
};

/// alice and bob, each holding their own Olm account.
fn pair() -> (Crypto, Crypto) {
    (Crypto::new(Device::new()), Crypto::new(Device::new()))
}

const PASSPHRASE: &str = "correct horse battery staple";

fn assert_unverified(err: wxlike_core::e2ee::Result<Sealed>, what: &str) {
    match err {
        Err(CryptoError::UnverifiedBundle) => {}
        other => panic!("{what}: expected UnverifiedBundle, got {other:?}"),
    }
}

mod device_key_isolation;
mod ordering_recovery;
mod prekeys_groups;
mod security_attacks;
mod session_basic;
mod snapshots;
