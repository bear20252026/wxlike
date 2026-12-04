//! trust_verification：由 crates/features/miniapps/tests/packages.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：信任库/验证证明绑定/证书窗口/签名绑定。

use super::*;

#[test]
fn keys_outside_the_trust_store_are_rejected() {
    let fx = Fixture::new("foreign-key");
    let pkg = fx.build("1.0.0", Channel::Prod, &[]);

    // 1. The sidecar names a key that was never enrolled.
    let foreign = PackageSignature {
        key_id: "pub-from-another-world".into(),
        sig: pkg.signature.sig.clone(),
    };
    assert!(matches!(
        verify(&pkg.blob, &foreign, &fx.trust, NOW, HOST).unwrap_err(),
        MiniError::UntrustedPublisher
    ));

    // 2. A certificate signed by a *different* root never enrolls, and a
    //    store anchored on that other root cannot vouch for our package.
    let other_root = generate_key();
    let cert = PublisherCert {
        publisher: PUBLISHER.into(),
        key_id: KEY_ID.into(),
        public_key: hex::encode(fx.signer.verifying_key().as_bytes()),
        not_before: 0,
        not_after: u64::MAX,
    };
    let foreign_cert = issue_cert("root-evil", &other_root, cert.clone()).unwrap();
    let mut strict = TrustStore::new("root-1", other_root.verifying_key());
    assert!(matches!(
        strict.enroll(&foreign_cert, NOW).unwrap_err(),
        MiniError::UntrustedPublisher
    ));
    let nothing_enrolled = TrustStore::new("root-evil", other_root.verifying_key());
    assert!(matches!(
        verify(&pkg.blob, &pkg.signature, &nothing_enrolled, NOW, HOST).unwrap_err(),
        MiniError::UntrustedPublisher
    ));

    // 3. A self-issued cert that copies a real 64-byte signature still fails:
    //    enrollment verifies the *root* signature over the canonical cert.
    let forged = SignedCert {
        root_key_id: "root-1".into(),
        cert,
        sig: pkg.signature.sig.clone(),
    };
    let mut store = fx.trust.clone();
    assert!(matches!(
        store.enroll(&forged, NOW).unwrap_err(),
        MiniError::BadSigning | MiniError::BadSignature
    ));

    // 4. A malformed signature hex is rejected before any crypto runs.
    let mut junk = pkg.signature.clone();
    junk.sig = "abcd".into();
    assert!(matches!(
        verify(&pkg.blob, &junk, &fx.trust, NOW, HOST).unwrap_err(),
        MiniError::BadSignature
    ));
}

#[test]
fn a_verification_proof_is_bound_to_one_trust_store_and_one_clock() {
    let fx = Fixture::new("proof");
    let pkg = fx.build("1.0.0", Channel::Prod, &[]);
    let verified = verify(&pkg.blob, &pkg.signature, &fx.trust, NOW, HOST).unwrap();
    // The proof names who signed it, so a reviewer can audit the install.
    assert_eq!(verified.signer().publisher, PUBLISHER);
    assert_eq!(verified.signer().key_id, KEY_ID);
    assert_eq!(verified.digest, digest_hex(&verified.manifest_bytes));

    // Same key_id, different public key, different root: that store never
    // issued the proof and must refuse to install it.
    let rival_root = generate_key();
    let rival_cert = PublisherCert {
        publisher: PUBLISHER.into(),
        key_id: KEY_ID.into(),
        public_key: hex::encode(generate_key().verifying_key().as_bytes()),
        not_before: 0,
        not_after: u64::MAX,
    };
    let mut rival = TrustStore::new("root-1", rival_root.verifying_key());
    rival
        .enroll(&issue_cert("root-1", &rival_root, rival_cert).unwrap(), NOW)
        .unwrap();
    let mut hijacked = Installer::new(&fx.base, Channel::Prod, rival, HOST);
    assert!(matches!(
        hijacked.install_verified(verified.clone()).unwrap_err(),
        MiniError::UntrustedPublisher
    ));
    // The store that did issue it accepts the install, files and all.
    let mut honest = fx.installer(Channel::Prod);
    assert_eq!(
        installed(honest.install_verified(verified).unwrap()).version,
        "1.0.0"
    );

    // Revoking the key after the review step still stops the install: the
    // proof is re-checked against the live revocation lists.
    let proof = verify(&pkg.blob, &pkg.signature, &fx.trust, NOW, HOST).unwrap();
    let mut revoked_store = fx.trust.clone();
    revoked_store.revoke_key(KEY_ID);
    let mut late = Installer::new(&fx.base, Channel::Prod, revoked_store, HOST);
    assert!(matches!(
        late.install_verified(proof).unwrap_err(),
        MiniError::Revoked
    ));
}

#[test]
fn certificate_window_is_inclusive_and_enforced_on_every_verify() {
    let fx = Fixture::new("window");
    let pkg = fx.build("1.0.0", Channel::Prod, &[]);
    let root = generate_key();
    let cert = PublisherCert {
        publisher: PUBLISHER.into(),
        key_id: KEY_ID.into(),
        public_key: hex::encode(fx.signer.verifying_key().as_bytes()),
        not_before: NOW,
        not_after: NOW + 10,
    };
    let signed = issue_cert("root-1", &root, cert).unwrap();
    let mut trust = TrustStore::new("root-1", root.verifying_key());
    // Enrollment and verification both use the caller-supplied clock.
    trust.enroll(&signed, NOW).unwrap();
    assert!(verify(&pkg.blob, &pkg.signature, &trust, NOW, HOST).is_ok());
    assert!(verify(&pkg.blob, &pkg.signature, &trust, NOW + 10, HOST).is_ok());
    assert!(matches!(
        verify(&pkg.blob, &pkg.signature, &trust, NOW + 11, HOST).unwrap_err(),
        MiniError::CertExpired
    ));
    assert!(matches!(
        verify(&pkg.blob, &pkg.signature, &trust, NOW - 1, HOST).unwrap_err(),
        MiniError::CertExpired
    ));

    // Revoking the publisher (not just the key) blocks an in-window cert.
    let mut revoked = trust.clone();
    revoked.revoke_publisher(PUBLISHER);
    assert!(matches!(
        verify(&pkg.blob, &pkg.signature, &revoked, NOW, HOST).unwrap_err(),
        MiniError::Revoked
    ));
}

#[test]
fn signature_is_bound_to_the_exact_manifest_bytes() {
    let fx = Fixture::new("binding");
    let a = fx.build("1.0.0", Channel::Prod, &[]);
    let b = fx.build_with("1.0.0", Channel::Prod, &[], "other body");
    // Same key, same version, different content: B's signature never covers A.
    assert!(matches!(
        verify(&a.blob, &b.signature, &fx.trust, NOW, HOST).unwrap_err(),
        MiniError::BadSigning
    ));
    // A package with no mini.json at all is not a package.
    let orphan = rebuild(&a.blob, |files| {
        files.remove(MANIFEST_FILE);
    });
    assert!(matches!(
        verify(&orphan, &a.signature, &fx.trust, NOW, HOST).unwrap_err(),
        MiniError::BadPackage(reason) if reason.contains("mini.json")
    ));
    // Truncated / random bytes surface as an error, never a panic.
    assert!(open(&a.blob[..a.blob.len() / 2], HOST).is_err());
    assert!(open(b"not a dpage at all", HOST).is_err());
    assert!(open(&[], HOST).is_err());
    // `open` reports the claims of an unsigned package but installs nothing:
    // its return type carries no proof of verification.
    let inspected = open(&a.blob, HOST).unwrap();
    assert_eq!(inspected.digest, digest_hex(&inspected.manifest_bytes));
    assert_eq!(inspected.manifest.app_id, APP_ID);
}
