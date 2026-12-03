//! 静态落盘加密（WXSC1）：XChaCha20-Poly1305 密封/打开设备密钥快照。

use super::{CryptoError, Result};

/// 本地静态加密的魔数（版本 + 用途）。换算法/换格式就换魔数，旧文件直接
/// 报"读不懂"，不会半加载。
pub(super) const AT_REST_MAGIC: &[u8; 5] = b"WXSC1";
const AT_REST_NONCE: usize = 24;
/// 静态加密的设备密钥长度（XChaCha20-Poly1305 的 256 位密钥）。
pub const DEVICE_KEY_BYTES: usize = 32;

/// 快照落盘前的静态加密（XChaCha20-Poly1305）。
///
/// vodozemac 的 pickle 是**明文**结构体，磁盘上直接放等于把身份私钥写在
/// 文件里。调用方（桌面端）用一把 32 字节设备密钥密封它，密钥单独存、
/// 权限 0600。
pub fn seal_at_rest(key: &[u8; DEVICE_KEY_BYTES], plaintext: &[u8]) -> Result<Vec<u8>> {
    use chacha20poly1305::aead::{Aead as _, KeyInit as _};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};

    let cipher = XChaCha20Poly1305::new(key.into());
    let mut nonce = [0u8; AT_REST_NONCE];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut nonce);
    let body = cipher
        .encrypt(XNonce::from_slice(&nonce), plaintext)
        .map_err(|_| CryptoError::Snapshot("seal failed".into()))?;
    let mut out = Vec::with_capacity(AT_REST_MAGIC.len() + AT_REST_NONCE + body.len());
    out.extend_from_slice(AT_REST_MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body);
    Ok(out)
}

/// [`seal_at_rest`] 的逆操作。密钥不对、文件被改、版本不认识都报错。
pub fn open_at_rest(key: &[u8; DEVICE_KEY_BYTES], blob: &[u8]) -> Result<Vec<u8>> {
    use chacha20poly1305::aead::{Aead as _, KeyInit as _};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};

    if blob.len() < AT_REST_MAGIC.len() + AT_REST_NONCE
        || &blob[..AT_REST_MAGIC.len()] != AT_REST_MAGIC
    {
        return Err(CryptoError::Snapshot(
            "not a wxlike secret-chat store (bad header)".into(),
        ));
    }
    let nonce = &blob[AT_REST_MAGIC.len()..AT_REST_MAGIC.len() + AT_REST_NONCE];
    let body = &blob[AT_REST_MAGIC.len() + AT_REST_NONCE..];
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), body)
        .map_err(|_| CryptoError::Snapshot("wrong device key or corrupted store".into()))
}
