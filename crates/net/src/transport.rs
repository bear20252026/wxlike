//! 服务端 QUIC 传输：自签证书生成与端点装配。
//!
//! 客户端信任逻辑（TOFU / 跳过校验）与自适应心跳在 `wxlike-transport-client`；
//! 这里只保留 hub 监听端需要的传输配置与证书持久化。

use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use sha2::Digest as _;

/// SHA-256 of the DER encoding, hex-encoded: 服务端日志里对照的证书指纹。
fn cert_fingerprint(cert: &CertificateDer<'_>) -> String {
    let digest = sha2::Sha256::digest(cert.as_ref());
    hex::encode(digest)
}

/// 服务端的保活与空闲参数：**固定**。
///
/// 服务端不主动探测（`keep_alive_interval = None`），只给一个空闲上限：
/// QUIC 的空闲超时按两端取小，所以这里的 90 秒同时是"客户端把心跳拉到 3 分钟"
/// 这类错误配置的兜底——服务端不会因为对端配置离谱就永远留着死连接。
pub fn server_transport_config() -> quinn::TransportConfig {
    let mut cfg = quinn::TransportConfig::default();
    if let Ok(idle) = std::time::Duration::from_secs(90).try_into() {
        cfg.max_idle_timeout(Some(idle));
    }
    cfg
}

/// 与 [`make_server_endpoint`] 相同，但**证书持久化**在 `dir` 里（issue #12）。
///
/// 首次调用生成自签证书并写 `quic-cert.der` / `quic-key.der`，之后每次启动复用。
/// 这样客户端 pin 的叶证书指纹在重启后仍然匹配——否则"服务端正常重启"与
/// "有人换了证书"在客户端看起来完全一样，TOFU 就退化成了每次都要重新信任。
///
/// 目录不可写时**直接失败**，不悄悄退回"每次生成新证书"：那会把一个部署问题
/// 变成"所有人下次连不上"。
pub fn make_server_endpoint_persistent(
    addr: std::net::SocketAddr,
    dir: &Path,
) -> anyhow::Result<quinn::Endpoint> {
    std::fs::create_dir_all(dir).with_context(|| format!("create cert dir {}", dir.display()))?;
    let cert_path = dir.join("quic-cert.der");
    let key_path = dir.join("quic-key.der");

    let (cert_der, key_der) = match (cert_path.exists(), key_path.exists()) {
        (true, true) => {
            let cert = std::fs::read(&cert_path)
                .with_context(|| format!("read {}", cert_path.display()))?;
            let key = std::fs::read(&key_path)
                .with_context(|| format!("read {}", key_path.display()))?;
            (CertificateDer::from(cert), PrivatePkcs8KeyDer::from(key))
        }
        (false, false) => {
            let ck =
                rcgen::generate_simple_self_signed(vec!["localhost".into(), "wxlike.dev".into()])?;
            let cert = ck.cert.der().to_vec();
            // rcgen 0.14：CertifiedKey 的字段 key_pair → signing_key（类型仍是 KeyPair）。
            let key = ck.signing_key.serialize_der();
            std::fs::write(&cert_path, &cert)
                .with_context(|| format!("write {}", cert_path.display()))?;
            std::fs::write(&key_path, &key)
                .with_context(|| format!("write {}", key_path.display()))?;
            tracing::info!(
                cert = %cert_path.display(),
                fingerprint = %cert_fingerprint(&CertificateDer::from(cert.clone())),
                "generated a new QUIC certificate (first start in this data dir)"
            );
            (CertificateDer::from(cert), PrivatePkcs8KeyDer::from(key))
        }
        // 一半有一半没有：说明有人删了其中一个。不能猜，否则会生成新证书
        // 让所有客户端被 pin 拒绝，而日志里看不出为什么。
        (c, k) => anyhow::bail!(
            "incomplete QUIC cert material in {}: cert={c} key={k}；             要么两个都保留，要么两个都删掉重新生成（后者会让客户端需要重新 pin）",
            dir.display()
        ),
    };

    endpoint_from_cert(addr, cert_der, key_der)
}

/// Bind a QUIC endpoint that accepts connections with a fresh self-signed cert.
///
/// **每次调用都换证书**，只适合测试：客户端按 TOFU 记住叶证书指纹，
/// 服务端一重启指纹就变，旧客户端会遭遇与中间人攻击一模一样的拒绝。
/// 生产用 [`make_server_endpoint_persistent`]。
pub fn make_server_endpoint(addr: std::net::SocketAddr) -> anyhow::Result<quinn::Endpoint> {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".into(), "wxlike.dev".into()])?;
    endpoint_from_cert(
        addr,
        ck.cert.der().clone(),
        PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()),
    )
}

/// 用给定的证书/私钥 bind 端点。两条入口（每次新建 / 持久化）共用这段。
fn endpoint_from_cert(
    addr: std::net::SocketAddr,
    cert_der: CertificateDer<'static>,
    key_der: PrivatePkcs8KeyDer<'static>,
) -> anyhow::Result<quinn::Endpoint> {
    // rustls 0.23.48 起 `ring::default_provider()` 被标记 deprecated（ring 不支持
    // 后量子算法）；改用官方默认的 aws-lc-rs provider（rustls 默认 feature，
    // 已在本仓 Cargo.lock 中，不引入新 C 依赖）。
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut server_crypto = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .context("protocol versions")?
        .with_no_client_auth()
        .with_single_cert(
            vec![cert_der],
            rustls::pki_types::PrivateKeyDer::Pkcs8(key_der),
        )
        .context("server cert")?;
    server_crypto.alpn_protocols = vec![b"wxlike/1".to_vec()];
    let quic_server_crypto = quinn::crypto::rustls::QuicServerConfig::try_from(server_crypto)
        .context("quic server crypto from rustls config")?;
    let mut server_config = quinn::ServerConfig::with_crypto(Arc::new(quic_server_crypto));
    server_config.transport_config(Arc::new(server_transport_config()));

    let endpoint = quinn::Endpoint::server(server_config, addr).context("bind server endpoint")?;
    Ok(endpoint)
}
