//! H-13：管理员侧的静态凭据保护。
//!
//! * 会话令牌只把 HMAC-SHA256 带密钥摘要落库，原始 bearer 只在登录响应里
//!   出现一次；摘要 key 由 master key 经 HKDF 做域分离派生。
//! * TOTP seed 必须能被校验逻辑还原，因此用 XChaCha20-Poly1305 信封加密。
//!   master key 不进 SQLite：优先读 `WXLIKE_ADMIN_MASTER_KEY`（32 字节 hex），
//!   否则读 `WXLIKE_ADMIN_MASTER_KEY_FILE`（仅测试夹具的 SQLite 打开路径会在
//!   文件缺失时首启生成 0600 文件；PG 运行时要求显式 key 或 key file，缺失即失败）。
//!
//! 密文布局：`v1:<hex(nonce(24) || ciphertext)>`。前缀同时用于识别本模块生成
//! 的值；没有前缀的旧 TOTP seed 会在打开账号库时迁移。

use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead as _, KeyInit as _};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::RngCore as _;
use sha2::Sha256;

use crate::error::{AdminError, Result};

pub(crate) const KEY_BYTES: usize = 32;
const NONCE_BYTES: usize = 24;
const TOTP_PREFIX: &str = "v1:";
const ENV_KEY: &str = "WXLIKE_ADMIN_MASTER_KEY";
const ENV_KEY_FILE: &str = "WXLIKE_ADMIN_MASTER_KEY_FILE";

/// 一把 32 字节 master key 对应的 TOTP 信封。
pub(crate) struct SecretBox {
    cipher: XChaCha20Poly1305,
    session_key: [u8; KEY_BYTES],
}

impl SecretBox {
    pub(crate) fn new(key: [u8; KEY_BYTES]) -> Result<Self> {
        let cipher = XChaCha20Poly1305::new((&key).into());
        // 会话摘要是**带密钥**的：同一 bearer 在不同 master key 下得到不同
        // 摘要，库泄露者也无法离线枚举/伪造。与 TOTP 加密做域分离。
        let hkdf = Hkdf::<Sha256>::new(None, &key);
        let mut session_key = [0u8; KEY_BYTES];
        hkdf.expand(b"wxlike-admin/session-token/v1", &mut session_key)
            .map_err(|_| AdminError::SecretProtection)?;
        Ok(Self {
            cipher,
            session_key,
        })
    }

    pub(crate) fn session_token_hash(&self, token: &str) -> Result<String> {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&self.session_key)
            .map_err(|_| AdminError::SecretProtection)?;
        mac.update(token.as_bytes());
        Ok(format!(
            "hmac-sha256:{}",
            hex::encode(mac.finalize().into_bytes())
        ))
    }

    /// 首启生成或读取 master key。env 优先，其次显式/默认 key 文件。
    pub(crate) fn load(db_path: &Path) -> Result<Self> {
        if let Some(raw) = std::env::var(ENV_KEY).ok().filter(|v| !v.trim().is_empty()) {
            return Self::new(parse_hex_key(raw.trim())?);
        }
        let configured = std::env::var_os(ENV_KEY_FILE).map(PathBuf::from);
        let key_path = configured
            .clone()
            .unwrap_or_else(|| default_key_path(db_path));
        if !key_path.exists() {
            if configured.is_some() {
                return Err(AdminError::SecretProtection);
            }
            crate::ensure_parent(&key_path)?;
            let key = generate_key();
            match create_key_file(&key_path, &key) {
                Ok(()) => return Self::new(key),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.into()),
            }
        }
        Self::from_key_file(&key_path)
    }

    /// PG 运行时：master key 必须显式提供（env 32-byte hex 或 0600 文件），
    /// 不再从已消亡的 `adminx.db` 旁边自动生成。
    pub(crate) fn load_required() -> Result<Self> {
        if let Some(raw) = std::env::var(ENV_KEY).ok().filter(|v| !v.trim().is_empty()) {
            return Self::new(parse_hex_key(raw.trim())?);
        }
        let Some(key_path) = std::env::var_os(ENV_KEY_FILE).map(PathBuf::from) else {
            tracing::error!(
                "缺少 WXLIKE_ADMIN_MASTER_KEY / WXLIKE_ADMIN_MASTER_KEY_FILE：PG 管理面拒绝生成隐式密钥"
            );
            return Err(AdminError::SecretProtection);
        };
        if !key_path.exists() {
            tracing::error!(path = %key_path.display(), "管理员 master key 文件不存在");
            return Err(AdminError::SecretProtection);
        }
        Self::from_key_file(&key_path)
    }

    fn from_key_file(path: &Path) -> Result<Self> {
        verify_private_permissions(path)?;
        let raw = std::fs::read_to_string(path)?;
        let key = parse_hex_key(raw.trim())?;
        Self::new(key)
    }

    pub(crate) fn seal_totp(&self, secret: &str) -> Result<String> {
        let mut nonce = [0u8; NONCE_BYTES];
        rand::thread_rng().fill_bytes(&mut nonce);
        let body = self
            .cipher
            .encrypt(XNonce::from_slice(&nonce), secret.as_bytes())
            .map_err(|_| AdminError::SecretProtection)?;
        let mut sealed = Vec::with_capacity(NONCE_BYTES + body.len());
        sealed.extend_from_slice(&nonce);
        sealed.extend_from_slice(&body);
        Ok(format!("{TOTP_PREFIX}{}", hex::encode(sealed)))
    }

    pub(crate) fn open_totp(&self, sealed: &str) -> Result<String> {
        let body = sealed
            .strip_prefix(TOTP_PREFIX)
            .ok_or(AdminError::SecretProtection)?;
        let bytes = hex::decode(body).map_err(|_| AdminError::SecretProtection)?;
        if bytes.len() <= NONCE_BYTES {
            return Err(AdminError::SecretProtection);
        }
        let (nonce, ciphertext) = bytes.split_at(NONCE_BYTES);
        let plaintext = self
            .cipher
            .decrypt(XNonce::from_slice(nonce), ciphertext)
            .map_err(|_| AdminError::SecretProtection)?;
        String::from_utf8(plaintext).map_err(|_| AdminError::SecretProtection)
    }
}

fn default_key_path(db_path: &Path) -> PathBuf {
    let name = db_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("admin.db");
    db_path.with_file_name(format!("{name}.master.key"))
}

fn generate_key() -> [u8; KEY_BYTES] {
    let mut key = [0u8; KEY_BYTES];
    rand::thread_rng().fill_bytes(&mut key);
    key
}

fn create_key_file(path: &Path, key: &[u8; KEY_BYTES]) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(format!("{}\n", hex::encode(key)).as_bytes())?;
    file.sync_all()
}

// 权限位检查只在 unix 有效；其它平台保留签名（调用点不变）但参数不参与计算。
#[cfg_attr(not(unix), allow(unused_variables))]
fn verify_private_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(path)?.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            tracing::error!(
                path = %path.display(),
                mode = format_args!("{mode:o}"),
                "管理员 master key 文件权限过宽（要求 0600）"
            );
            return Err(AdminError::SecretProtection);
        }
    }
    Ok(())
}

fn parse_hex_key(raw: &str) -> Result<[u8; KEY_BYTES]> {
    if raw.len() != KEY_BYTES * 2 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AdminError::SecretProtection);
    }
    let bytes = hex::decode(raw).map_err(|_| AdminError::SecretProtection)?;
    let mut key = [0u8; KEY_BYTES];
    key.copy_from_slice(&bytes);
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmp::TmpDir;

    fn key_file(dir: &TmpDir, name: &str) -> PathBuf {
        dir.join(name)
    }

    #[test]
    fn totp_roundtrip_and_wrong_key_fails_closed() {
        let a = SecretBox::new([7u8; KEY_BYTES]).unwrap();
        let b = SecretBox::new([9u8; KEY_BYTES]).unwrap();
        let sealed = a.seal_totp("JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP").unwrap();
        assert!(sealed.starts_with("v1:"));
        assert_eq!(
            a.open_totp(&sealed).unwrap(),
            "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"
        );
        let token = "00112233445566778899aabbccddeeff";
        let ha = a.session_token_hash(token).unwrap();
        let hb = b.session_token_hash(token).unwrap();
        assert!(ha.starts_with("hmac-sha256:"));
        assert_ne!(ha, hb, "不同 master key 下同一 bearer 的摘要必须不同");
        assert_eq!(ha, a.session_token_hash(token).unwrap());
        assert!(matches!(
            b.open_totp(&sealed),
            Err(AdminError::SecretProtection)
        ));
        // 非本模块格式一律拒，而不是回退成明文。
        assert!(matches!(
            a.open_totp("plain-seed"),
            Err(AdminError::SecretProtection)
        ));
        assert!(matches!(
            a.open_totp("v1:zz"),
            Err(AdminError::SecretProtection)
        ));
    }

    #[test]
    fn first_start_creates_a_private_key_file_and_reloads_it() {
        let dir = TmpDir::create("master-key");
        let db = dir.join("adminx.db");
        let key_path = default_key_path(&db);
        let first = SecretBox::load(&db).unwrap();
        assert!(key_path.exists(), "首启必须生成 master key 文件");
        let raw = std::fs::read_to_string(&key_path).unwrap();
        assert_eq!(raw.trim().len(), KEY_BYTES * 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&key_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "master key 必须是 0600，实际 {mode:o}");
        }

        let sealed = first.seal_totp("seed-one").unwrap();
        let second = SecretBox::load(&db).unwrap();
        assert_eq!(second.open_totp(&sealed).unwrap(), "seed-one");
    }

    #[cfg(unix)]
    #[test]
    fn key_file_with_group_or_world_bits_is_refused() {
        let dir = TmpDir::create("master-key-perm");
        let key_path = key_file(&dir, "adminx.db.master.key");
        std::fs::write(&key_path, format!("{}\n", hex::encode([3u8; KEY_BYTES]))).unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            SecretBox::from_key_file(&key_path),
            Err(AdminError::SecretProtection)
        ));
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(SecretBox::from_key_file(&key_path).is_ok());
    }

    #[test]
    fn malformed_key_file_is_an_error_not_a_new_key() {
        let dir = TmpDir::create("master-key-bad");
        let key_path = key_file(&dir, "adminx.db.master.key");
        std::fs::write(&key_path, "not-a-32-byte-hex-key\n").unwrap();
        assert!(matches!(
            SecretBox::from_key_file(&key_path),
            Err(AdminError::SecretProtection)
        ));
    }
}
