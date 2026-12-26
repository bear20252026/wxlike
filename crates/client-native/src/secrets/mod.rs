//! 设备密钥存储 + 敏感缓存的静态加密（原生侧）。
//!
//! 两条边界：
//!
//! **密钥只进这里**。token、缓存加密密钥都走 [`Secrets`]，不写进 SQLite 的
//! 明文列（库文件在应用私有目录里，但备份、越狱设备、调试导出都能整份拿走）。
//!
//! **敏感缓存落盘前加密**。AEAD 与十六进制编解码在
//! [`wxlike_client_core::cache_cipher`] 里，与浏览器共用一份；这里只负责
//! "随机数从哪来"（`rand`）和"密钥存哪"（文件）。
//!
//! 文件形态刻意保持"人能看懂"（`key<TAB>hex`）：真出问题时能手工确认
//! "密钥在不在"，比一个不透明二进制块有用。权限在 Unix 下收紧到 0600；
//! Windows 上 AEAD 主密钥文件另由 `acl` 子模块用 icacls 收紧 DACL。
//!
//! #685 起，桌面统一密钥后端（OS keyring 优先 + AEAD `secrets-file.json`
//! 兜底 + Windows icacls + 启动探针）也迁入本模块：[`OsSecrets`] /
//! [`SecretVault`] / [`SecretsBackend`]，桌面 ui 只保留 Tauri 命令与状态记账。
//! 移动端目前由 Kotlin/Swift 原生壳在 Rust FFI 之外保存会话凭据
//! （Android Keystore / iOS Keychain），尚未实现 Rust `Secrets` 端口注入。

use std::path::{Path, PathBuf};

use rand::RngCore as _;
use wxlike_client_core::cache_cipher::hex;
use wxlike_client_core::cache_cipher::{
    CacheCipher as CoreCipher, CACHE_KEY_NAME, KEY_LEN, NONCE_LEN,
};
// `SecretError` 由下方 `pub use` 统一引入（模块内签名与宿主再导出共用同一条绑定）。
use wxlike_client_core::ports::{Secret, Secrets};

mod acl;
mod vault;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod os;

// 端口错误类型随统一后端一起重导出，宿主（ui/FFI）无需直接依赖 client-core 路径。
pub use wxlike_client_core::ports::SecretError;

pub use acl::{harden_key_file_acl, windows_icacls_args, KeyAclResult};
pub use vault::{
    decrypt_map, encrypt_map, save_map_encrypted, write_private, MasterKeyOutcome, SecretVault,
    SECRETS_AAD, SECRETS_AEAD_ALG, SECRETS_DATA_FILE, SECRETS_KEY_BYTES, SECRETS_KEY_FILE,
    SECRETS_NONCE_BYTES,
};

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub use os::{probe_keyring_os_backed, resolve_data_dir, EraseOutcome, OsSecrets, SecretRead};

/// 密钥后端四态（与桌面 `platform.secrets.status` 口径一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretsBackend {
    /// OS 钥匙串（macOS Keychain / Windows Credential Manager / Linux Secret Service）。
    OsKeychain,
    /// 应用数据目录下的 AEAD 加密文件 `secrets-file.json`。
    EncryptedFile,
    /// 启动探针未完成或运行时状态未知。
    Unknown,
    /// 无可用后端（数据目录不可用且 keyring 不可达）。
    None,
}

impl SecretsBackend {
    /// 对外 JSON 字符串口径：`os_keychain` / `file` / `unknown` / `none`。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OsKeychain => "os_keychain",
            Self::EncryptedFile => "file",
            Self::Unknown => "unknown",
            Self::None => "none",
        }
    }
}

/// 日志脱敏：按空白切 token 后逐个走 `wxlike_core::redact`（手机号/邮箱/长 token），
/// 再以单空格拼回。keyring 错误 `Display` 可能内嵌 key 原值，落日志前必须过这里；
/// 绝不直接 `eprintln!("{err}")` 原始错误。
pub(crate) fn redact_log_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for token in text.split_whitespace() {
        let redacted = wxlike_core::redact::redact_value(token);
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&redacted);
    }
    out
}

/// 缓存密钥在 [`Secrets`] 里的键名（供宿主判断"密钥在不在"）。
pub const CACHE_KEY: &str = CACHE_KEY_NAME;

/// 基于文件的密钥存储。
pub struct FileSecrets {
    path: PathBuf,
    entries: std::sync::Mutex<Vec<(String, Vec<u8>)>>,
}

impl FileSecrets {
    /// 打开（不存在则创建空文件）。
    ///
    /// # Errors
    /// 目录/文件不可读写。
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SecretError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| SecretError::Unavailable(err.to_string()))?;
        }
        let entries = if path.exists() {
            read_entries(&path)?
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            entries: std::sync::Mutex::new(entries),
        })
    }

    fn flush(&self, entries: &[(String, Vec<u8>)]) -> Result<(), SecretError> {
        let mut text = String::new();
        for (key, value) in entries {
            text.push_str(key);
            text.push(FIELD_SEP);
            text.push_str(&hex::encode(value));
            text.push(LINE_END);
        }
        std::fs::write(&self.path, text)
            .map_err(|err| SecretError::Unavailable(err.to_string()))?;
        restrict_permissions(&self.path);
        Ok(())
    }
}

/// 字段分隔符（制表符）。用转义常量而不是字面量：编辑器和格式化工具会把
/// 源码里的真制表符改来改去，改了就不报错地换了分隔符。
const FIELD_SEP: char = '\u{9}';
/// 行结束符。
const LINE_END: char = '\u{a}';

fn read_entries(path: &Path) -> Result<Vec<(String, Vec<u8>)>, SecretError> {
    let text =
        std::fs::read_to_string(path).map_err(|err| SecretError::Unavailable(err.to_string()))?;
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(FIELD_SEP) else {
            continue;
        };
        let bytes = hex::decode(value.trim()).ok_or_else(|| {
            SecretError::Unavailable("密钥文件损坏：不是合法十六进制".to_string())
        })?;
        out.push((key.to_string(), bytes));
    }
    Ok(out)
}

/// Unix 下把权限收紧到 0600；其它平台尽力而为。
fn restrict_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl Secrets for FileSecrets {
    async fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        Ok(entries
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| Secret::new(value.clone())))
    }

    async fn put(&self, key: &str, value: Secret) -> Result<(), SecretError> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = value.expose().to_vec();
        match entries.iter_mut().find(|(name, _)| name == key) {
            Some(slot) => slot.1 = bytes,
            None => entries.push((key.to_string(), bytes)),
        }
        self.flush(&entries)
    }

    async fn delete(&self, key: &str) -> Result<(), SecretError> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|(name, _)| name != key);
        self.flush(&entries)
    }
}

/// 原生侧的缓存加解密器：nonce 由系统随机数生成，AEAD 与浏览器共用一份。
pub struct CacheCipher {
    inner: CoreCipher,
}

impl CacheCipher {
    /// 用 32 字节密钥构造。
    ///
    /// # Errors
    /// 密钥长度不对。
    pub fn new(key: &[u8]) -> Result<Self, SecretError> {
        Ok(Self {
            inner: CoreCipher::new(key)?,
        })
    }

    /// 从 [`Secrets`] 取密钥；没有就生成并存回去。
    ///
    /// # Errors
    /// 密钥存储不可用。
    pub async fn load_or_create(secrets: &dyn Secrets) -> Result<Self, SecretError> {
        let inner = CoreCipher::load_or_create(secrets, generate_key).await?;
        Ok(Self { inner })
    }

    /// 加密：`nonce || ciphertext`。
    ///
    /// # Errors
    /// 加密失败（实际不会发生）。
    pub fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, SecretError> {
        let mut nonce = [0u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut nonce);
        self.inner.seal(plaintext, &nonce)
    }

    /// 解密。
    ///
    /// # Errors
    /// 密文截断、密钥不匹配。
    pub fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, SecretError> {
        self.inner.open(sealed)
    }
}

fn generate_key() -> Vec<u8> {
    let mut key = vec![0u8; KEY_LEN];
    rand::thread_rng().fill_bytes(&mut key);
    key
}
