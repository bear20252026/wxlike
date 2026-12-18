//! 客户端 QUIC 传输：TOFU 证书固定与自适应保活。
//!
//! 服务端 hub 的监听端点（证书生成/持久化）留在 `wxlike-net::transport`。
//! 本模块只包含客户端建连与信任逻辑，生产代码走 [`connect_tofu`]（或
//! `Client::connect_verified`）；跳过校验仅存在于 `insecure-lab` feature。

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use quinn::Connection;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::Digest as _;

/// 客户端的保活与空闲参数：**自适应**（见 [`crate::heartbeat`]）。
///
/// quinn 0.11 的默认值是 `max_idle_timeout = 30s`、`keep_alive_interval = None`——
/// 空闲 30 秒连接就死，且不发包维持 NAT 映射。移动端一进后台必断。
///
/// 现在由 `heartbeat::keepalive()` 给出：间隔 15–60 秒自适应（稳定网络更长、弱网更短），
/// 空闲上限取 3 倍间隔（夹在 45–180 秒）。
pub fn client_transport_config() -> quinn::TransportConfig {
    let (keep_alive, idle) = crate::heartbeat::keepalive();
    let mut cfg = quinn::TransportConfig::default();
    cfg.keep_alive_interval(Some(keep_alive));
    if let Ok(idle) = idle.try_into() {
        cfg.max_idle_timeout(Some(idle));
    }
    cfg
}

/// Connect a client that skips server-cert verification (lab only).
///
/// Production code must call [`connect_tofu`] instead. This is crate-private,
/// and the only callers are the `Client` constructors gated behind the
/// `insecure-lab` cargo feature — so the skip-verify path cannot be reached
/// from a default build.
#[cfg(feature = "insecure-lab")]
pub(crate) async fn connect_insecure(
    server_addr: std::net::SocketAddr,
    server_name: &str,
) -> anyhow::Result<Connection> {
    // rustls 0.23.48 起 `ring::default_provider()` 被标记 deprecated（ring 不支持
    // 后量子算法）；改用官方默认的 aws-lc-rs provider（rustls 默认 feature，
    // 已在本仓 Cargo.lock/Android 三 ABI 构建中，不引入新 C 依赖）。
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut crypto = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("protocol versions")?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(SkipServerVerification::new(provider)))
        .with_no_client_auth();
    crypto.alpn_protocols = vec![b"wxlike/1".to_vec()];

    // 用 `[::]:0` 双栈通配，避免纯 IPv4 绑定在 IPv6-only/双栈主机上连不上。
    let mut endpoint = quinn::Endpoint::client("[::]:0".parse()?).context("client endpoint")?;
    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(crypto)
        .context("quic crypto from rustls config")?;
    let mut client_config = quinn::ClientConfig::new(Arc::new(quic_crypto));
    client_config.transport_config(Arc::new(client_transport_config()));
    endpoint.set_default_client_config(client_config);
    let conn = endpoint
        .connect(server_addr, server_name)
        .context("connect")?
        .await
        .context("handshake")?;
    Ok(conn)
}

// ---------------------------------------------------------------------------
// TOFU (WP-12)
// ---------------------------------------------------------------------------

/// Local pin store for trust-on-first-use: `server name -> fingerprint`.
///
/// The map lives in a small JSON file owned by the client process (for the
/// desktop app, an app-local directory). A missing file is an empty store:
/// the first connection to any name pins what it sees.
#[derive(Debug)]
pub struct TofuPins {
    path: PathBuf,
    pins: HashMap<String, String>,
}

fn poison<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Why a pin store could not be trusted (M-04).
///
/// A missing file is *not* an error: that is the first connection, which pins
/// what it sees. Everything else (unreadable file, malformed JSON) is an error
/// because silently starting from an empty trust set would forget every pin
/// that was already earned.
#[derive(Debug)]
pub enum PinStoreError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Corrupt {
        path: PathBuf,
        detail: String,
    },
}

impl std::fmt::Display for PinStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "pin store {} is unreadable: {source}", path.display())
            }
            Self::Corrupt { path, detail } => write!(
                f,
                "pin store {} is corrupt ({detail}); refusing to connect. Delete the file to re-pin.",
                path.display()
            ),
        }
    }
}

impl std::error::Error for PinStoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Corrupt { .. } => None,
        }
    }
}

impl TofuPins {
    /// Lenient loader for diagnostics and tests: a corrupt or unreadable file
    /// reads as an empty store. Never use this to make a trust decision — the
    /// connection path goes through [`TofuPins::load_checked`].
    pub fn load(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        match Self::load_checked(&path) {
            Ok(store) => store,
            Err(e) => {
                // Never silent: a corrupt store read through this lenient path
                // is still worth a line on stderr.
                eprintln!("[tofu] ignoring pin store: {e}");
                Self {
                    path,
                    pins: HashMap::new(),
                }
            }
        }
    }

    /// Strict loader: missing file = empty store (first connection), any other
    /// read error or malformed JSON is surfaced so the caller can fail closed.
    pub fn load_checked(path: impl AsRef<Path>) -> Result<Self, PinStoreError> {
        let path = path.as_ref().to_path_buf();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    path,
                    pins: HashMap::new(),
                })
            }
            Err(source) => return Err(PinStoreError::Io { path, source }),
        };
        let pins: HashMap<String, String> =
            serde_json::from_str(&text).map_err(|e| PinStoreError::Corrupt {
                path: path.clone(),
                detail: e.to_string(),
            })?;
        Ok(Self { path, pins })
    }

    /// `Ok(true)` = freshly pinned, `Ok(false)` = pin already matched,
    /// `Err` = pinned fingerprint differs (possible MITM or cert rotation).
    ///
    /// 注意：这是**独立工具/测试入口**，握手路径 [`connect_tofu`] 不调用它——
    /// 握手回调里只做纯内存 [`TofuPins::check`]，指纹在 TLS 握手完全成功后才
    /// 由 [`TofuVerifier::commit_pending`] 落盘（issue #634 P1-4）。
    pub fn check_or_pin(&mut self, server_name: &str, fingerprint: &str) -> Result<bool, String> {
        match self.pins.get(server_name) {
            Some(pinned) if pinned == fingerprint => Ok(false),
            Some(pinned) => Err(format!(
                "certificate fingerprint changed for '{server_name}': pinned {pinned}, saw {fingerprint}"
            )),
            None => {
                self.pins
                    .insert(server_name.to_string(), fingerprint.to_string());
                // Persist before reporting success: a pin that only lives in
                // memory would be forgotten on the next process start, and the
                // next connection would trust whatever it sees (TOFU reset).
                if let Err(e) = self.save() {
                    self.pins.remove(server_name);
                    return Err(format!("could not persist pin for '{server_name}': {e}"));
                }
                Ok(true)
            }
        }
    }

    /// 纯内存判定，**绝不写盘**：rustls 握手回调（`verify_server_cert`）里使用。
    /// 首次见到返回 [`PinCheck::New`]，由调用方先 [`TofuPins::remember`] 暂存，
    /// 等握手签名校验与连接建立全部成功后再提交落盘——伪造证书不会在握手
    /// 失败前被钉住（issue #634 P1-4）。
    pub(crate) fn check(&self, server_name: &str, fingerprint: &str) -> Result<PinCheck, String> {
        match self.pins.get(server_name) {
            Some(pinned) if pinned == fingerprint => Ok(PinCheck::Matched),
            Some(pinned) => Err(format!(
                "certificate fingerprint changed for '{server_name}': pinned {pinned}, saw {fingerprint}"
            )),
            None => Ok(PinCheck::New),
        }
    }

    /// 把首次见到的指纹只记入内存；落盘由 [`TofuVerifier::commit_pending`] 负责。
    pub(crate) fn remember(&mut self, server_name: &str, fingerprint: &str) {
        self.pins
            .insert(server_name.to_string(), fingerprint.to_string());
    }

    /// Write the pins atomically: a unique temp file in the same directory,
    /// fsync, then rename over the old store. A crash mid-write leaves the
    /// previous pins intact instead of a half-written file that reads as
    /// "no pins".
    ///
    /// 临时文件名带 pid+nanos，避免多个连接/进程共用固定 `.tmp` 互相截断；
    /// 写前合并磁盘最新内容，避免全量覆写丢掉并发新增的钉扎（issue #634 P1-4）。
    fn save(&self) -> std::io::Result<()> {
        Self::write_atomic(&self.path, &self.pins)
    }

    /// 原子写盘的无状态实现：合并磁盘已有钉扎 → 唯一临时文件 → fsync → rename。
    pub(crate) fn write_atomic(path: &Path, pins: &HashMap<String, String>) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        // 合并磁盘最新快照：多个连接/进程各自持有启动时的内存副本，直接全量
        // 覆写会丢失其他连接并发新增的钉扎。磁盘已有键全部保留，本次内存值
        // 对同名键优先（本次连接刚验证过的指纹）。
        let mut merged = pins.clone();
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(disk) = serde_json::from_str::<HashMap<String, String>>(&text) {
                for (k, v) in disk {
                    merged.entry(k).or_insert(v);
                }
            }
        }
        let body = serde_json::to_string_pretty(&merged).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("serialize pin store: {e}"),
            )
        })?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("pins.json");
        let tmp = path.with_file_name(format!("{file_name}.tmp.{}.{nanos}", std::process::id()));
        {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
        }
        match std::fs::rename(&tmp, path) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn len(&self) -> usize {
        self.pins.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pins.is_empty()
    }
}

/// 握手回调里的纯内存判定结果（不代表已落盘）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinCheck {
    /// 指纹与已钉扎值一致。
    Matched,
    /// 首次见到该名字，待握手成功后提交。
    New,
}

/// SHA-256 of the DER encoding, hex-encoded: the fingerprint we pin.
pub fn cert_fingerprint(cert: &CertificateDer<'_>) -> String {
    let digest = sha2::Sha256::digest(cert.as_ref());
    hex::encode(digest)
}

/// Connect with trust-on-first-use against `pins_path` (WP-12).
///
/// First connection to `server_name` records the server certificate's
/// fingerprint; later connections refuse any different certificate.
pub async fn connect_tofu(
    server_addr: std::net::SocketAddr,
    server_name: &str,
    pins_path: impl AsRef<Path>,
) -> anyhow::Result<Connection> {
    // rustls 0.23.48 起 `ring::default_provider()` 被标记 deprecated（ring 不支持
    // 后量子算法）；改用官方默认的 aws-lc-rs provider（rustls 默认 feature，
    // 已在本仓 Cargo.lock/Android 三 ABI 构建中，不引入新 C 依赖）。
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    // Fail closed on an unreadable/corrupt pin store (M-04): an empty trust set
    // would silently re-pin whatever this connection sees.
    let pins = TofuPins::load_checked(pins_path).context("pin store")?;
    // 保留 Arc 句柄：握手成功后由 connect_tofu 显式提交 pending 钉扎。
    let verifier = Arc::new(TofuVerifier::new(provider.clone(), pins));
    let mut crypto = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("protocol versions")?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();
    crypto.alpn_protocols = vec![b"wxlike/1".to_vec()];

    // 用 `[::]:0` 双栈通配，避免纯 IPv4 绑定在 IPv6-only/双栈主机上连不上。
    let mut endpoint = quinn::Endpoint::client("[::]:0".parse()?).context("client endpoint")?;
    let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(crypto)
        .context("quic crypto from rustls config")?;
    let mut client_config = quinn::ClientConfig::new(Arc::new(quic_crypto));
    client_config.transport_config(Arc::new(client_transport_config()));
    endpoint.set_default_client_config(client_config);
    let conn = endpoint
        .connect(server_addr, server_name)
        .context("connect")?
        .await
        .map_err(|e| anyhow::anyhow!("handshake rejected: {e}"))?;
    // connect().await 返回即 TLS 握手（含证书链与签名校验）完整成功；
    // 此时才把首次钉扎原子落盘。握手失败会在上面的 `?` 处返回，伪造证书
    // 不会被写入（issue #634 P1-4）。落盘失败同样 fail-closed：放弃连接。
    verifier.commit_pending().await?;
    Ok(conn)
}

#[derive(Debug)]
struct TofuVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
    pins: Mutex<TofuPins>,
    /// 首次见到、待握手成功后提交的 `(server_name, fingerprint)`。
    /// 握手失败时 verifier 随连接丢弃，pending 永不落盘。
    pending: Mutex<Option<(String, String)>>,
}

impl TofuVerifier {
    fn new(provider: Arc<rustls::crypto::CryptoProvider>, pins: TofuPins) -> Self {
        Self {
            provider,
            pins: Mutex::new(pins),
            pending: Mutex::new(None),
        }
    }

    /// 握手成功后把 pending 钉扎原子写入磁盘（阻塞 IO 放到 blocking 线程池，
    /// 避免在 Tokio worker 上同步 fsync）。
    async fn commit_pending(&self) -> anyhow::Result<()> {
        let pending = poison(&self.pending).take();
        let Some((name, fingerprint)) = pending else {
            return Ok(());
        };
        let (path, pins) = {
            let guard = poison(&self.pins);
            (guard.path().to_path_buf(), guard.pins.clone())
        };
        let path_for_task = path.clone();
        let write =
            tokio::task::spawn_blocking(move || TofuPins::write_atomic(&path_for_task, &pins));
        write
            .await
            .map_err(|e| anyhow::anyhow!("pin persist task panicked: {e}"))?
            .map_err(|e| {
                anyhow::anyhow!("could not persist pin for '{name}' ({fingerprint}): {e}")
            })?;
        // pending 已在开头 take 取出；提交成功即完成，无需再写回。
        Ok(())
    }
}

fn server_name_key(name: &ServerName<'_>) -> String {
    match name {
        ServerName::DnsName(d) => d.as_ref().to_string(),
        ServerName::IpAddress(ip) => format!("{ip:?}"),
        _ => String::new(),
    }
}

impl ServerCertVerifier for TofuVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fingerprint = cert_fingerprint(end_entity);
        let name = server_name_key(server_name);
        let mut pins = poison(&self.pins);
        match pins.check(&name, &fingerprint) {
            Ok(PinCheck::Matched) => Ok(ServerCertVerified::assertion()),
            Ok(PinCheck::New) => {
                // 只暂存到内存：真正落盘发生在握手成功后的 commit_pending。
                pins.remember(&name, &fingerprint);
                *poison(&self.pending) = Some((name, fingerprint));
                Ok(ServerCertVerified::assertion())
            }
            Err(e) => Err(rustls::Error::General(e)),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        // Unlike the skip-verify verifier, TOFU is a real trust decision, so
        // the handshake signature is actually checked.
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_pin_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "wxlike-tofu-{tag}-{}-{nanos}.json",
            std::process::id()
        ))
    }

    /// 握手回调里的 `check` 必须是纯内存判定：首次见到指纹时文件不得被写入，
    /// 落盘只发生在显式 save/commit 之后（issue #634 P1-4）。
    #[test]
    fn new_pin_is_not_written_until_explicit_save() {
        let path = temp_pin_path("pending");
        let mut pins = TofuPins::load_checked(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(pins.check("example.com", "fp1").unwrap(), PinCheck::New);
        assert!(
            !path.exists(),
            "check must not persist before handshake success"
        );
        pins.remember("example.com", "fp1");
        assert!(!path.exists(), "remember is memory-only");
        pins.save().unwrap();
        assert!(path.exists());
        let reloaded = TofuPins::load_checked(&path).unwrap();
        assert_eq!(reloaded.len(), 1);
        assert_eq!(
            reloaded.check("example.com", "fp1").unwrap(),
            PinCheck::Matched
        );
        let _ = std::fs::remove_file(&path);
    }

    /// 指纹不一致必须报错且不得替换/写入既有钉扎（伪造证书不落盘）。
    #[test]
    fn mismatch_is_reported_and_never_mutates() {
        let path = temp_pin_path("mismatch");
        let mut pins = TofuPins::load_checked(&path).unwrap();
        pins.remember("example.com", "good");
        pins.save().unwrap();

        let mut pins = TofuPins::load_checked(&path).unwrap();
        let err = pins.check("example.com", "evil").unwrap_err();
        assert!(err.contains("changed"), "got: {err}");
        assert_eq!(
            pins.check("example.com", "good").unwrap(),
            PinCheck::Matched,
            "the original pin must survive a mismatch attempt"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// 两个持有旧快照的实例并发保存时，写前合并磁盘内容，不得全量覆写丢钉扎；
    /// 唯一临时文件名不得残留（issue #634 P1-4）。
    #[test]
    fn stale_snapshot_saves_merge_instead_of_losing_pins() {
        let path = temp_pin_path("merge");
        let mut a = TofuPins::load_checked(&path).unwrap();
        let mut b = TofuPins::load_checked(&path).unwrap();
        a.remember("a.example", "fp-a");
        a.save().unwrap();
        // b 仍持有启动时的空快照，保存时必须合并磁盘上的 a 钉扎。
        b.remember("b.example", "fp-b");
        b.save().unwrap();

        let merged = TofuPins::load_checked(&path).unwrap();
        assert_eq!(
            merged.len(),
            2,
            "merge-on-write must preserve concurrent pins"
        );
        assert_eq!(
            merged.check("a.example", "fp-a").unwrap(),
            PinCheck::Matched
        );
        assert_eq!(
            merged.check("b.example", "fp-b").unwrap(),
            PinCheck::Matched
        );

        let prefix = format!("{}.tmp.", path.file_name().unwrap().to_string_lossy());
        let leftovers = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with(&prefix))
            .count();
        assert_eq!(leftovers, 0, "unique temp files must be renamed away");
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(feature = "insecure-lab")]
#[derive(Debug)]
struct SkipServerVerification {
    provider: Arc<rustls::crypto::CryptoProvider>,
}

#[cfg(feature = "insecure-lab")]
impl SkipServerVerification {
    fn new(provider: Arc<rustls::crypto::CryptoProvider>) -> Self {
        Self { provider }
    }
}

#[cfg(feature = "insecure-lab")]
impl ServerCertVerifier for SkipServerVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
