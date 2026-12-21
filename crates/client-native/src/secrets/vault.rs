//! AEAD 加密文件密钥库（`secrets-file.json` + 独立 `keys/secrets-file.key`）。
//!
//! 桌面在系统钥匙串不可用（Linux 无 Secret Service、凭据库锁定等）时的**唯一**
//! 持久化兜底：明文 map 绝不落盘，文件内容是 ChaCha20Poly1305 信封
//! `{v,alg,nonce,ct}`，AAD 绑定用途/版本。主密钥是独立目录 `keys/` 下的 32 字节
//! 随机文件（目录 0700、文件 0600；Windows 再由 [`super::acl`] 收紧 DACL），
//! 与密文分离，避免同目录被整体打包带走。
//!
//! 旧版明文 map（`{key: "value"}`）首次读出后会**立刻就地加密迁移**；格式不明、
//! AEAD 校验失败、密钥缺失/长度非法都报错，绝不返回空 map 覆盖用户数据。

use std::path::{Path, PathBuf};

use base64::Engine as _;
use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore as _;
use serde_json::{Map, Value};
use wxlike_client_core::ports::SecretError;

use super::acl::{harden_key_file_acl, KeyAclResult};

/// 加密数据文件名（信封 JSON，只存 nonce+密文）。
pub const SECRETS_DATA_FILE: &str = "secrets-file.json";
/// 独立主密钥文件名（32 字节原始随机密钥，与数据文件分目录）。
pub const SECRETS_KEY_FILE: &str = "secrets-file.key";
/// AEAD 算法标识（写入信封 `alg` 字段）。
pub const SECRETS_AEAD_ALG: &str = "ChaCha20Poly1305";
/// 主密钥长度（字节）。
pub const SECRETS_KEY_BYTES: usize = 32;
/// AEAD nonce 长度（字节，ChaCha20Poly1305 标准 12 字节）。
pub const SECRETS_NONCE_BYTES: usize = 12;
/// AEAD 附加认证数据：绑定用途/版本，防止密文被挪用到别的上下文。
pub const SECRETS_AAD: &[u8] = b"wxlike-desktop-secrets-v1";

/// 原子写文件并收紧权限：先写 `.tmp` 再 rename，避免写一半被杀留下半截文件；
/// Unix 下 `.tmp` 与最终文件都收紧到 0600。Windows 靠用户目录 ACL，调用方如需
/// 更强 DACL 再走 [`harden_key_file_acl`]。
///
/// # Errors
/// 临时文件写入、权限设置或 rename 失败。
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), SecretError> {
    use std::io::Write as _;
    let tmp = path.with_extension("tmp");
    // 直接以 0600 创建临时文件，避免"先按默认 0644 写、再 chmod"的短暂宽权限窗口。
    // 已存在的陈旧 tmp 不会因 create 改变 mode，故写后再显式收紧一次兜底。
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(&tmp)
        .map_err(|e| SecretError::Unavailable(format!("创建 {} 失败：{e}", tmp.display())))?;
    file.write_all(bytes)
        .map_err(|e| SecretError::Unavailable(format!("写 {} 失败：{e}", tmp.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
            SecretError::Unavailable(format!("收紧 {} 权限失败：{e}", tmp.display()))
        })?;
    }
    std::fs::rename(&tmp, path)
        .map_err(|e| SecretError::Unavailable(format!("替换 {} 失败：{e}", path.display())))?;
    Ok(())
}

/// 主密钥创建结果：密钥字节 + 本次创建时的 ACL 收紧结果（供宿主记账）。
#[derive(Clone, Debug)]
pub struct MasterKeyOutcome {
    /// 32 字节主密钥。
    pub key: [u8; SECRETS_KEY_BYTES],
    /// 新建密钥文件后的 ACL 结果（非 Windows 为 [`KeyAclResult::NotApplicable`]）。
    pub acl: KeyAclResult,
}

/// 加密文件密钥库：数据文件与主密钥文件路径分离。
pub struct SecretVault {
    data_path: PathBuf,
    key_path: PathBuf,
    /// 最近一次主密钥创建的 ACL 结果（宿主在操作后取走记账；非 Windows 不写入）。
    last_acl: std::sync::Mutex<Option<KeyAclResult>>,
}

impl SecretVault {
    /// 用数据文件与主密钥文件路径构造（路径通常由宿主按数据目录拼出）。
    #[must_use]
    pub fn new(data_path: PathBuf, key_path: PathBuf) -> Self {
        Self {
            data_path,
            key_path,
            last_acl: std::sync::Mutex::new(None),
        }
    }

    /// 数据文件路径。
    #[must_use]
    pub fn data_path(&self) -> &Path {
        &self.data_path
    }

    /// 主密钥文件路径。
    #[must_use]
    pub fn key_path(&self) -> &Path {
        &self.key_path
    }

    /// 取走最近一次主密钥创建的 ACL 结果（无则 `None`）。
    pub fn take_last_acl(&self) -> Option<KeyAclResult> {
        self.last_acl
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// 取（或首次创建）32 字节 AEAD 主密钥；`create=false` 时缺失即报错
    /// （解密路径不允许临时造密钥）。新建后做目录/ACL 加固，结果记入
    /// [`SecretVault::take_last_acl`]。
    ///
    /// # Errors
    /// 密钥文件长度非法、缺失（create=false）、读写失败或目录创建失败。
    pub fn master_key(path: &Path, create: bool) -> Result<MasterKeyOutcome, SecretError> {
        match std::fs::read(path) {
            Ok(bytes) if bytes.len() == SECRETS_KEY_BYTES => {
                let mut key = [0u8; SECRETS_KEY_BYTES];
                key.copy_from_slice(&bytes);
                Ok(MasterKeyOutcome {
                    key,
                    acl: KeyAclResult::NotApplicable,
                })
            }
            Ok(_) => Err(SecretError::Unavailable(
                "密钥文件长度非法（应为 32 字节），拒绝使用".to_string(),
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && create => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| SecretError::Unavailable(format!("创建密钥目录失败：{e}")))?;
                    // unix：keys/ 目录 0700（密文目录不收紧到 0700，仅文件 0600）。
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt as _;
                        let _ = std::fs::set_permissions(
                            parent,
                            std::fs::Permissions::from_mode(0o700),
                        );
                    }
                }
                let mut key = [0u8; SECRETS_KEY_BYTES];
                rand::thread_rng().fill_bytes(&mut key);
                write_private(path, &key).map_err(|e| {
                    SecretError::Unavailable(format!("无法安全持久化密钥（密钥文件写入失败）：{e}"))
                })?;
                // Windows：icacls 收紧 DACL 到当前用户并去掉继承；失败不假装生效。
                let acl = harden_key_file_acl(path);
                Ok(MasterKeyOutcome { key, acl })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(SecretError::Unavailable(
                "密钥文件缺失，已有密文无法解密；不会覆盖或重置".to_string(),
            )),
            Err(e) => Err(SecretError::Unavailable(format!("读取密钥文件失败：{e}"))),
        }
    }

    /// 实例方法：取/建主密钥，并把新建时的 ACL 结果暂存到 `last_acl`。
    fn ensure_master_key(&self, create: bool) -> Result<[u8; SECRETS_KEY_BYTES], SecretError> {
        let outcome = Self::master_key(&self.key_path, create)?;
        if !matches!(outcome.acl, KeyAclResult::NotApplicable) {
            *self.last_acl.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome.acl.clone());
        }
        Ok(outcome.key)
    }

    /// 读本地密钥库：新密文信封走 AEAD；旧明文 map 读出后立刻就地加密迁移。
    /// 格式不明 / 解密失败 / 密钥缺失都返回错误，绝不返回空 map 覆盖用户数据。
    ///
    /// # Errors
    /// 文件读取/JSON 解析失败、密文校验失败、密钥缺失或长度非法。
    pub fn load_map(&self) -> Result<Map<String, Value>, SecretError> {
        let bytes = match std::fs::read(&self.data_path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(e) => return Err(SecretError::Unavailable(format!("读取密钥文件失败：{e}"))),
        };
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|e| SecretError::Unavailable(format!("密钥文件不是合法 JSON：{e}")))?;

        // 新密文信封：同时带 alg/nonce/ct。版本号 v 必须先在入口判定，未知版本
        // fail-closed：既不尝试解密，也绝不落到下面的旧明文迁移分支把它当 map 覆盖。
        let looks_like_envelope = value.is_object()
            && value.get("alg").is_some()
            && value.get("nonce").is_some()
            && value.get("ct").is_some();
        if looks_like_envelope {
            if value.get("v").and_then(Value::as_i64) != Some(1) {
                return Err(SecretError::Unavailable(
                    "密文版本不认识（v!=1），拒绝解密或迁移；不会覆盖原文件".to_string(),
                ));
            }
            // 密文在但密钥文件缺失：明确报错，绝不新建空密钥去"解密"或覆盖密文。
            if !self.key_path.exists() {
                return Err(SecretError::Unavailable(
                    "密钥文件缺失，已有密文无法解密；不会覆盖或重置".to_string(),
                ));
            }
            let key = self.ensure_master_key(false)?;
            return decrypt_map(&value, &key);
        }

        // 旧明文 map（{key: "value"}）：读得出来就立刻改写为加密格式（就地替换）。
        let legacy = value.as_object().ok_or_else(|| {
            SecretError::Unavailable(
                "密钥文件格式不认识（既非密文信封也非明文 map），拒绝覆盖".to_string(),
            )
        })?;
        // 先确保主密钥可用，再加密写回；任一步失败都不覆盖原明文文件。
        let key = self.ensure_master_key(true)?;
        save_map_encrypted(&self.data_path, &key, legacy)?;
        Ok(legacy.clone())
    }

    /// 加密并原子写入整个 map（write_private 0600）。
    ///
    /// # Errors
    /// 序列化、AEAD 加密或文件写入失败。
    pub fn save_map(&self, map: &Map<String, Value>) -> Result<(), SecretError> {
        let key = self.ensure_master_key(true)?;
        save_map_encrypted(&self.data_path, &key, map)
    }

    /// 读单个字符串值；不存在返回 `Ok(None)`。
    ///
    /// # Errors
    /// 密钥库读取/解密失败。
    pub fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        let map = self.load_map()?;
        Ok(map.get(key).and_then(Value::as_str).map(str::to_string))
    }

    /// 写入（覆盖）单个字符串值并加密落盘。
    ///
    /// # Errors
    /// 密钥库读取、加密或写入失败。
    pub fn set(&self, key: &str, value: &str) -> Result<(), SecretError> {
        let mut map = self.load_map()?;
        map.insert(key.to_string(), Value::String(value.to_string()));
        self.save_map(&map)
    }

    /// 删除单个键；返回是否原本存在。删除后若 map 非空则重新加密落盘。
    ///
    /// # Errors
    /// 密钥库读取、加密或写入失败（删除失败必须上抛，不得静默保留旧密文）。
    pub fn delete(&self, key: &str) -> Result<bool, SecretError> {
        let mut map = self.load_map()?;
        let existed = map.remove(key).is_some();
        if existed {
            self.save_map(&map)?;
        }
        Ok(existed)
    }
}

/// 把明文 map 用 ChaCha20Poly1305 加密成 `{v,alg,nonce,ct}` 信封字节。
///
/// # Errors
/// 序列化、AEAD 初始化或加密失败。
pub fn encrypt_map(
    map: &Map<String, Value>,
    key: &[u8; SECRETS_KEY_BYTES],
) -> Result<Vec<u8>, SecretError> {
    let plain = serde_json::to_vec(map)
        .map_err(|e| SecretError::Unavailable(format!("序列化密钥库失败：{e}")))?;
    let cipher = ChaCha20Poly1305::new_from_slice(key)
        .map_err(|e| SecretError::Unavailable(format!("初始化 AEAD 失败：{e}")))?;
    // 每次写入都用新的随机 nonce，绝不复用固定值。
    let mut nonce = [0u8; SECRETS_NONCE_BYTES];
    rand::thread_rng().fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &plain,
                aad: SECRETS_AAD,
            },
        )
        .map_err(|e| SecretError::Unavailable(format!("加密密钥库失败：{e}")))?;
    let envelope = serde_json::json!({
        "v": 1,
        "alg": SECRETS_AEAD_ALG,
        "nonce": base64::engine::general_purpose::STANDARD.encode(nonce),
        "ct": base64::engine::general_purpose::STANDARD.encode(ct),
    });
    serde_json::to_vec(&envelope)
        .map_err(|e| SecretError::Unavailable(format!("编码密钥信封失败：{e}")))
}

/// 解密 `{v,alg,nonce,ct}` 信封；AEAD 校验失败（篡改/密钥不匹配）一律报错。
///
/// # Errors
/// 版本/算法不支持、字段缺失或 base64/nonce 长度非法、AEAD 校验失败、明文非 JSON 对象。
pub fn decrypt_map(
    envelope: &Value,
    key: &[u8; SECRETS_KEY_BYTES],
) -> Result<Map<String, Value>, SecretError> {
    if envelope.get("v").and_then(Value::as_i64) != Some(1) {
        return Err(SecretError::Unavailable(
            "密文版本不认识（v!=1）".to_string(),
        ));
    }
    if envelope.get("alg").and_then(Value::as_str) != Some(SECRETS_AEAD_ALG) {
        return Err(SecretError::Unavailable("密文算法不支持".to_string()));
    }
    let nonce_b64 = envelope
        .get("nonce")
        .and_then(Value::as_str)
        .ok_or_else(|| SecretError::Unavailable("密文缺少 nonce".to_string()))?;
    let ct_b64 = envelope
        .get("ct")
        .and_then(Value::as_str)
        .ok_or_else(|| SecretError::Unavailable("密文缺少 ct".to_string()))?;
    let nonce = base64::engine::general_purpose::STANDARD
        .decode(nonce_b64)
        .map_err(|_| SecretError::Unavailable("密文 nonce 损坏".to_string()))?;
    if nonce.len() != SECRETS_NONCE_BYTES {
        return Err(SecretError::Unavailable("密文 nonce 长度不对".to_string()));
    }
    let ct = base64::engine::general_purpose::STANDARD
        .decode(ct_b64)
        .map_err(|_| SecretError::Unavailable("密文 ct 损坏".to_string()))?;
    let cipher = ChaCha20Poly1305::new_from_slice(key)
        .map_err(|e| SecretError::Unavailable(format!("初始化 AEAD 失败：{e}")))?;
    let plain = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ct,
                aad: SECRETS_AAD,
            },
        )
        .map_err(|_| {
            SecretError::Unavailable(
                "密文损坏或密钥不匹配；不会覆盖或重置（AEAD 校验失败）".to_string(),
            )
        })?;
    serde_json::from_slice(&plain).map_err(|_| {
        SecretError::Unavailable("解密后的密钥库不是 JSON 对象；不会覆盖或重置".to_string())
    })
}

/// 加密并原子写入数据文件（write_private 0600）。
///
/// # Errors
/// 建目录、加密或写文件失败。
pub fn save_map_encrypted(
    path: &Path,
    key: &[u8; SECRETS_KEY_BYTES],
    map: &Map<String, Value>,
) -> Result<(), SecretError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| SecretError::Unavailable(format!("创建密钥目录失败：{e}")))?;
    }
    let bytes = encrypt_map(map, key)?;
    write_private(path, &bytes)
        .map_err(|e| SecretError::Unavailable(format!("写入加密密钥文件失败：{e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn temp_dir(tag: &str) -> (std::path::PathBuf, std::sync::MutexGuard<'static, ()>) {
        let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut dir = std::env::temp_dir();
        dir.push(format!(
            "wxlike-secrets-vault-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        (dir, lock)
    }

    fn vault_in(dir: &Path) -> SecretVault {
        SecretVault::new(
            dir.join(SECRETS_DATA_FILE),
            dir.join("keys").join(SECRETS_KEY_FILE),
        )
    }

    #[test]
    fn set_get_delete_roundtrip_is_encrypted_on_disk() {
        let (dir, _lock) = temp_dir("roundtrip");
        let vault = vault_in(&dir);
        vault.set("auth_token", "super-secret-value").expect("set");
        assert_eq!(
            vault.get("auth_token").expect("get"),
            Some("super-secret-value".to_string())
        );

        let raw = std::fs::read(vault.data_path()).expect("read data file");
        let text = String::from_utf8_lossy(&raw);
        assert!(!text.contains("super-secret-value"), "落盘必须是密文");
        assert!(text.contains("\"alg\""), "信封应带 alg 字段");

        assert!(vault.delete("auth_token").expect("delete"));
        assert_eq!(vault.get("auth_token").expect("get after delete"), None);
        // 重复删除幂等返回 false，不报错。
        assert!(!vault.delete("auth_token").expect("idempotent delete"));
    }

    #[test]
    fn tampered_ciphertext_is_rejected() {
        let (dir, _lock) = temp_dir("tamper");
        let vault = vault_in(&dir);
        vault.set("k", "v").expect("seed");
        let raw = std::fs::read(vault.data_path()).expect("read");
        let mut envelope: serde_json::Value = serde_json::from_slice(&raw).expect("envelope json");
        // 确定性地翻转 ct 解码后的首个密文字节（而非 JSON 文本末尾，避免破坏 base64/JSON）。
        let ct_b64 = envelope["ct"].as_str().expect("ct field").to_string();
        let mut ct = base64::engine::general_purpose::STANDARD
            .decode(ct_b64)
            .expect("decode ct");
        assert!(!ct.is_empty(), "密文不应为空");
        ct[0] ^= 0x01;
        envelope["ct"] =
            serde_json::Value::String(base64::engine::general_purpose::STANDARD.encode(ct));
        std::fs::write(
            vault.data_path(),
            serde_json::to_vec(&envelope).expect("re-encode envelope"),
        )
        .expect("tamper write");
        let err = vault.get("k").expect_err("篡改密文必须报错");
        assert!(matches!(err, SecretError::Unavailable(_)), "{err:?}");
        assert!(
            err.to_string().contains("AEAD"),
            "错误应指向 AEAD 校验：{err}"
        );
    }

    #[test]
    fn wrong_master_key_is_rejected() {
        let (dir, _lock) = temp_dir("wrongkey");
        let vault = vault_in(&dir);
        vault.set("k", "v").expect("seed");
        // 用另一把 32 字节密钥替换主密钥文件（长度合法但不匹配）。
        std::fs::write(vault.key_path(), [9u8; SECRETS_KEY_BYTES]).expect("replace key");
        let err = vault.get("k").expect_err("错误密钥必须解密失败");
        assert!(err.to_string().contains("AEAD"), "{err}");
    }

    #[test]
    fn unknown_envelope_version_is_rejected_fail_closed() {
        let (dir, _lock) = temp_dir("unknown-version");
        let vault = vault_in(&dir);
        vault.set("k", "v").expect("seed");
        let original = std::fs::read(vault.data_path()).expect("read seeded envelope");
        // 把 v 改成未知版本 2，但保留 alg/nonce/ct 信封外形。
        let mut envelope: serde_json::Value =
            serde_json::from_slice(&original).expect("parse envelope");
        envelope["v"] = serde_json::json!(2);
        let v2_bytes = serde_json::to_vec(&envelope).expect("encode v2");
        std::fs::write(vault.data_path(), &v2_bytes).expect("write v2 envelope");

        let err = vault.get("k").expect_err("未知版本必须 fail-closed 拒绝");
        assert!(err.to_string().contains("版本"), "{err}");

        // 拒绝后不得覆盖/迁移原文件：字节仍是写入的 v2 信封。
        let after = std::fs::read(vault.data_path()).expect("read after rejection");
        assert_eq!(after, v2_bytes, "未知版本不得被就地迁移或覆盖");
    }

    #[test]
    fn truncated_master_key_is_rejected() {
        let (dir, _lock) = temp_dir("truncated");
        let vault = vault_in(&dir);
        vault.set("k", "v").expect("seed");
        std::fs::write(vault.key_path(), [1u8; 16]).expect("truncate key");
        let err = vault.get("k").expect_err("截断密钥必须拒绝");
        assert!(err.to_string().contains("长度非法"), "{err}");
    }

    #[test]
    fn missing_key_with_ciphertext_is_not_recreated() {
        let (dir, _lock) = temp_dir("missingkey");
        let vault = vault_in(&dir);
        vault.set("k", "v").expect("seed");
        std::fs::remove_file(vault.key_path()).expect("remove key");
        let err = vault.get("k").expect_err("缺密钥不得新建空密钥解密");
        assert!(err.to_string().contains("密钥文件缺失"), "{err}");
        // 密文文件仍在，未被覆盖。
        assert!(vault.data_path().exists());
    }

    #[test]
    fn legacy_plaintext_map_is_migrated_in_place() {
        let (dir, _lock) = temp_dir("legacy");
        let vault = vault_in(&dir);
        // 旧版明文 map 落盘。
        std::fs::write(vault.data_path(), r#"{"auth_token":"old-plain-token"}"#)
            .expect("legacy write");
        let value = vault.get("auth_token").expect("migrated get");
        assert_eq!(value, Some("old-plain-token".to_string()));
        let raw = std::fs::read(vault.data_path()).expect("read migrated");
        let text = String::from_utf8_lossy(&raw);
        assert!(!text.contains("old-plain-token"), "迁移后必须加密落盘");
        assert!(text.contains("\"alg\""));
    }

    #[cfg(unix)]
    #[test]
    fn unix_permissions_are_0600_and_key_dir_0700() {
        use std::os::unix::fs::PermissionsExt as _;
        let (dir, _lock) = temp_dir("perms");
        let vault = vault_in(&dir);
        vault.set("k", "v").expect("seed");
        let data_mode = std::fs::metadata(vault.data_path())
            .expect("data meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(data_mode, 0o600, "数据文件应为 0600，实际 {data_mode:o}");
        let key_mode = std::fs::metadata(vault.key_path())
            .expect("key meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(key_mode, 0o600, "密钥文件应为 0600，实际 {key_mode:o}");
        let key_dir = vault.key_path().parent().expect("key dir");
        let dir_mode = std::fs::metadata(key_dir)
            .expect("dir meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700, "keys 目录应为 0700，实际 {dir_mode:o}");
    }

    #[test]
    fn debug_does_not_leak_secret_bytes() {
        let secret = wxlike_client_core::ports::Secret::from_text("top-secret-value");
        let shown = format!("{secret:?}");
        assert!(!shown.contains("top-secret-value"), "{shown}");
    }
}
