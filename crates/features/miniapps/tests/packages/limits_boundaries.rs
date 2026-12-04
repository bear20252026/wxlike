//! limits_boundaries：由 crates/features/miniapps/tests/packages.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：清单/资源/整包/元数据体量边界。

use super::*;

#[test]
fn oversize_manifest_is_refused_before_it_is_parsed() {
    let fx = Fixture::new("manifest-budget");
    let build = |mini_json: Vec<u8>| {
        pack_files(FileMap(vec![
            FileEntry {
                path: MANIFEST_FILE.into(),
                data: mini_json,
            },
            FileEntry {
                path: "index.js".into(),
                data: b"body".to_vec(),
            },
        ]))
        .unwrap()
    };

    // One byte over the cap: refused without deserializing, so a hostile
    // manifest cannot make the host allocate a parse tree first.
    let blob = build(vec![b' '; MAX_MANIFEST_BYTES + 1]);
    let signature = sign_manifest(b"whatever", &fx.signer, KEY_ID);
    assert!(matches!(
        verify(&blob, &signature, &fx.trust, NOW, HOST).unwrap_err(),
        MiniError::BadPackage(reason) if reason.contains("too large")
    ));
    assert!(matches!(
        open(&blob, HOST).unwrap_err(),
        MiniError::BadPackage(reason) if reason.contains("too large")
    ));

    // Exactly at the cap the reader hands the bytes to the parser, which then
    // rejects them on content - the size gate is `>`, not `>=`.
    let blob = build(vec![b' '; MAX_MANIFEST_BYTES]);
    assert!(matches!(
        open(&blob, HOST).unwrap_err(),
        MiniError::BadJson(_)
    ));
}

#[test]
fn per_file_resource_cap_is_enforced_at_the_boundary() {
    let fx = Fixture::new("resource-budget");
    let big = vec![0u8; MAX_RESOURCE_BYTES];
    let mut files = BTreeMap::new();
    files.insert("index.js".to_string(), b"body".to_vec());
    files.insert("big.bin".to_string(), big.clone());
    let mut manifest = template(APP_ID, "1.0.0", Channel::Prod);
    manifest.resources = BTreeMap::from([
        ("index.js".into(), digest_hex(b"body")),
        ("big.bin".into(), digest_hex(&big)),
    ]);
    let (blob, sig) = craft(&fx, &manifest, files.clone());
    // Exactly at the cap: allowed, and it survives full verification.
    assert!(verify(&blob, &sig, &fx.trust, NOW, HOST).is_ok());

    // One byte over: refused by the verifier and by the packer, and nothing
    // reaches the disk either way.
    let mut over = b"body".to_vec();
    over.extend(std::iter::repeat_n(0u8, MAX_RESOURCE_BYTES));
    let mut oversized = manifest.clone();
    oversized
        .resources
        .insert("index.js".into(), digest_hex(&over));
    let mut over_files = files;
    over_files.insert("index.js".into(), over.clone());
    let (blob, sig) = craft(&fx, &oversized, over_files);
    assert!(matches!(
        verify(&blob, &sig, &fx.trust, NOW, HOST).unwrap_err(),
        MiniError::ResourceTooLarge(path, size, limit)
            if path == "index.js" && size == over.len() && limit == MAX_RESOURCE_BYTES
    ));

    let dir = fx.base.join("fat-source");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("index.js"), &over).unwrap();
    std::fs::write(dir.join("sub/big.bin"), &big).unwrap();
    assert!(matches!(
        build_signed(&dir, &template(APP_ID, "1.0.0", Channel::Prod), HOST, &fx.signer, KEY_ID)
            .unwrap_err(),
        MiniError::ResourceTooLarge(path, _, _) if path == "index.js"
    ));
}

#[test]
fn whole_package_budget_is_enforced() {
    let fx = Fixture::new("package-budget");
    let big = vec![0u8; MAX_RESOURCE_BYTES];
    // Five capped files (40 MiB) stay inside the codec's own decompression
    // cap but cross the install budget, so the package layer must be the one
    // that says no.
    let mut files = BTreeMap::new();
    let mut resources = BTreeMap::new();
    for index in 0..5usize {
        let path = format!("blob-{index}.bin");
        resources.insert(path.clone(), digest_hex(&big));
        files.insert(path, big.clone());
    }
    let mut fat = template(APP_ID, "1.0.0", Channel::Prod);
    fat.entry = "blob-0.bin".into();
    fat.resources.clone_from(&resources);
    let (blob, sig) = craft(&fx, &fat, files);
    assert_eq!(
        5 * MAX_RESOURCE_BYTES,
        MAX_PACKAGE_BYTES + MAX_RESOURCE_BYTES
    );
    assert!(matches!(
        verify(&blob, &sig, &fx.trust, NOW, HOST).unwrap_err(),
        MiniError::PackageTooLarge(bytes, limit)
            if bytes == 5 * MAX_RESOURCE_BYTES && limit == MAX_PACKAGE_BYTES
    ));
}

#[test]
fn manifest_shape_limits_are_checked_at_the_boundary() {
    // Resource count: exactly MAX_RESOURCES is fine, one more is not.
    let mut resources = BTreeMap::new();
    resources.insert("index.js".to_string(), digest_hex(b"body"));
    while resources.len() < MAX_RESOURCES {
        resources.insert(format!("r/r-{:06}.js", resources.len()), digest_hex(b"x"));
    }
    let mut full = template(APP_ID, "1.0.0", Channel::Prod);
    full.resources.clone_from(&resources);
    full.validate(HOST).unwrap();
    full.resources
        .insert("one-too-many.js".into(), digest_hex(b"x"));
    assert!(matches!(
        full.validate(HOST).unwrap_err(),
        MiniError::BadManifest("resources")
    ));

    // Resource path length.
    let long = format!("{}/index.js", "a".repeat(wxlike_dpage::MAX_PATH_LEN));
    assert!(long.len() > wxlike_dpage::MAX_PATH_LEN);
    let mut m = template(APP_ID, "1.0.0", Channel::Prod);
    m.entry = long.clone();
    m.resources = BTreeMap::from([(long, digest_hex(b"body"))]);
    assert!(matches!(
        m.validate(HOST).unwrap_err(),
        MiniError::BadManifest("resource path")
    ));

    // Identity lengths.
    let m = template(&"a".repeat(MAX_APP_ID_LEN), "1.0.0", Channel::Prod);
    m.validate(HOST).unwrap();
    let m = template(&"a".repeat(MAX_APP_ID_LEN + 1), "1.0.0", Channel::Prod);
    assert!(matches!(
        m.validate(HOST).unwrap_err(),
        MiniError::BadManifest("app_id")
    ));
    let mut m = template(APP_ID, "1.0.0", Channel::Prod);
    m.name = "x".repeat(MAX_NAME_CHARS);
    m.validate(HOST).unwrap();
    m.name = "x".repeat(MAX_NAME_CHARS + 1);
    assert!(matches!(
        m.validate(HOST).unwrap_err(),
        MiniError::BadManifest("name")
    ));

    // Traversal / absolute / host-anchored entry paths never reach the disk.
    for entry in [
        "../x.js",
        "/x.js",
        "a/../../x.js",
        "C:/x.js",
        "a\\b.js",
        "",
        ".",
    ] {
        let mut m = template(APP_ID, "1.0.0", Channel::Prod);
        m.entry = entry.into();
        m.resources = BTreeMap::from([(entry.into(), digest_hex(b"body"))]);
        assert!(m.validate(HOST).is_err(), "must reject entry {entry:?}");
    }
}

#[test]
fn installer_metadata_names_cannot_be_claimed_by_a_package() {
    let fx = Fixture::new("reserved");
    for name in [COMPLETE_MARKER, PIN_FILE] {
        let mut m = template(APP_ID, "1.0.0", Channel::Prod);
        m.entry = name.into();
        m.resources = BTreeMap::from([(name.to_string(), digest_hex(b"body"))]);
        assert!(
            matches!(
                m.validate(HOST).unwrap_err(),
                MiniError::ReservedResource(path) if path == name
            ),
            "{name} must stay owned by the installer"
        );

        // The packer rejects it too, so a source tree cannot smuggle state
        // files in and have their digests silently overwritten at install.
        let dir = fx.base.join(format!("src-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("index.js"), b"body").unwrap();
        std::fs::write(dir.join(name), b"pretend i am install state").unwrap();
        assert!(matches!(
            build_signed(
                &dir,
                &template(APP_ID, "1.0.0", Channel::Prod),
                HOST,
                &fx.signer,
                KEY_ID
            )
            .unwrap_err(),
            MiniError::ReservedResource(_)
        ));
    }
}
