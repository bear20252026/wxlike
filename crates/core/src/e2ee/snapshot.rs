//! 口令派生快照（WXSC2）：Argon2id KDF、文件头解析、AAD 密封/打开，
//! 以及任意字节的 secret blob 包装。

use super::at_rest::AT_REST_MAGIC;
use super::{CryptoError, Result};

// ---------------------------------------------------------------------------
// T-A2 (#48): passphrase-derived snapshots (WXSC2)
// ---------------------------------------------------------------------------

/// 口令派生快照的魔数。WXSC1 是旧的"裸设备密钥"格式，明确拒绝、不静默迁移。
pub const SNAPSHOT_MAGIC_V2: &[u8; 5] = b"WXSC2";
/// 外层格式版本（WXSC2 的布局版本）。
const SNAPSHOT_FORMAT_VERSION: u8 = 1;

/// Argon2id 参数（OWASP 推荐：19 MiB / t=2 / p=1）。
///
/// **参数随文件头存储**，不依赖 crate 默认值：argon2 未来若改默认参数，
/// 旧快照仍要按写入时的参数解开。
const SNAPSHOT_ARGON2_M_COST: u32 = 19 * 1024;
const SNAPSHOT_ARGON2_T_COST: u32 = 2;
const SNAPSHOT_ARGON2_P_COST: u32 = 1;
/// 打开时接受的上限：恶意文件不能让我们按它指定的参数吃掉几 GB 内存。
const SNAPSHOT_ARGON2_MAX_M_COST: u32 = 256 * 1024;
const SNAPSHOT_ARGON2_MAX_T_COST: u32 = 16;
const SNAPSHOT_ARGON2_MAX_P_COST: u32 = 8;

const SNAPSHOT_KEY_LEN: usize = 32;
const SNAPSHOT_CHECK_LEN: usize = 16;
const SNAPSHOT_NONCE_LEN: usize = 24;
const SNAPSHOT_SALT_MAX: usize = 64;
/// 新密封快照写入的随机盐长度（字节）；与旧 `SaltString` 编码前的推荐盐长一致。
const SNAPSHOT_SALT_LEN: usize = 16;
/// magic(5) + version(1) + m/t/p(12) + salt_len(1)
const SNAPSHOT_FIXED_HEADER: usize = 19;

/// 口令校验标签：从派生密钥再散列一步。它**不含密钥本身**，只用来把
/// "口令错"与"密文被改"分成两个错误——AEAD 自己无法区分这两者。
fn snapshot_check(key: &[u8; SNAPSHOT_KEY_LEN]) -> [u8; SNAPSHOT_CHECK_LEN] {
    use sha2::{Digest as _, Sha256};
    let mut h = Sha256::new();
    h.update(b"wxlike-snapshot-check-v1");
    h.update(key);
    let digest = h.finalize();
    let mut out = [0u8; SNAPSHOT_CHECK_LEN];
    out.copy_from_slice(&digest[..SNAPSHOT_CHECK_LEN]);
    out
}

/// 定长比较，避免把校验标签的匹配位置泄漏给本地计时观察。
///
/// #671：委托 `wxlike_core::secure::constant_time_eq`（全仓唯一实现），
/// 不再在长度不同时提前短路；保留私有签名以兼容本文件调用方。
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    crate::secure::constant_time_eq(a, b)
}

fn derive_snapshot_key(
    passphrase: &str,
    m: u32,
    t: u32,
    p: u32,
    salt: &[u8],
) -> Result<[u8; SNAPSHOT_KEY_LEN]> {
    let params = argon2::Params::new(m, t, p, Some(SNAPSHOT_KEY_LEN))
        .map_err(|e| CryptoError::CorruptedSnapshot(format!("bad KDF parameters: {e}")))?;
    let kdf = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut key = [0u8; SNAPSHOT_KEY_LEN];
    kdf.hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|e| CryptoError::Snapshot(format!("key derivation failed: {e}")))?;
    Ok(key)
}

pub(super) fn seal_snapshot(passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
    use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};

    // argon2 0.6 / password-hash 0.6 移除了 `SaltString`。WXSC2 头部的 salt 字段
    // 本就是不透明字节（salt_len + salt），这里直接生成 16 字节 CSPRNG 随机盐；
    // 磁盘布局不变，旧快照里 22 字节 base64 文本盐仍由 open_snapshot 原样读入派生。
    let mut salt = [0u8; SNAPSHOT_SALT_LEN];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut salt);
    let key = derive_snapshot_key(
        passphrase,
        SNAPSHOT_ARGON2_M_COST,
        SNAPSHOT_ARGON2_T_COST,
        SNAPSHOT_ARGON2_P_COST,
        &salt,
    )?;

    let mut header = Vec::with_capacity(SNAPSHOT_FIXED_HEADER + salt.len() + SNAPSHOT_CHECK_LEN);
    header.extend_from_slice(SNAPSHOT_MAGIC_V2);
    header.push(SNAPSHOT_FORMAT_VERSION);
    header.extend_from_slice(&SNAPSHOT_ARGON2_M_COST.to_be_bytes());
    header.extend_from_slice(&SNAPSHOT_ARGON2_T_COST.to_be_bytes());
    header.extend_from_slice(&SNAPSHOT_ARGON2_P_COST.to_be_bytes());
    header.push(salt.len() as u8);
    header.extend_from_slice(&salt);
    header.extend_from_slice(&snapshot_check(&key));

    let mut nonce = [0u8; SNAPSHOT_NONCE_LEN];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut nonce);
    let body = XChaCha20Poly1305::new((&key).into())
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &header,
            },
        )
        .map_err(|_| CryptoError::Snapshot("seal failed".into()))?;

    let mut out = header;
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body);
    Ok(out)
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// WXSC2 头部解析产物：KDF 参数与各段边界。
struct SnapshotHeader<'a> {
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
    salt: &'a [u8],
    stored_check: &'a [u8],
    /// 密文体起点（同时是 AAD 的终点）。
    body_start: usize,
}

/// 头部解析与校验（magic/版本/KDF 范围/盐长/截断）。与解密拆开，各自
/// 保持在质量闸门的函数行数预算内。
fn parse_snapshot_header(blob: &[u8]) -> Result<SnapshotHeader<'_>> {
    if blob.len() < SNAPSHOT_FIXED_HEADER || &blob[..5] != SNAPSHOT_MAGIC_V2 {
        if blob.len() >= AT_REST_MAGIC.len() && &blob[..AT_REST_MAGIC.len()] == AT_REST_MAGIC {
            return Err(CryptoError::CorruptedSnapshot(
                "legacy WXSC1 snapshot (raw device key) is no longer accepted;                  delete it and re-enable secret chat"
                    .into(),
            ));
        }
        return Err(CryptoError::CorruptedSnapshot(
            "not a WXSC2 snapshot (bad magic or truncated header)".into(),
        ));
    }
    if blob[5] != SNAPSHOT_FORMAT_VERSION {
        return Err(CryptoError::CorruptedSnapshot(format!(
            "unsupported WXSC2 format version {}",
            blob[5]
        )));
    }
    let m = be_u32(&blob[6..10]);
    let t = be_u32(&blob[10..14]);
    let p = be_u32(&blob[14..18]);
    if !(1..=SNAPSHOT_ARGON2_MAX_M_COST).contains(&m)
        || !(1..=SNAPSHOT_ARGON2_MAX_T_COST).contains(&t)
        || !(1..=SNAPSHOT_ARGON2_MAX_P_COST).contains(&p)
    {
        return Err(CryptoError::CorruptedSnapshot(
            "KDF parameters out of range".into(),
        ));
    }
    let salt_len = blob[18] as usize;
    if salt_len == 0 || salt_len > SNAPSHOT_SALT_MAX {
        return Err(CryptoError::CorruptedSnapshot("bad salt length".into()));
    }
    let salt_end = SNAPSHOT_FIXED_HEADER + salt_len;
    let check_end = salt_end + SNAPSHOT_CHECK_LEN;
    let nonce_end = check_end + SNAPSHOT_NONCE_LEN;
    if blob.len() < nonce_end {
        return Err(CryptoError::CorruptedSnapshot("truncated header".into()));
    }
    Ok(SnapshotHeader {
        m_cost: m,
        t_cost: t,
        p_cost: p,
        salt: &blob[SNAPSHOT_FIXED_HEADER..salt_end],
        stored_check: &blob[salt_end..check_end],
        body_start: nonce_end,
    })
}

pub(super) fn open_snapshot(passphrase: &str, blob: &[u8]) -> Result<Vec<u8>> {
    use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
    use chacha20poly1305::{XChaCha20Poly1305, XNonce};

    let h = parse_snapshot_header(blob)?;
    let key = derive_snapshot_key(passphrase, h.m_cost, h.t_cost, h.p_cost, h.salt)?;
    if !ct_eq(h.stored_check, &snapshot_check(&key)) {
        return Err(CryptoError::WrongPassphrase);
    }
    // body_start 是密文体起点；nonce 恰在它之前的 NONCE_LEN 字节，
    // AAD 是再之前的整个头部（到 stored_check 为止）。
    let aad_end = h.body_start - SNAPSHOT_NONCE_LEN;
    let nonce = &blob[aad_end..h.body_start];
    let body = &blob[h.body_start..];
    XChaCha20Poly1305::new((&key).into())
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: body,
                aad: &blob[..aad_end],
            },
        )
        .map_err(|_| CryptoError::CorruptedSnapshot("ciphertext failed authentication".into()))
}

/// 用口令派生密钥密封**任意**字节（WXSC2 外壳）。
///
/// 与 `Device::seal_with_passphrase` 同格式、同参数：盐与 Argon2id 参数写在
/// 头部，口令不落盘。G02-04 的本地 SecretStore 用它包主密钥，这样"设备账户
/// 快照"和"密钥库"共用一套经过审计的 KDF 与文件头。
pub fn seal_secret_blob(passphrase: &str, plaintext: &[u8]) -> Result<Vec<u8>> {
    seal_snapshot(passphrase, plaintext)
}

/// [`seal_secret_blob`] 的逆操作。口令错 → [`CryptoError::WrongPassphrase`]。
pub fn open_secret_blob(passphrase: &str, blob: &[u8]) -> Result<Vec<u8>> {
    open_snapshot(passphrase, blob)
}

#[cfg(test)]
mod ct_eq_tests {
    use super::ct_eq;

    #[test]
    fn equal_bytes_match() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(ct_eq(b"", b""));
    }

    #[test]
    fn unequal_bytes_or_lengths_do_not_match() {
        assert!(!ct_eq(b"abc", b"ab0"));
        // 长度不同必须返回 false；委托 constant_time_eq 跑满较长一侧，
        // 不再因 `a.len() == b.len()` 短路提前返回（#671）。
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(!ct_eq(b"ab", b"abc"));
        assert!(!ct_eq(b"", b"a"));
    }
}
