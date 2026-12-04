//! G08-01 acceptance: signed package supply chain and crash-safe install.

// 根文件位于 tests/packages/main.rs；由 crates/features/miniapps/tests/packages.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

use std::collections::BTreeMap;

use std::path::PathBuf;

use std::sync::atomic::{AtomicU64, Ordering};

use ed25519_dalek::SigningKey;

use wxlike_dpage::{pack_files, unpack_raw, FileEntry, FileMap};

use wxlike_miniapps::packages::manifest::{digest_hex, MAX_APP_ID_LEN, MAX_NAME_CHARS};

use wxlike_miniapps::packages::{
    build_signed, generate_key, issue_cert, open, pack_unsigned, sign_blob, sign_manifest, verify,
    Channel, FaultPoint, Faults, InstallOutcome, InstalledApp, Installer, Manifest, MiniError,
    PackageSignature, PublisherCert, SignedCert, SignedPackage, TrustStore, COMPLETE_MARKER,
    MANIFEST_FILE, MAX_MANIFEST_BYTES, MAX_PACKAGE_BYTES, MAX_RESOURCES, MAX_RESOURCE_BYTES,
    PIN_FILE,
};

const NOW: u64 = 1_800_000_000;

const HOST: &str = "0.1.0";

const PUBLISHER: &str = "wxlike-labs";

const KEY_ID: &str = "pub-1";

const APP_ID: &str = "com.wxlike.notes";

struct Fixture {
    base: PathBuf,
    source: PathBuf,
    trust: TrustStore,
    signer: SigningKey,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let base = unique(name);
        let source = base.join("source");
        std::fs::create_dir_all(&source).unwrap();
        let root = generate_key();
        let signer = generate_key();
        let cert = PublisherCert {
            publisher: PUBLISHER.into(),
            key_id: KEY_ID.into(),
            public_key: hex::encode(signer.verifying_key().as_bytes()),
            not_before: 0,
            not_after: u64::MAX,
        };
        let signed = issue_cert("root-1", &root, cert).unwrap();
        let mut trust = TrustStore::new("root-1", root.verifying_key());
        trust.enroll(&signed, NOW).unwrap();
        Self {
            base,
            source,
            trust,
            signer,
        }
    }

    fn source(&self, version: &str, body: &str) {
        let assets = self.source.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(
            self.source.join("index.js"),
            format!("onLoad(function(){{ console.log('{version}'); {body} }});"),
        )
        .unwrap();
        std::fs::write(assets.join("app.js"), "console.log('asset');").unwrap();
    }

    fn build(&self, version: &str, channel: Channel, caps: &[&str]) -> SignedPackage {
        self.build_with(version, channel, caps, &format!("v{version}"))
    }

    fn build_with(
        &self,
        version: &str,
        channel: Channel,
        caps: &[&str],
        body: &str,
    ) -> SignedPackage {
        self.source(version, body);
        let template = Manifest {
            app_id: APP_ID.into(),
            name: "笔记".into(),
            version: version.into(),
            min_host: "0.1.0".into(),
            entry: "index.js".into(),
            channel,
            publisher: PUBLISHER.into(),
            capabilities: caps.iter().map(|c| (*c).to_string()).collect(),
            resources: BTreeMap::new(),
        };
        build_signed(&self.source, &template, HOST, &self.signer, KEY_ID).unwrap()
    }

    fn installer(&self, channel: Channel) -> Installer {
        Installer::new(&self.base, channel, self.trust.clone(), HOST)
    }
}

fn unique(name: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    use std::time::{SystemTime, UNIX_EPOCH};
    // The nanosecond stamp is load-bearing: installers keep state on disk
    // (watermarks, version slots), and a CI rerun on the same runner can
    // recycle both the pid and the counter. Reusing a previous run's root
    // would inherit its watermarks and fail the downgrade tests for a reason
    // that has nothing to do with the code under test.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "wxlike-g08-{name}-{}-{nanos}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    // Belt and braces: never start from a directory somebody else left behind.
    let _ = std::fs::remove_dir_all(&path);
    path
}

fn rebuild(blob: &[u8], mutate: impl FnOnce(&mut BTreeMap<String, Vec<u8>>)) -> Vec<u8> {
    let mut files = unpack_raw(blob).unwrap().files;
    mutate(&mut files);
    let map = FileMap(
        files
            .into_iter()
            .map(|(path, data)| FileEntry { path, data })
            .collect(),
    );
    pack_files(map).unwrap()
}

fn installed(outcome: InstallOutcome) -> InstalledApp {
    match outcome {
        InstallOutcome::Installed(app) | InstallOutcome::AlreadyInstalled(app) => app,
    }
}

struct TripAt(FaultPoint);

impl Faults for TripAt {
    fn trip(&mut self, point: FaultPoint) -> Result<(), MiniError> {
        if point == self.0 {
            Err(MiniError::InjectedFault("test"))
        } else {
            Ok(())
        }
    }
}

/// Build a `template` manifest without going through `seal_dir`, so a test can
/// describe a package the packer would never produce (hostile digests,
/// over-budget resource maps, reserved names).
fn template(app_id: &str, version: &str, channel: Channel) -> Manifest {
    Manifest {
        app_id: app_id.into(),
        name: "笔记".into(),
        version: version.into(),
        min_host: "0.1.0".into(),
        entry: "index.js".into(),
        channel,
        publisher: PUBLISHER.into(),
        capabilities: vec!["storage".into()],
        resources: BTreeMap::from([("index.js".into(), digest_hex(b"body"))]),
    }
}

/// Seal `files` into a blob and sign the embedded `mini.json` with the
/// publisher key. This is how a test describes a package `mini pack` refuses
/// to build; the real packer is covered by `build_signed`.
fn craft(
    fx: &Fixture,
    manifest: &Manifest,
    files: BTreeMap<String, Vec<u8>>,
) -> (Vec<u8>, PackageSignature) {
    let manifest_bytes = serde_json::to_vec(manifest).unwrap();
    let mut entries: Vec<FileEntry> = files
        .into_iter()
        .map(|(path, data)| FileEntry { path, data })
        .collect();
    entries.push(FileEntry {
        path: MANIFEST_FILE.into(),
        data: manifest_bytes,
    });
    let blob = pack_files(FileMap(entries)).unwrap();
    let signature = sign_manifest(
        &unpack_raw(&blob).unwrap().files[MANIFEST_FILE],
        &fx.signer,
        KEY_ID,
    );
    (blob, signature)
}

mod disk_layout;
mod install_lifecycle;
mod limits_boundaries;
mod trust_verification;
