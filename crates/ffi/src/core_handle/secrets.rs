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

/// 原生壳（Android Keystore / iOS Keychain）实现的密钥回调端口（#685）。
///
/// 壳在 Kotlin/Swift 侧把密钥放进系统安全存储，Rust 核心经
/// [`CallbackSecrets`] 适配成 client-core 的 async [`Secrets`] 端口。
///
/// 约束：
/// * `get` 不存在必须返回 `Ok(None)`，**不是错误**；
/// * 回调实现与适配器都**不得把 secret 字节写进日志/`Debug`**；
/// * 回调是同步 FFI 调用（壳可在阻塞线程/FFI 运行时执行 Keystore binder 调用），
///   适配器在 async fn 里直接调用，不引入第二套 runtime。
#[uniffi::export(callback_interface)]
pub trait SecretsCallback: Send + Sync {
    /// 读取密钥原始字节；不存在返回 `Ok(None)`。
    fn get(&self, key: String) -> Result<Option<Vec<u8>>, WxlikeError>;
    /// 写入（覆盖）密钥原始字节。
    fn put(&self, key: String, value: Vec<u8>) -> Result<(), WxlikeError>;
    /// 删除密钥（幂等，不存在也返回 `Ok(())`）。
    fn delete(&self, key: String) -> Result<(), WxlikeError>;
}

/// 把 [`SecretsCallback`] 适配为 client-core async [`Secrets`] 端口的薄适配器。
///
/// 错误映射：壳侧 `Permission`（用户/系统拒绝、Keystore 锁定）→
/// [`SecretError::Denied`]；其余（不可用、IO、解码等）→ [`SecretError::Unavailable`]。
pub(super) struct CallbackSecrets {
    callback: Arc<dyn SecretsCallback>,
}

impl CallbackSecrets {
    /// 从 UniFFI 回调对象构造（`Box<dyn SecretsCallback>` → `Arc`）。
    pub(super) fn new(callback: Box<dyn SecretsCallback>) -> Self {
        Self {
            callback: Arc::from(callback),
        }
    }
}

#[async_trait::async_trait]
impl Secrets for CallbackSecrets {
    async fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        match self.callback.get(key.to_string()) {
            Ok(Some(bytes)) => Ok(Some(Secret::new(bytes))),
            Ok(None) => Ok(None),
            Err(err) => Err(map_callback_error(err)),
        }
    }

    async fn put(&self, key: &str, value: Secret) -> Result<(), SecretError> {
        // 仅在 FFI 边界把 Secret 暴露成字节传给壳；适配器本身不记录 value。
        self.callback
            .put(key.to_string(), value.expose().to_vec())
            .map_err(map_callback_error)
    }

    async fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.callback
            .delete(key.to_string())
            .map_err(map_callback_error)
    }
}

/// 壳侧 [`WxlikeError`] → 核心 [`SecretError`] 的最小映射。
fn map_callback_error(err: WxlikeError) -> SecretError {
    match err {
        WxlikeError::Permission { .. } => SecretError::Denied,
        other => SecretError::Unavailable(other.to_string()),
    }
}

#[cfg(test)]
mod callback_adapter_tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// 内存 mock：模拟 Android Keystore / iOS Keychain 回调，可注入失败。
    #[derive(Default)]
    struct MockSecretsCallback {
        store: Mutex<HashMap<String, Vec<u8>>>,
        deny_get: bool,
        fail_put: bool,
        fail_delete: bool,
    }

    impl MockSecretsCallback {
        fn deny_get(mut self) -> Self {
            self.deny_get = true;
            self
        }
        fn fail_put(mut self) -> Self {
            self.fail_put = true;
            self
        }
        fn fail_delete(mut self) -> Self {
            self.fail_delete = true;
            self
        }
    }

    impl SecretsCallback for MockSecretsCallback {
        fn get(&self, key: String) -> Result<Option<Vec<u8>>, WxlikeError> {
            if self.deny_get {
                return Err(WxlikeError::permission("keystore locked"));
            }
            Ok(self
                .store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&key)
                .cloned())
        }

        fn put(&self, key: String, value: Vec<u8>) -> Result<(), WxlikeError> {
            if self.fail_put {
                return Err(WxlikeError::unexpected("put failed"));
            }
            self.store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, value);
            Ok(())
        }

        fn delete(&self, key: String) -> Result<(), WxlikeError> {
            if self.fail_delete {
                return Err(WxlikeError::unexpected("delete failed"));
            }
            self.store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
            Ok(())
        }
    }

    fn adapter(mock: MockSecretsCallback) -> CallbackSecrets {
        CallbackSecrets::new(Box::new(mock))
    }

    #[tokio::test]
    async fn get_missing_returns_none_not_error() {
        let secrets = adapter(MockSecretsCallback::default());
        assert!(secrets.get("absent").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn put_get_delete_roundtrip() {
        let secrets = adapter(MockSecretsCallback::default());
        secrets
            .put("cache-key", Secret::from_text("v"))
            .await
            .unwrap();
        let got = secrets.get("cache-key").await.unwrap().expect("present");
        assert_eq!(got.expose(), b"v");
        secrets.delete("cache-key").await.unwrap();
        assert!(secrets.get("cache-key").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn permission_error_maps_to_denied() {
        let secrets = adapter(MockSecretsCallback::default().deny_get());
        let err = secrets.get("k").await.unwrap_err();
        assert_eq!(err, SecretError::Denied);
    }

    #[tokio::test]
    async fn put_unexpected_error_maps_to_unavailable() {
        let secrets = adapter(MockSecretsCallback::default().fail_put());
        let err = secrets.put("k", Secret::from_text("v")).await.unwrap_err();
        assert!(matches!(err, SecretError::Unavailable(_)), "{err:?}");
    }

    #[tokio::test]
    async fn delete_error_propagates_as_unavailable() {
        let secrets = adapter(MockSecretsCallback::default().fail_delete());
        let err = secrets.delete("k").await.unwrap_err();
        assert!(matches!(err, SecretError::Unavailable(_)), "{err:?}");
    }

    #[tokio::test]
    async fn secret_debug_does_not_leak_value() {
        let secrets = adapter(MockSecretsCallback::default());
        secrets
            .put("k", Secret::from_text("top-secret-value"))
            .await
            .unwrap();
        let secret = secrets.get("k").await.unwrap().expect("present");
        let shown = format!("{secret:?}");
        assert!(!shown.contains("top-secret-value"), "{shown}");
    }
}
