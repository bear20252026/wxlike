//! 桌面端秘密聊天状态 [`SecretStore`]（Olm 账户 + 落盘快照 + 设备密钥）与
//! Unix 0600 原子写文件辅助 [`write_private`]。

use wxlike_core::e2ee::{Crypto, DEVICE_KEY_BYTES};

/// 桌面端的秘密聊天状态：Olm 账户 + 落盘路径 + 设备密钥。
///
/// 单独包一层是因为 `Crypto` 的棘轮**每发/每收一条都会变**，而磁盘上的副本
/// 必须跟着变：只在退出时保存，等于"崩溃后所有会话都解不开"。所以每次
/// 变动都调 [`SecretStore::persist`]。
pub(crate) struct SecretStore {
    pub(crate) crypto: Crypto,
    key: [u8; DEVICE_KEY_BYTES],
    path: std::path::PathBuf,
}

impl SecretStore {
    const SNAPSHOT_FILE: &'static str = "secret-account.bin";
    const KEY_FILE: &'static str = "secret-device.key";

    /// 打开已有状态。`Ok(None)` = 这台设备还没有秘密聊天账户。
    ///
    /// **有快照但没有密钥文件时报错**：那是"数据在、解不开"，不是"新设备"。
    /// 悄悄新建一个身份会让对方的安全码变化而毫无提示。
    pub(crate) fn open(dir: &std::path::Path) -> Result<Option<Self>, String> {
        let path = dir.join(Self::SNAPSHOT_FILE);
        let key_path = dir.join(Self::KEY_FILE);
        if !path.exists() {
            return Ok(None);
        }
        let key = match std::fs::read(&key_path) {
            Ok(bytes) if bytes.len() == DEVICE_KEY_BYTES => {
                let mut key = [0u8; DEVICE_KEY_BYTES];
                key.copy_from_slice(&bytes);
                key
            }
            _ => {
                return Err(format!(
                    "秘密聊天密钥文件缺失或损坏（{}）：无法恢复身份，请删除 {} 后重新启用（会让对方的安全码变化）",
                    key_path.display(),
                    path.display()
                ))
            }
        };
        let blob = std::fs::read(&path).map_err(|e| format!("读秘密聊天快照失败：{e}"))?;
        let plain = wxlike_core::e2ee::open_at_rest(&key, &blob).map_err(|e| e.to_string())?;
        let crypto = Crypto::restore(&plain).map_err(|e| e.to_string())?;
        Ok(Some(Self { crypto, key, path }))
    }

    /// 新建账户（或复用已有的设备密钥）。
    pub(crate) fn create(dir: &std::path::Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
        let key_path = dir.join(Self::KEY_FILE);
        let key = match std::fs::read(&key_path) {
            Ok(bytes) if bytes.len() == DEVICE_KEY_BYTES => {
                let mut key = [0u8; DEVICE_KEY_BYTES];
                key.copy_from_slice(&bytes);
                key
            }
            _ => {
                let mut key = [0u8; DEVICE_KEY_BYTES];
                rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut key);
                write_private(&key_path, &key)?;
                key
            }
        };
        Ok(Self {
            crypto: Crypto::new(wxlike_core::e2ee::Device::new()),
            key,
            path: dir.join(Self::SNAPSHOT_FILE),
        })
    }

    /// 原子写：先写 `.tmp` 再 rename，避免"写一半被杀"留下半截快照。
    pub(crate) fn persist(&self) -> Result<(), String> {
        let plain = self.crypto.snapshot().map_err(|e| e.to_string())?;
        let blob = wxlike_core::e2ee::seal_at_rest(&self.key, &plain).map_err(|e| e.to_string())?;
        write_private(&self.path, &blob)
    }
}

/// 写文件并收紧权限（Unix 0600）。Windows 上靠用户目录 ACL，这里只管 Unix。
pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("替换 {} 失败：{e}", path.display()))?;
    Ok(())
}
