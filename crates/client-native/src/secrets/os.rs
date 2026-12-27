//! OS 钥匙串优先 + AEAD 文件兜底的统一密钥后端（桌面）。
//!
//! 编排规则（与桌面历史实现一致，issue #653 问题3 加固）：
//!
//! * **读**：先查 OS keyring；命中返回 [`SecretRead::OsFound`]。`NoEntry` 视为
//!   后端可达但无此键（[`SecretRead::OsMissing`]），继续查加密文件；其它 keyring
//!   错误视为后端不可用（[`SecretRead::Unavailable`]），同样降级文件。
//! * **写**：keyring 写入后必须用**全新 Entry** 回读同一值才认定持久化（Linux
//!   未启用原生 feature 时 keyring 回退进程内 mock，同 Entry 可读但跨 Entry/重启
//!   丢失）。持久化成功后**同步删除回退 secrets-file.json 同名旧值**，删除失败
//!   上抛，避免旧 token 在 keyring 不可用时从文件复活；写失败/不可持久化则降级
//!   AEAD 文件，绝不退回明文。
//! * **删**：无论 keyring 成功 / `NoEntry` / 失败，都继续清回退文件；文件删除
//!   错误必须上抛，不能用 `Ok(false)` 静默保留旧密文。
//!
//! keyring 具体实现藏在 [`KeyringPort`] 后面，生产用 [`RealKeyring`]，单测注入
//! 内存 mock 以确定性覆盖"写成功清旧文件 / 回读不持久化降级 / 删除文件错误上抛"。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use wxlike_client_core::ports::SecretError;

use super::vault::{SecretVault, SECRETS_DATA_FILE, SECRETS_KEY_FILE};
use super::{redact_log_text, SecretsBackend};

/// 桌面 OS 钥匙串统一适配层：`keyring-core` 只提供接口与默认 store 槽位，
/// 各平台 store 显式注册，避免 `default-features=false` 静默落内存 mock。
mod keyring {
    use std::sync::OnceLock;

    pub use keyring_core::{Error, Result};

    static STORE_INIT: OnceLock<std::result::Result<(), String>> = OnceLock::new();

    fn init_store() -> std::result::Result<(), String> {
        #[cfg(target_os = "macos")]
        let store =
            apple_native_keyring_store::keychain::Store::new().map_err(|err| err.to_string())?;
        #[cfg(target_os = "windows")]
        let store = windows_native_keyring_store::Store::new().map_err(|err| err.to_string())?;
        #[cfg(target_os = "linux")]
        let store =
            zbus_secret_service_keyring_store::Store::new().map_err(|err| err.to_string())?;
        keyring_core::set_default_store(store);
        Ok(())
    }

    pub struct Entry(keyring_core::Entry);

    impl Entry {
        pub fn new(service: &str, user: &str) -> Result<Self> {
            if STORE_INIT.get_or_init(init_store).is_err() {
                return Err(Error::NoDefaultStore);
            }
            keyring_core::Entry::new(service, user).map(Self)
        }

        pub fn get_password(&self) -> Result<String> {
            self.0.get_password()
        }

        pub fn set_password(&self, password: &str) -> Result<()> {
            self.0.set_password(password)
        }

        pub fn delete_credential(&self) -> Result<()> {
            self.0.delete_credential()
        }
    }
}

/// 读结果：区分 keyring 命中 / 可达但缺失 / 文件命中 / 整体不可用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretRead {
    /// keyring 命中（原始字节）。
    OsFound(Vec<u8>),
    /// keyring 后端可达但无此键，且加密文件也无此键。
    OsMissing,
    /// 加密文件命中（keyring 无此键或不可用后回退）。
    FileFound(Vec<u8>),
    /// keyring 不可用且加密文件无此键（宿主按运行时状态报 unknown/none）。
    Unavailable,
}

/// 删除结果：各后端是否实际删除/存在，供宿主拼 `deleted` 回执。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EraseOutcome {
    /// 任一后端原本存在（keyring 删除成功 / NoEntry 视为已删 / 文件删除命中）。
    pub existed: bool,
    /// keyring 删除成功。
    pub keyring_deleted: bool,
    /// keyring 返回 NoEntry（本来就不存在，视为已删）。
    pub keyring_no_entry: bool,
    /// 加密文件删除命中。
    pub file_deleted: bool,
    /// keyring 明确删除失败的**脱敏**原因（`None` 表示成功 / NoEntry / 未尝试）。
    ///
    /// 宿主必须据此判断：keyring 失败时即使回退文件已清，也不能向调用方报完全成功，
    /// 否则 OS 钥匙串里可能仍残留旧凭据（假成功）。
    pub keyring_error: Option<String>,
}

/// keyring 读操作的结构化结果（错误串为原始 Display，由编排层脱敏后落日志）。
#[derive(Clone, Debug)]
pub(crate) enum KeyringRead {
    Found(Vec<u8>),
    Missing,
    Unavailable(String),
}

/// keyring 写操作结果。
#[derive(Clone, Debug, Default)]
pub(crate) enum KeyringWrite {
    /// 写入且全新 Entry 回读一致，确认真实持久化。
    Durable,
    /// 写入成功但回读不一致（进程内 mock 等），需降级文件。
    #[default]
    NotDurable,
    /// 写入失败（后端不可用等）。
    Failed(String),
}

/// keyring 删除结果。
#[derive(Clone, Debug, Default)]
pub(crate) enum KeyringDelete {
    Deleted,
    /// 本来就不存在（默认形态，测试 mock 未显式配置时安全）。
    #[default]
    NoEntry,
    Failed(String),
}

/// keyring 操作端口：生产实现 [`RealKeyring`]，测试可注入 mock。
pub(crate) trait KeyringPort: Send + Sync {
    /// 读一条凭据。
    fn read(&self, key: &str) -> KeyringRead;
    /// 写并做持久回读校验。
    fn write_durable(&self, key: &str, value: &str) -> KeyringWrite;
    /// 删除一条凭据。
    fn delete(&self, key: &str) -> KeyringDelete;
}

/// 单次 OS 钥匙串调用的上限。macOS 默认 keychain 被锁定或无 UI 会话时，
/// Security framework 的 `SecItem*` 调用可能一直等解锁/弹窗而不返回；桌面
/// 启动/CI 测试不能因此无限挂起，超时按「钥匙串暂不可用」降级到 AEAD 文件。
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
const KEYRING_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// 在独立线程里跑一次 keyring 调用，`timeout` 内没回来就返回 `fallback`。
///
/// 设计取舍：
/// - 每次操作一个短命线程，不把可能阻塞的 Security/DBus 调用放在 tokio
///   worker 或启动主线上；超时线程被分离，由操作系统在进程退出时回收。
/// - 生产者-消费者用同步 channel；调用方超时后 drop receiver，晚到的结果被丢弃。
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn run_keyring_op_with_timeout<T, F>(timeout: std::time::Duration, fallback: T, op: F) -> T
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("wxlike-keyring".to_string())
        .spawn(move || {
            let _ = tx.send(op());
        });
    if spawned.is_err() {
        return fallback;
    }
    rx.recv_timeout(timeout).unwrap_or(fallback)
}

/// 生产 keyring 调用统一入口（带超时降级）。
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn run_keyring_op<T, F>(fallback: T, op: F) -> T
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    run_keyring_op_with_timeout(KEYRING_CALL_TIMEOUT, fallback, op)
}

/// 生产 keyring 后端（keyring crate，桌面三平台）。
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
struct RealKeyring {
    service: String,
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl RealKeyring {
    fn new(service: String) -> Self {
        Self { service }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl KeyringPort for RealKeyring {
    fn read(&self, key: &str) -> KeyringRead {
        let service = self.service.clone();
        let key = key.to_string();
        run_keyring_op(
            KeyringRead::Unavailable("OS 钥匙串调用超时（钥匙串可能被锁定或等待解锁）".to_string()),
            move || {
                let Ok(entry) = keyring::Entry::new(&service, &key) else {
                    return KeyringRead::Unavailable("keyring::Entry::new 失败".to_string());
                };
                match entry.get_password() {
                    Ok(value) => KeyringRead::Found(value.into_bytes()),
                    Err(keyring::Error::NoEntry) => KeyringRead::Missing,
                    Err(err) => KeyringRead::Unavailable(err.to_string()),
                }
            },
        )
    }

    fn write_durable(&self, key: &str, value: &str) -> KeyringWrite {
        let service = self.service.clone();
        let key = key.to_string();
        let value = value.to_string();
        run_keyring_op(
            KeyringWrite::Failed("OS 钥匙串写入超时（钥匙串可能被锁定或等待解锁）".to_string()),
            move || {
                let Ok(entry) = keyring::Entry::new(&service, &key) else {
                    return KeyringWrite::Failed("keyring::Entry::new 失败".to_string());
                };
                if let Err(err) = entry.set_password(&value) {
                    return KeyringWrite::Failed(err.to_string());
                }
                // 回读必须用**新的 Entry**：同 Entry 能读回可能只是进程内 mock。
                // 区分“回读值不一致”与“回读本身失败（锁链/权限）”，后者把真实错误
                // 报到日志与探针，避免 macOS 锁链只留下一句笼统的 NotDurable。
                match keyring::Entry::new(&service, &key).and_then(|fresh| fresh.get_password()) {
                    Ok(stored) if stored == value => KeyringWrite::Durable,
                    Ok(_) => KeyringWrite::NotDurable,
                    Err(err) => KeyringWrite::Failed(format!("keyring 回读校验失败: {err}")),
                }
            },
        )
    }

    fn delete(&self, key: &str) -> KeyringDelete {
        let service = self.service.clone();
        let key = key.to_string();
        run_keyring_op(
            KeyringDelete::Failed("OS 钥匙串删除超时（钥匙串可能被锁定或等待解锁）".to_string()),
            move || {
                let Ok(entry) = keyring::Entry::new(&service, &key) else {
                    return KeyringDelete::Failed("keyring::Entry::new 失败".to_string());
                };
                match entry.delete_credential() {
                    Ok(()) => KeyringDelete::Deleted,
                    Err(keyring::Error::NoEntry) => KeyringDelete::NoEntry,
                    Err(err) => KeyringDelete::Failed(err.to_string()),
                }
            },
        )
    }
}

/// 平台明确没有可用 keyring（例如无 D-Bus 的 Linux）时的快速失败端口：
/// 不再尝试 `Entry::new`/`set_password`，直接让编排层降级 AEAD 文件。
struct UnavailableKeyring {
    reason: String,
}

impl KeyringPort for UnavailableKeyring {
    fn read(&self, _key: &str) -> KeyringRead {
        KeyringRead::Unavailable(self.reason.clone())
    }

    fn write_durable(&self, _key: &str, _value: &str) -> KeyringWrite {
        KeyringWrite::Failed(self.reason.clone())
    }

    fn delete(&self, _key: &str) -> KeyringDelete {
        KeyringDelete::Failed(self.reason.clone())
    }
}

/// 统一密钥后端：OS keyring 优先，AEAD 文件兜底。
pub struct OsSecrets {
    vault: Option<SecretVault>,
    keyring: Arc<dyn KeyringPort>,
}

impl OsSecrets {
    /// 用 keyring 服务名与数据目录构造；`data_dir=None` 时文件兜底不可用
    /// （keyring 失败/不可持久化时硬失败，绝不退回明文）。
    #[must_use]
    pub fn new(service: impl Into<String>, data_dir: Option<&Path>) -> Self {
        let service = service.into();
        let vault = data_dir.map(|dir| {
            SecretVault::new(
                dir.join(SECRETS_DATA_FILE),
                dir.join("keys").join(SECRETS_KEY_FILE),
            )
        });
        let keyring: Arc<dyn KeyringPort> = if keyring_dbus_precheck() {
            Arc::new(RealKeyring::new(service))
        } else {
            Arc::new(UnavailableKeyring {
                reason: "当前会话没有可用的系统钥匙串（Linux 无 D-Bus/Secret Service）".to_string(),
            })
        };
        Self { vault, keyring }
    }

    /// 测试/装配注入自定义 keyring 端口（生产走 [`OsSecrets::new`]）。
    #[cfg(test)]
    pub(crate) fn with_port(data_dir: Option<&Path>, keyring: Arc<dyn KeyringPort>) -> Self {
        let vault = data_dir.map(|dir| {
            SecretVault::new(
                dir.join(SECRETS_DATA_FILE),
                dir.join("keys").join(SECRETS_KEY_FILE),
            )
        });
        Self { vault, keyring }
    }

    /// 暴露文件后端，供宿主在操作后取走 ACL 记账结果。
    #[must_use]
    pub fn vault(&self) -> Option<&SecretVault> {
        self.vault.as_ref()
    }

    /// 读：keyring 优先，NoEntry/错误回退 AEAD 文件。
    ///
    /// # Errors
    /// 文件后端读取/解密失败。
    pub fn read(&self, key: &str) -> Result<SecretRead, SecretError> {
        let mut keyring_reachable = false;
        match self.keyring.read(key) {
            KeyringRead::Found(value) => return Ok(SecretRead::OsFound(value)),
            KeyringRead::Missing => {
                // 后端可达，只是没有这条；继续查本地加密文件（历史降级写入）。
                keyring_reachable = true;
            }
            KeyringRead::Unavailable(err) => {
                // keyring 错误 Display 可能内嵌 key（手机号/邮箱/token），先脱敏再落日志。
                eprintln!(
                    "[platform.secrets] keyring 读取失败，降级加密文件存储 key={} err={}",
                    redact_log_text(key),
                    redact_log_text(&err)
                );
            }
        }
        match self.vault_get(key)? {
            Some(value) => Ok(SecretRead::FileFound(value)),
            None => {
                if keyring_reachable {
                    Ok(SecretRead::OsMissing)
                } else {
                    Ok(SecretRead::Unavailable)
                }
            }
        }
    }

    /// 写：keyring 持久化成功则同步清回退文件（失败上抛）；否则降级 AEAD 文件。
    ///
    /// # Errors
    /// keyring 持久化后清理回退文件失败，或 keyring 不可用且文件后端不可用/写入失败。
    pub fn write(&self, key: &str, value: &str) -> Result<SecretsBackend, SecretError> {
        match self.keyring.write_durable(key, value) {
            KeyringWrite::Durable => {
                // keyring 已持久化新值；同步移除回退加密文件同名旧值，防止旧 token
                // 在 keyring 不可用/被删时从文件复活。文件删除失败必须上抛。
                self.vault_delete(key)?;
                return Ok(SecretsBackend::OsKeychain);
            }
            KeyringWrite::NotDurable => {
                eprintln!(
                    "[platform.secrets] keyring 写入不可持久回读，降级 AEAD 加密文件存储 key={}",
                    redact_log_text(key)
                );
            }
            KeyringWrite::Failed(err) => {
                eprintln!(
                    "[platform.secrets] keyring 写入失败，降级 AEAD 加密文件存储 key={} err={}",
                    redact_log_text(key),
                    redact_log_text(&err)
                );
            }
        }
        // 无 keyring 或不可持久化时走加密文件；密钥文件建不出来会硬失败，绝不退回明文。
        let vault = self.vault.as_ref().ok_or_else(|| {
            SecretError::Unavailable(
                "系统钥匙串不可用且应用数据目录不可用，无法安全持久化密钥".to_string(),
            )
        })?;
        vault.set(key, value)?;
        Ok(SecretsBackend::EncryptedFile)
    }

    /// 删：keyring 与回退文件都清；文件删除错误上抛，不静默保留旧密文。
    ///
    /// # Errors
    /// 回退加密文件删除/解密失败。
    pub fn erase(&self, key: &str) -> Result<EraseOutcome, SecretError> {
        let mut keyring_deleted = false;
        let mut keyring_no_entry = false;
        let mut keyring_error: Option<String> = None;
        match self.keyring.delete(key) {
            KeyringDelete::Deleted => {
                keyring_deleted = true;
            }
            KeyringDelete::NoEntry => {
                // 本来就不存在，视为已删；继续清文件兜底。
                keyring_no_entry = true;
            }
            KeyringDelete::Failed(err) => {
                // 错误 Display 可能内嵌 key/secret，先脱敏再落日志与回传宿主。
                let redacted = redact_log_text(&err);
                eprintln!(
                    "[platform.secrets] keyring 删除失败，继续清文件存储 key={} err={redacted}",
                    redact_log_text(key)
                );
                keyring_error = Some(redacted);
            }
        }
        // 无论 keyring 成功 / 不存在 / 失败，都同步清回退加密文件；文件错误必须上抛。
        let file_deleted = self.vault_delete(key)?;
        Ok(EraseOutcome {
            existed: keyring_deleted || keyring_no_entry || file_deleted,
            keyring_deleted,
            keyring_no_entry,
            file_deleted,
            keyring_error,
        })
    }

    fn vault_get(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
        match &self.vault {
            Some(vault) => Ok(vault.get(key)?.map(String::into_bytes)),
            None => Ok(None),
        }
    }

    fn vault_delete(&self, key: &str) -> Result<bool, SecretError> {
        match &self.vault {
            Some(vault) => vault.delete(key),
            None => Ok(false),
        }
    }
}

/// 把任意字节编码成 keyring/vault 能保存的文本：`hex:` 前缀 + 十六进制。
/// 缓存密钥是随机 32 字节，不是合法 UTF-8；不编码会在 keyring 写入时丢失字节。
fn encode_secret_bytes(bytes: &[u8]) -> String {
    format!(
        "hex:{}",
        wxlike_client_core::cache_cipher::hex::encode(bytes)
    )
}

/// 兼容历史桌面写入的纯文本 token（无 `hex:` 前缀按原字节读取）。
fn decode_secret_bytes(value: &[u8]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(value) else {
        return value.to_vec();
    };
    let Some(hex_text) = text.strip_prefix("hex:") else {
        return value.to_vec();
    };
    wxlike_client_core::cache_cipher::hex::decode(hex_text).unwrap_or_else(|| value.to_vec())
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
impl wxlike_client_core::ports::Secrets for OsSecrets {
    async fn get(
        &self,
        key: &str,
    ) -> Result<Option<wxlike_client_core::ports::Secret>, SecretError> {
        match self.read(key)? {
            SecretRead::OsFound(value) | SecretRead::FileFound(value) => Ok(Some(
                wxlike_client_core::ports::Secret::new(decode_secret_bytes(&value)),
            )),
            SecretRead::OsMissing | SecretRead::Unavailable => Ok(None),
        }
    }

    async fn put(
        &self,
        key: &str,
        value: wxlike_client_core::ports::Secret,
    ) -> Result<(), SecretError> {
        self.write(key, &encode_secret_bytes(value.expose()))?;
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), SecretError> {
        let outcome = self.erase(key)?;
        if let Some(err) = outcome.keyring_error {
            return Err(SecretError::Unavailable(err));
        }
        Ok(())
    }
}

/// 启动期 keyring 可达性探针：对固定探针键 set→全新 Entry get→delete。
///
/// Linux 无 D-Bus/Secret Service 时 `Entry::new` 可能仍成功，但 `set_password`
/// 会阻塞/返回 Err；先做无 D-Bus 预检快速失败，再在后台线程真探测。据此如实报
/// false，宿主 `platform.secrets.*` 走应用数据目录 AEAD 文件兜底。
/// 探测与生产 keyring 调用共用 `KEYRING_CALL_TIMEOUT`：macOS 默认 keychain
/// 被锁住时 Security framework 可能不返回，超时按不可用处理而不是卡死启动/测试。
#[must_use]
pub fn probe_keyring_os_backed(service: &str) -> bool {
    if !keyring_dbus_precheck() {
        return false;
    }
    let service = service.to_string();
    run_keyring_op(false, move || {
        const PROBE_KEY: &str = "__capability_probe__";
        let Ok(entry) = keyring::Entry::new(&service, PROBE_KEY) else {
            return false;
        };
        if entry.set_password("probe").is_err() {
            return false;
        }
        // 用全新 Entry 回读：仅同 Entry 可读说明是进程内 mock 后端，不算真实持久化钥匙串。
        let readable = keyring::Entry::new(&service, PROBE_KEY)
            .and_then(|fresh| fresh.get_password())
            .is_ok_and(|value| value == "probe");
        // 清理探针键；删除失败不影响探测结论（键名固定且非用户数据）。
        let _ = entry.delete_credential();
        readable
    })
}

/// Linux 会话总线预检：既无 `DBUS_SESSION_BUS_ADDRESS` 也无系统总线套接字时，
/// Secret Service 基本不可用，直接跳过 keyring 探测，避免 D-Bus 连接卡死启动。
#[cfg(target_os = "linux")]
pub fn keyring_dbus_precheck() -> bool {
    std::env::var("DBUS_SESSION_BUS_ADDRESS").is_ok()
        || std::path::Path::new("/run/dbus/system_bus_socket").exists()
}

/// 非 Linux 平台默认认为 keyring 后端存在（macOS Keychain / Windows Credential Manager）。
#[cfg(not(target_os = "linux"))]
pub fn keyring_dbus_precheck() -> bool {
    true
}

/// 数据目录解析辅助：`WXLIKE_DATA_DIR` 覆盖优先，否则用宿主传入的 app data dir。
/// 桌面 ui 仍负责 Tauri `app.path().app_data_dir()` 解析，这里只做 env 覆盖口径。
#[must_use]
pub fn resolve_data_dir(app_data_dir: Option<PathBuf>) -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("WXLIKE_DATA_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    app_data_dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MockKeyring {
        store: Mutex<HashMap<String, String>>,
        /// write_durable 返回的形态。
        write: Mutex<KeyringWrite>,
        /// delete 返回的形态。
        delete: Mutex<KeyringDelete>,
        /// read 返回的形态（None = 按 store 真实读）。
        read_override: Mutex<Option<KeyringRead>>,
    }

    impl MockKeyring {
        fn with_write(self, write: KeyringWrite) -> Self {
            *self.write.lock().unwrap_or_else(|e| e.into_inner()) = write;
            self
        }
        fn with_delete(self, delete: KeyringDelete) -> Self {
            *self.delete.lock().unwrap_or_else(|e| e.into_inner()) = delete;
            self
        }
    }

    impl KeyringPort for MockKeyring {
        fn read(&self, key: &str) -> KeyringRead {
            if let Some(override_read) = self
                .read_override
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                return override_read;
            }
            match self
                .store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(key)
            {
                Some(v) => KeyringRead::Found(v.as_bytes().to_vec()),
                None => KeyringRead::Missing,
            }
        }
        fn write_durable(&self, key: &str, value: &str) -> KeyringWrite {
            let outcome = self.write.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if matches!(outcome, KeyringWrite::Durable) {
                self.store
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key.to_string(), value.to_string());
            }
            outcome
        }
        fn delete(&self, key: &str) -> KeyringDelete {
            let outcome = self
                .delete
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if matches!(outcome, KeyringDelete::Deleted) {
                self.store
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(key);
            }
            outcome
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let mut dir = std::env::temp_dir();
        dir.push(format!(
            "wxlike-os-secrets-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn durable_keyring_write_clears_legacy_fallback_file() {
        let dir = temp_dir("durable");
        let vault = SecretVault::new(
            dir.join(SECRETS_DATA_FILE),
            dir.join("keys").join(SECRETS_KEY_FILE),
        );
        // 历史降级写入：回退文件里有旧 token。
        vault
            .set("auth_token", "old-fallback-secret")
            .expect("seed");
        assert!(vault.get("auth_token").expect("seed get").is_some());

        let mock = Arc::new(MockKeyring::default().with_write(KeyringWrite::Durable));
        let secrets = OsSecrets::with_port(Some(&dir), mock);
        let backend = secrets
            .write("auth_token", "new-keyring-token")
            .expect("write");
        assert_eq!(backend, SecretsBackend::OsKeychain);

        // keyring 持久化成功后回退文件同名旧值必须被清。
        assert_eq!(vault.get("auth_token").expect("vault after clear"), None);
    }

    #[test]
    fn non_durable_keyring_write_degrades_to_encrypted_file() {
        let dir = temp_dir("nondurable");
        let mock = Arc::new(MockKeyring::default().with_write(KeyringWrite::NotDurable));
        let secrets = OsSecrets::with_port(Some(&dir), mock);
        let backend = secrets
            .write("refresh_token", "new-refresh")
            .expect("write");
        assert_eq!(backend, SecretsBackend::EncryptedFile);

        let vault = secrets.vault().expect("vault");
        assert_eq!(
            vault.get("refresh_token").expect("vault get"),
            Some("new-refresh".to_string())
        );
        // 落盘必须密文。
        let raw = std::fs::read(vault.data_path()).expect("read");
        assert!(!String::from_utf8_lossy(&raw).contains("new-refresh"));
    }

    #[test]
    fn keyring_write_failure_degrades_to_file() {
        let dir = temp_dir("writefail");
        let mock =
            Arc::new(MockKeyring::default().with_write(KeyringWrite::Failed("locked".into())));
        let secrets = OsSecrets::with_port(Some(&dir), mock);
        let backend = secrets.write("k", "v").expect("degrade write");
        assert_eq!(backend, SecretsBackend::EncryptedFile);
    }

    #[test]
    fn delete_always_clears_file_and_propagates_file_error() {
        let dir = temp_dir("delete");
        let vault = SecretVault::new(
            dir.join(SECRETS_DATA_FILE),
            dir.join("keys").join(SECRETS_KEY_FILE),
        );
        vault.set("auth_token", "old").expect("seed");

        let mock = Arc::new(MockKeyring::default().with_delete(KeyringDelete::Deleted));
        let secrets = OsSecrets::with_port(Some(&dir), mock);
        let outcome = secrets.erase("auth_token").expect("erase");
        assert!(outcome.keyring_deleted);
        assert!(outcome.file_deleted);
        assert!(outcome.existed);
        assert_eq!(vault.get("auth_token").expect("after erase"), None);

        // 文件删除错误必须上抛：把数据文件路径变成目录，load/delete 必失败。
        let bad_dir = temp_dir("delete-err");
        let data_path = bad_dir.join(SECRETS_DATA_FILE);
        std::fs::create_dir_all(&data_path).expect("make data path a directory");
        let mock2 = Arc::new(MockKeyring::default().with_delete(KeyringDelete::NoEntry));
        let secrets2 = OsSecrets::with_port(Some(&bad_dir), mock2);
        let err = secrets2
            .erase("auth_token")
            .expect_err("文件删除错误必须上抛");
        assert!(matches!(err, SecretError::Unavailable(_)), "{err:?}");
    }

    #[test]
    fn keyring_failure_is_observable_but_file_still_cleared() {
        // 窗口：keyring 明确删除失败 + 回退文件删除成功。编排层必须把 keyring 失败
        // 经 EraseOutcome.keyring_error 暴露给宿主，不得让宿主仅凭 existed 报假成功。
        let dir = temp_dir("delete-keyring-fail");
        let vault = SecretVault::new(
            dir.join(SECRETS_DATA_FILE),
            dir.join("keys").join(SECRETS_KEY_FILE),
        );
        vault.set("auth_token", "old").expect("seed");

        let mock = Arc::new(
            MockKeyring::default().with_delete(KeyringDelete::Failed("keychain locked".into())),
        );
        let secrets = OsSecrets::with_port(Some(&dir), mock);
        let outcome = secrets
            .erase("auth_token")
            .expect("keyring 失败时仍应清文件并返回 outcome");

        assert!(outcome.keyring_error.is_some(), "keyring 失败必须可观测");
        assert!(!outcome.keyring_deleted);
        assert!(!outcome.keyring_no_entry);
        assert!(outcome.file_deleted, "回退加密文件仍须被清理");
        assert!(outcome.existed);
        assert_eq!(vault.get("auth_token").expect("after erase"), None);
    }

    #[test]
    fn read_prefers_keyring_and_falls_back_to_file() {
        let dir = temp_dir("read");
        let vault = SecretVault::new(
            dir.join(SECRETS_DATA_FILE),
            dir.join("keys").join(SECRETS_KEY_FILE),
        );
        vault.set("file_key", "from-file").expect("seed file");

        // keyring 命中。
        let mock = MockKeyring::default();
        mock.store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert("os_key".into(), "from-os".into());
        let secrets = OsSecrets::with_port(Some(&dir), Arc::new(mock));
        assert_eq!(
            secrets.read("os_key").expect("read"),
            SecretRead::OsFound(b"from-os".to_vec())
        );

        // keyring NoEntry + 文件命中。
        let secrets = OsSecrets::with_port(Some(&dir), Arc::new(MockKeyring::default()));
        assert_eq!(
            secrets.read("file_key").expect("read"),
            SecretRead::FileFound(b"from-file".to_vec())
        );

        // keyring NoEntry + 文件无 → OsMissing（后端可达）。
        assert_eq!(
            secrets.read("missing").expect("read"),
            SecretRead::OsMissing
        );

        // keyring 不可用 + 文件无 → Unavailable。
        let bad = MockKeyring::default();
        *bad.read_override.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(KeyringRead::Unavailable("locked".into()));
        let secrets = OsSecrets::with_port(Some(&dir), Arc::new(bad));
        assert_eq!(
            secrets.read("missing").expect("read"),
            SecretRead::Unavailable
        );
    }

    #[test]
    fn no_data_dir_and_keyring_failure_hard_fails_without_plaintext() {
        let mock = Arc::new(MockKeyring::default().with_write(KeyringWrite::Failed("x".into())));
        let secrets = OsSecrets::with_port(None, mock);
        let err = secrets.write("k", "v").expect_err("无文件兜底时必须硬失败");
        assert!(matches!(err, SecretError::Unavailable(_)), "{err:?}");
    }
    /// 真实 runner 证据：macOS Keychain / Windows Credential Manager 往返。
    ///
    /// 默认忽略（Linux 无 Secret Service 的容器不能冒充 OS 后端）；CI `native`
    /// 作业在 macOS/Windows 上显式 `--ignored` 运行，证明写入确实落在 OS
    /// 钥匙串（新 Entry/新 OsSecrets 可回读）、不生成回退文件，并能删除。
    #[test]
    #[ignore = "requires real OS keyring runner (macOS Keychain / Windows Credential Manager)"]
    fn real_os_keyring_roundtrip_persists_and_deletes() {
        let service = format!("com.wxlike.desktop.ci.{}", std::process::id());
        let dir = temp_dir("os-backed-real-runner");
        let secrets = OsSecrets::new(&service, Some(&dir));
        let key = "wxlike.cache.key";
        let value = "real-os-keyring-roundtrip-value";

        let backend = secrets.write(key, value).expect("OS keyring write");
        assert_eq!(
            backend,
            SecretsBackend::OsKeychain,
            "真实 runner 上必须落 OS 钥匙串，而不是加密文件兜底"
        );
        assert_eq!(
            secrets.read(key).expect("read"),
            SecretRead::OsFound(value.as_bytes().to_vec()),
            "写入后应立即经 OS 钥匙串读回"
        );
        assert_eq!(
            secrets.vault().expect("vault").get(key).expect("vault get"),
            None,
            "OS 钥匙串持久化成功后不得同时写回退加密文件"
        );
        assert!(
            !dir.join(super::SECRETS_DATA_FILE).exists(),
            "不得生成回退 secrets-file.json"
        );
        assert!(
            !dir.join("secrets.tsv").exists(),
            "不得生成明文 secrets.tsv"
        );

        // 全新 OsSecrets/全新 Entry（不共享任何内存态）仍读到同一值：证明真实持久层。
        let fresh = OsSecrets::new(&service, None);
        assert_eq!(
            fresh.read(key).expect("fresh read"),
            SecretRead::OsFound(value.as_bytes().to_vec()),
            "新实例必须从 OS 钥匙串读回持久值"
        );

        let erased = fresh.erase(key).expect("erase");
        assert!(erased.keyring_deleted, "OS 钥匙串删除应成功: {erased:?}");
        assert_eq!(erased.keyring_error, None);
        assert_eq!(
            fresh.read(key).expect("read after erase"),
            SecretRead::OsMissing,
            "删除后应返回 OsMissing"
        );
    }

    #[tokio::test]
    async fn secrets_port_cache_key_lands_in_os_keyring_not_plaintext_file() {
        let dir = temp_dir("os-backed-cache-key");
        let store = Arc::new(MockKeyring::default().with_write(KeyringWrite::Durable));
        let os = OsSecrets::with_port(Some(&dir), store.clone());
        // 通过统一 Secrets 端口生成并写入缓存密钥：keyring 持久化成功时不能
        // 同时落一个明文/回退文件。
        let cipher = crate::secrets::CacheCipher::load_or_create(&os)
            .await
            .expect("load_or_create cache key");
        let sealed = cipher.seal(b"payload").expect("seal");
        assert_eq!(cipher.open(&sealed).expect("open"), b"payload");

        let stored = store
            .store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        assert!(
            stored.contains_key("wxlike.cache.key") || stored.keys().any(|k| k.contains("cache")),
            "缓存密钥应写入 OS keyring，实际键：{:?}",
            stored.keys().collect::<Vec<_>>()
        );
        assert!(
            !dir.join("secrets.tsv").exists(),
            "OS 后端路径不得生成明文 secrets.tsv"
        );
        assert!(
            os.vault()
                .expect("vault")
                .get("wxlike.cache.key")
                .expect("vault get")
                .is_none(),
            "keyring 持久化成功后不得同时保留回退文件同名值"
        );
    }

    #[test]
    fn keyring_timeout_wrapper_falls_back_without_blocking() {
        let started = std::time::Instant::now();
        let value = super::run_keyring_op_with_timeout(
            std::time::Duration::from_millis(40),
            "fallback",
            || {
                std::thread::sleep(std::time::Duration::from_millis(300));
                "late"
            },
        );
        assert_eq!(value, "fallback");
        assert!(
            started.elapsed() < std::time::Duration::from_millis(250),
            "超时必须及时返回 fallback，不能等待阻塞线程结束"
        );
    }

    #[test]
    fn keyring_timeout_wrapper_returns_quick_value() {
        let value = super::run_keyring_op_with_timeout(
            std::time::Duration::from_secs(2),
            "fallback",
            || "fast",
        );
        assert_eq!(value, "fast");
    }
}
