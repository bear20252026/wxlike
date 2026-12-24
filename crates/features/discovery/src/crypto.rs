use std::collections::HashMap;
use std::sync::Mutex;

use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// HMAC-SHA256 签名器。密钥由服务端配置注入，不进入二维码 payload。
#[derive(Clone)]
pub struct Signer {
    key: Vec<u8>,
}

impl Signer {
    pub fn new(key: impl AsRef<[u8]>) -> Self {
        Self {
            key: key.as_ref().to_vec(),
        }
    }

    pub fn sign(&self, canonical: &str) -> String {
        let Ok(mut mac) = HmacSha256::new_from_slice(&self.key) else {
            // 密钥长度对 HMAC 不受限；fail-closed，调用方会把空签名当无效。
            return String::new();
        };
        mac.update(canonical.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    pub fn verify(&self, canonical: &str, signature_hex: &str) -> bool {
        let Ok(sig) = hex::decode(signature_hex) else {
            return false;
        };
        let Ok(mut mac) = HmacSha256::new_from_slice(&self.key) else {
            return false;
        };
        mac.update(canonical.as_bytes());
        mac.verify_slice(&sig).is_ok()
    }
}

/// 一次性 nonce 账本：签名只证明来源，重放由这里拦住。
///
/// 该端口保持**同步**：扫码器 [`crate::qr::QrScanner`] 在 `spawn_blocking` 内做
/// 图像解码与签名校验，nonce 消费是其中的同步临界区；Redis 实现用同步客户端
/// （`redis::Client::get_connection`）在阻塞线程内完成，不引入 block_on。
pub trait NonceStore: Send + Sync {
    /// 首次出现返回 `true`；已消费、已过期或非法 nonce 返回 `false`。
    fn consume(&self, nonce: &str, expires_at_ms: i64, now_ms: i64) -> bool;

    /// 清理过期 nonce（内存实现用；Redis 实现靠 TTL 自动过期，默认 no-op）。
    fn prune(&self, _now_ms: i64) {}
}

#[derive(Debug, Default)]
pub struct MemoryNonceStore {
    seen: Mutex<HashMap<String, i64>>,
}

const MAX_NONCE_LEN: usize = 64;

impl MemoryNonceStore {
    pub fn prune(&self, now_ms: i64) {
        if let Ok(mut seen) = self.seen.lock() {
            seen.retain(|_, expires_at| *expires_at > now_ms);
        }
    }
}

impl NonceStore for MemoryNonceStore {
    fn consume(&self, nonce: &str, expires_at_ms: i64, now_ms: i64) -> bool {
        if nonce.is_empty() || nonce.len() > MAX_NONCE_LEN || expires_at_ms <= now_ms {
            return false;
        }
        let Ok(mut seen) = self.seen.lock() else {
            return false;
        };
        if seen.contains_key(nonce) {
            return false;
        }
        seen.insert(nonce.to_owned(), expires_at_ms);
        true
    }

    // 必须 override：经 `Arc<dyn NonceStore>` 动态分派时，若不实现会落到 trait
    // 默认 no-op，导致 SQLite/内存 fallback 下过期 nonce 永不清理（回归）。
    fn prune(&self, now_ms: i64) {
        MemoryNonceStore::prune(self, now_ms);
    }
}

// 组合根把同一份账本同时交给扫码器与后台清理循环，这里只做透传，
// 不复制第二份 nonce 表（形状参照 clock.rs 对 Arc 的处理）。
impl<T: NonceStore + ?Sized> NonceStore for std::sync::Arc<T> {
    fn consume(&self, nonce: &str, expires_at_ms: i64, now_ms: i64) -> bool {
        (**self).consume(nonce, expires_at_ms, now_ms)
    }

    fn prune(&self, now_ms: i64) {
        (**self).prune(now_ms)
    }
}
