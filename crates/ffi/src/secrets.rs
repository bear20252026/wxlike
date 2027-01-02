//! 原生壳 OS 密钥存储回调 → `client-core::Secrets` 端口适配。
//!
//! Android Keystore / iOS Keychain 的持久化能力留在各自原生壳里，但会话凭证的
//! 读写时机、格式与状态机统一由 Rust 内核经 [`wxlike_client_core::ports::Secrets`]
//! 驱动：壳只实现同步的 [`SecretStore`] 回调（key → bytes），不再自己拼 token 三元组
//! 或决定何时覆盖/清理。回调返回字节由壳侧先做平台加密（AndroidKeyStore AES-GCM /
//! Keychain `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`）再落盘。

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use wxlike_client_core::ports::{Secret, SecretError, Secrets};

use crate::error::WxlikeError;

/// 原生壳的 OS 密钥存储回调：按 key 读写/删除已加密的字节。
///
/// 回调必须同步完成（Keystore/Keychain 本地调用，不联网）；`put`/`delete` 返回
/// `false` 表示存储不可用或写入失败。Rust 侧不会把密钥内容写日志/错误信息。
#[uniffi::export(callback_interface)]
pub trait SecretStore: Send + Sync {
    /// 读取；不存在返回 `None`。存储不可用时同样返回 `None`，由上层显式走未登录/
    /// 降级并可通过删除后重新登录恢复。
    fn get(&self, key: String) -> Option<Vec<u8>>;

    /// 覆盖写入。返回 `true` 表示已持久化（Android 壳必须 commit 落盘后再返回）。
    fn put(&self, key: String, value: Vec<u8>) -> bool;

    /// 幂等删除。返回 `true` 表示已删除（或本来不存在）。
    fn delete(&self, key: String) -> bool;
}

/// 把回调包装成 `client-core` 的异步 `Secrets` 端口。
pub(crate) struct CallbackSecrets {
    store: Arc<dyn SecretStore>,
}

impl CallbackSecrets {
    pub(crate) fn new(store: Arc<dyn SecretStore>) -> Self {
        Self { store }
    }
}

#[async_trait::async_trait]
impl Secrets for CallbackSecrets {
    async fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        Ok(self.store.get(key.to_string()).map(Secret::new))
    }

    async fn put(&self, key: &str, value: Secret) -> Result<(), SecretError> {
        if self.store.put(key.to_string(), value.expose().to_vec()) {
            Ok(())
        } else {
            Err(SecretError::Unavailable(
                "OS 密钥存储写入失败（Keystore/Keychain 不可用）".to_string(),
            ))
        }
    }

    async fn delete(&self, key: &str) -> Result<(), SecretError> {
        if self.store.delete(key.to_string()) {
            Ok(())
        } else {
            Err(SecretError::Unavailable(
                "OS 密钥存储删除失败（Keystore/Keychain 不可用）".to_string(),
            ))
        }
    }
}

/// 回调实现没有任何异步等待：同步完成 `poll` 收敛，不进入 Tokio runtime，
/// 因此在 Kotlin/Swift 的任意调用线程（包括已处于其它 executor 的线程）都安全。
pub(crate) fn run_ready<F, T>(future: F) -> Result<T, WxlikeError>
where
    F: Future<Output = Result<T, SecretError>>,
{
    let mut future: Pin<Box<F>> = Box::pin(future);
    let mut cx = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut cx) {
        Poll::Ready(result) => result.map_err(|err| WxlikeError::unexpected(err.to_string())),
        Poll::Pending => Err(WxlikeError::unexpected(
            "OS 密钥存储回调未同步完成（违反同步回调约定）",
        )),
    }
}
