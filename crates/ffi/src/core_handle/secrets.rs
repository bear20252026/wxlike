use super::*;

/// 内存密钥后端：壳把 Android Keystore / iOS Keychain 里的密钥以 JSON 字符串
/// 注入（`CoreHandle::open_with_secrets`），核心只在内存里持有，不落 `secrets.tsv`。
///
/// 与 `wxlike_client_core` 测试里的 `MemSecrets` 同形，但放在 FFI 层（测试
/// 支持模块不对外导出）。`put` 走 async trait，构造期的同步注入用 [`MemSecrets::insert`]。
#[derive(Default)]
pub(super) struct MemSecrets {
    pub(super) items: Mutex<HashMap<String, Vec<u8>>>,
}

impl MemSecrets {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// 同步写入（构造 `open_with_secrets` 时用）。
    pub(super) fn insert(&self, key: &str, value: Vec<u8>) {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string(), value);
    }
}

#[async_trait::async_trait]
impl Secrets for MemSecrets {
    async fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        let items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        Ok(items.get(key).map(|bytes| Secret::new(bytes.clone())))
    }

    async fn put(&self, key: &str, value: Secret) -> Result<(), SecretError> {
        self.insert(key, value.expose().to_vec());
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        Ok(())
    }
}
