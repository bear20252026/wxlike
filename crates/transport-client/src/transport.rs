//! 客户端 QUIC 传输：TOFU 证书固定与自适应保活。
//!
//! 服务端 hub 的监听端点（证书生成/持久化）留在 `wxlike-net::transport`。
//! 本模块只包含客户端建连与信任逻辑，生产代码走 [`connect_tofu`]（或
//! `Client::connect_verified`）；跳过校验仅存在于 `insecure-lab` feature。

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

/// 按目标地址族选择客户端本地 UDP 绑定地址。
///
/// 无条件绑定 `[::]:0` 在纯 IPv4 主机（无 IPv6 栈）、`net.ipv6.bindv6only=1`
/// 或 Windows（默认 `IPV6_V6ONLY=1`）上无法连到 IPv4 目标（issue #653 问题 8）。
/// 按目标族绑定：IPv4 目标 → `0.0.0.0:0`，IPv6 目标 → `[::]:0`。用类型化
/// [`std::net::SocketAddr`] 构造，不存在字符串解析失败被静默误绑的可能。
fn client_bind_addr(server_addr: std::net::SocketAddr) -> std::net::SocketAddr {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    match server_addr.ip() {
        IpAddr::V4(_) => std::net::SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        IpAddr::V6(_) => std::net::SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    }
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

    // 按目标地址族绑定：IPv4 目标绑 0.0.0.0:0，IPv6 目标绑 [::]:0，
    // 避免无条件 [::]:0 在纯 IPv4 / bindv6only=1 / Windows 上连 IPv4 失败。
    let bind_addr = client_bind_addr(server_addr);
    let mut endpoint = quinn::Endpoint::client(bind_addr).context("client endpoint")?;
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

/// 跨进程文件锁的重试间隔与最长等待（仅用 std 稳定文件锁 API，无新依赖）。
const PIN_LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(50);
const PIN_LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// 锁文件守卫：持有打开的 [`std::fs::File`] 作为 OS 文件锁句柄，锁在 guard
/// 存活期间保持；drop 时关闭句柄，OS 自动释放（进程崩溃也由内核回收）。
///
/// 锁语义基于 OS 文件锁（`File::try_lock`，Unix `flock` / Windows `LockFileEx`），
/// 而非文件存在性：崩溃残留的锁文件不会阻止新进程获取。锁文件长期保留、drop 时
/// **不删除**——删除后、新进程 open 前存在 inode 竞争窗口，且残留文件本身无害
/// （issue #653 项2）。
#[derive(Debug)]
struct PinFileLock {
    file: std::fs::File,
    path: PathBuf,
}

impl PinFileLock {
    fn new(file: std::fs::File, path: PathBuf) -> Self {
        Self { file, path }
    }
}

impl Drop for PinFileLock {
    fn drop(&mut self) {
        // 显式解锁是 best-effort：File 关闭时 OS 同样会释放锁；解锁失败只记录，
        // 不 panic、不掩盖。锁文件不删除（见结构体文档的 inode 竞争说明）。
        if let Err(e) = self.file.unlock() {
            eprintln!(
                "[tofu] failed to release pin lock {}: {e}",
                self.path.display()
            );
        }
    }
}

/// 打开（不存在则创建，不截断）锁文件并以 `try_lock` 非阻塞尝试获取 OS 排他锁。
/// 已被占用（`WouldBlock`）时按固定间隔重试，超过 `timeout` 返回 `TimedOut`；
/// 打开/加锁的其他 IO 错误显式传播，绝不吞错。
fn acquire_pin_lock(lock_path: &Path, timeout: Duration) -> std::io::Result<PinFileLock> {
    let start = Instant::now();
    // 锁文件长期存在：create(true) 但不 truncate，保留可能写入的诊断内容。
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    loop {
        // `File::try_lock` 返回 `Result<(), std::fs::TryLockError>`（非 io::Result）：
        // 占用是独立的 `WouldBlock` 变体，其余 IO 错误在 `Error(io::Error)` 中显式传播。
        match file.try_lock() {
            Ok(()) => return Ok(PinFileLock::new(file, lock_path.to_path_buf())),
            Err(std::fs::TryLockError::WouldBlock) => {
                if start.elapsed() >= timeout {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        format!(
                            "timed out after {}s waiting for pin store lock {}",
                            timeout.as_secs(),
                            lock_path.display()
                        ),
                    ));
                }
                std::thread::sleep(PIN_LOCK_RETRY_INTERVAL);
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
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

/// 持锁后读盘：损坏/不可解析必须 fail-closed，绝不能把损坏 JSON 当成空库覆盖，
/// 否则已 earned 的钉扎会被一次写盘清空（TOFU 重置）；仅 NotFound 返回 None。
fn read_pin_store_disk(path: &Path) -> std::io::Result<Option<HashMap<String, String>>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let parsed = serde_json::from_str::<HashMap<String, String>>(&text).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "pin store {} is corrupt ({e}); refusing to overwrite",
                path.display()
            ),
        )
    })?;
    Ok(Some(parsed))
}

/// 磁盘为权威快照：磁盘已有键全部保留；本次内存仅补充磁盘缺失的键。
/// 同键指纹不一致说明内存是陈旧快照（或证书冲突），拒绝覆盖而不是用旧值
/// 顶掉磁盘上更新的指纹（issue #653 问题 8）。
fn merge_pin_store(
    disk: Option<HashMap<String, String>>,
    pins: &HashMap<String, String>,
) -> std::io::Result<HashMap<String, String>> {
    let mut merged = disk.unwrap_or_default();
    for (k, v) in pins {
        match merged.get(k) {
            Some(disk_v) if disk_v == v => {}
            Some(disk_v) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("refusing to overwrite pin for '{k}': disk has {disk_v:?}, memory has {v:?}; re-read the store before writing"),
                ));
            }
            None => {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(merged)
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
    /// 握手回调里只做纯内存 `TofuPins::check`，指纹在 TLS 握手完全成功后才
    /// 由 `TofuVerifier::commit_pending` 落盘（issue #634 P1-4）。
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

    /// 原子写盘的无状态实现：跨进程锁 → 持锁重读磁盘 → 严格合并 → 唯一临时文件
    /// → fsync → rename。
    pub(crate) fn write_atomic(path: &Path, pins: &HashMap<String, String>) -> std::io::Result<()> {
        Self::write_atomic_with_lock_timeout(path, pins, PIN_LOCK_TIMEOUT)
    }

    /// 同 [`Self::write_atomic`]，但锁等待超时可注入（仅测试用短超时，避免慢测试）。
    fn write_atomic_with_lock_timeout(
        path: &Path,
        pins: &HashMap<String, String>,
        lock_timeout: Duration,
    ) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("pins.json");
        let lock_path = path.with_file_name(format!("{file_name}.lock"));
        // 跨进程互斥：锁覆盖「读盘 → 合并 → 写临时文件 → rename」整段临界区。
        let _lock = acquire_pin_lock(&lock_path, lock_timeout)?;

        // 持锁后重新读盘并严格合并：损坏/陈旧冲突都 fail-closed（见辅助函数）。
        let disk = read_pin_store_disk(path)?;
        let merged = merge_pin_store(disk, pins)?;

        let body = serde_json::to_string_pretty(&merged)
            .map_err(|e| std::io::Error::other(format!("serialize pin store: {e}")))?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = path.with_file_name(format!("{file_name}.tmp.{}.{nanos}", std::process::id()));
        {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
        }
        match std::fs::rename(&tmp, path) {
            Ok(()) => Ok(()),
            Err(e) => {
                // 主错误已通过 Err(e) 传播；临时文件清理失败仅记录，不掩盖 rename 错误。
                if let Err(cleanup) = std::fs::remove_file(&tmp) {
                    eprintln!(
                        "[tofu] failed to remove temp pin file {}: {cleanup}",
                        tmp.display()
                    );
                }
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

    // 按目标地址族绑定：IPv4 目标绑 0.0.0.0:0，IPv6 目标绑 [::]:0，
    // 避免无条件 [::]:0 在纯 IPv4 / bindv6only=1 / Windows 上连 IPv4 失败。
    let bind_addr = client_bind_addr(server_addr);
    let mut endpoint = quinn::Endpoint::client(bind_addr).context("client endpoint")?;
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

        let pins = TofuPins::load_checked(&path).unwrap();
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

    /// 客户端本地绑定地址必须跟随目标地址族：IPv4 目标绑 0.0.0.0:0，
    /// IPv6 目标绑 [::]:0，避免无条件 [::]:0 在纯 IPv4/Windows 上失败。
    #[test]
    fn client_bind_addr_follows_target_family() {
        let v4: std::net::SocketAddr = "127.0.0.1:443".parse().unwrap();
        assert_eq!(
            client_bind_addr(v4),
            "0.0.0.0:0".parse::<std::net::SocketAddr>().unwrap()
        );
        let v6: std::net::SocketAddr = "[::1]:443".parse().unwrap();
        assert_eq!(
            client_bind_addr(v6),
            "[::]:0".parse::<std::net::SocketAddr>().unwrap()
        );
    }

    /// 磁盘钉扎文件损坏/不可解析时必须 fail-closed 报错，绝不能当成空库覆盖。
    #[test]
    fn write_atomic_rejects_corrupt_disk_instead_of_overwriting() {
        let path = temp_pin_path("corrupt");
        std::fs::write(&path, "{not valid json").unwrap();
        let before = std::fs::read_to_string(&path).unwrap();

        let pins = HashMap::from([("k".to_string(), "fp".to_string())]);
        let err = TofuPins::write_atomic(&path, &pins).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);

        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after, before, "corrupt store must never be overwritten");
        let _ = std::fs::remove_file(&path);
    }

    /// 同键磁盘指纹与陈旧内存快照冲突时必须拒绝覆盖，磁盘新指纹优先。
    #[test]
    fn write_atomic_rejects_stale_fingerprint_conflict() {
        let path = temp_pin_path("conflict");
        let disk = HashMap::from([("k".to_string(), "disk-fp".to_string())]);
        std::fs::write(&path, serde_json::to_string(&disk).unwrap()).unwrap();

        let stale = HashMap::from([("k".to_string(), "stale-fp".to_string())]);
        let err = TofuPins::write_atomic(&path, &stale).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);

        let on_disk: HashMap<String, String> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            on_disk.get("k").unwrap(),
            "disk-fp",
            "disk fingerprint wins"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// 锁被另一真实 OS 句柄持有时，超时后必须 fail-closed，而不是无锁写入。
    #[test]
    fn write_atomic_lock_timeout_fails_closed() {
        let path = temp_pin_path("locktimeout");
        let lock_path = path.with_file_name(format!(
            "{}.lock",
            path.file_name().unwrap().to_string_lossy()
        ));
        // 真实持有 OS 排他锁（仅创建空文件在新语义下不构成占用），模拟另一进程持锁写入。
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .unwrap();
        holder.lock().unwrap();

        let pins = HashMap::from([("k".to_string(), "fp".to_string())]);
        let err = TofuPins::write_atomic_with_lock_timeout(
            &path,
            &pins,
            std::time::Duration::from_millis(100),
        )
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            !path.exists(),
            "timed-out write must not create the pin store"
        );

        holder.unlock().unwrap();
        drop(holder);
        let _ = std::fs::remove_file(&lock_path);
        let _ = std::fs::remove_file(&path);
    }

    /// 项2(a)：崩溃恢复——锁文件残留旧 PID/陈旧内容但无 OS 锁时，
    /// 新进程必须能正常获取/释放，不能被文件存在性永久卡住。
    #[test]
    fn stale_lock_file_without_os_lock_is_acquired_after_crash() {
        let lock_path = temp_pin_path("stale");
        std::fs::write(
            &lock_path,
            b"pid=999999 stale lock left by a crashed process\n",
        )
        .unwrap();
        let lock = acquire_pin_lock(&lock_path, std::time::Duration::from_secs(1)).unwrap();
        drop(lock);
        // 释放后再次获取也成功（guard drop 已释放 OS 锁）。
        let again = acquire_pin_lock(&lock_path, std::time::Duration::from_secs(1)).unwrap();
        drop(again);
        let _ = std::fs::remove_file(&lock_path);
    }

    /// 项2(b)：另一 File 句柄真实持锁时，当前获取必须在注入的短超时内
    /// TimedOut/失败，而不是被陈旧文件内容骗过或无限阻塞。
    #[test]
    fn held_os_lock_blocks_second_acquirer_with_short_timeout() {
        let lock_path = temp_pin_path("held");
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .unwrap();
        holder.lock().unwrap();

        let start = std::time::Instant::now();
        let err = acquire_pin_lock(&lock_path, std::time::Duration::from_millis(100)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            start.elapsed() >= std::time::Duration::from_millis(100),
            "must wait for the injected timeout before failing"
        );

        holder.unlock().unwrap();
        drop(holder);
        let _ = std::fs::remove_file(&lock_path);
    }

    /// 项2(c)：PinFileLock drop 后 OS 锁释放，可立即再次获取；
    /// 锁文件保留在磁盘上（不删除，避免 inode 竞争）。
    #[test]
    fn pin_lock_reacquirable_after_guard_drop() {
        let lock_path = temp_pin_path("reacquire");
        let first = acquire_pin_lock(&lock_path, std::time::Duration::from_secs(1)).unwrap();
        drop(first);
        let second = acquire_pin_lock(&lock_path, std::time::Duration::from_secs(1)).unwrap();
        drop(second);
        assert!(
            lock_path.exists(),
            "lock file is kept on disk; the OS lock is what matters"
        );
        let _ = std::fs::remove_file(&lock_path);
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
