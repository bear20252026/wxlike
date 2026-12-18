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

    /// Write the pins atomically: a temp file in the same directory, fsync,
    /// then rename over the old store. A crash mid-write leaves the previous
    /// pins intact instead of a half-written file that reads as "no pins".
    fn save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        let body = serde_json::to_string_pretty(&self.pins)?;
        {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
        }
        match std::fs::rename(&tmp, &self.path) {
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
    let verifier = TofuVerifier {
        provider: provider.clone(),
        pins: Mutex::new(pins),
    };
    let mut crypto = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("protocol versions")?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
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
    Ok(conn)
}

#[derive(Debug)]
struct TofuVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
    pins: Mutex<TofuPins>,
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
        let mut pins = poison(&self.pins);
        pins.check_or_pin(&server_name_key(server_name), &fingerprint)
            .map(|_| ServerCertVerified::assertion())
            .map_err(rustls::Error::General)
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
