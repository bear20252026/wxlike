//! disk_layout：由 crates/features/miniapps/tests/packages.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：dev/prod 目录隔离与陈旧 blob 签名。

use super::*;

#[test]
fn dev_and_prod_roots_stay_separate_on_disk() {
    let fx = Fixture::new("roots");
    let dev = fx.build("1.0.0", Channel::Dev, &[]);
    let prod = fx.build("1.0.0", Channel::Prod, &[]);
    let mut dev_inst = fx.installer(Channel::Dev);
    let app = installed(dev_inst.install(&dev.blob, &dev.signature, NOW).unwrap());
    assert!(app.path.starts_with(fx.base.join("dev")));
    assert!(!fx.base.join("prod").join("apps").exists());

    let mut prod_inst = fx.installer(Channel::Prod);
    assert!(matches!(
        prod_inst
            .install(&dev.blob, &dev.signature, NOW)
            .unwrap_err(),
        MiniError::WrongChannel(_, _)
    ));
    let prod_app = installed(prod_inst.install(&prod.blob, &prod.signature, NOW).unwrap());
    assert!(prod_app.path.starts_with(fx.base.join("prod")));
    // Each root keeps its own watermark, so a dev install cannot raise the
    // production floor (and vice versa).
    assert_eq!(
        dev_inst.watermark(APP_ID).unwrap().as_deref(),
        Some("1.0.0")
    );
    assert_eq!(
        prod_inst.watermark(APP_ID).unwrap().as_deref(),
        Some("1.0.0")
    );

    // Only the declared files exist on disk, plus the installer's own marker.
    let mut names: Vec<String> = std::fs::read_dir(&prod_app.path)
        .unwrap()
        .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            COMPLETE_MARKER.to_string(),
            "assets".to_string(),
            "index.js".to_string(),
            MANIFEST_FILE.to_string()
        ]
    );
}

#[test]
fn unsigned_or_stale_blobs_cannot_be_signed_or_installed() {
    let fx = Fixture::new("sign-gate");
    let pkg = fx.build("1.0.0", Channel::Prod, &[]);
    // `mini sign` refuses to attest a blob whose manifest lies.
    let broken = rebuild(&pkg.blob, |files| {
        files.insert("payload.sh".into(), b"echo pwned".to_vec());
    });
    assert!(matches!(
        sign_blob(&broken, HOST, &fx.signer, KEY_ID).unwrap_err(),
        MiniError::ExtraResource(path) if path == "payload.sh"
    ));
    // A manifest below the host floor cannot be signed either.
    let old_host = rebuild(&pkg.blob, |files| {
        let mut value: serde_json::Value =
            serde_json::from_slice(files.get(MANIFEST_FILE).unwrap()).unwrap();
        value["min_host"] = "9.0.0".into();
        files.insert(MANIFEST_FILE.into(), serde_json::to_vec(&value).unwrap());
    });
    assert!(matches!(
        sign_blob(&old_host, HOST, &fx.signer, KEY_ID).unwrap_err(),
        MiniError::HostTooOld(_, _)
    ));
    // pack_unsigned is not a release artefact: without a signature nothing
    // installs, and the blob itself is byte-identical to the signed one.
    let packed =
        pack_unsigned(&fx.source, &template(APP_ID, "1.0.0", Channel::Prod), HOST).unwrap();
    assert!(matches!(
        verify(&packed.blob, &pkg.signature, &fx.trust, NOW, HOST).unwrap_err(),
        MiniError::BadSigning | MiniError::UntrustedPublisher
    ));
}
