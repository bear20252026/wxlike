//! 通用小工具（异步阻塞辅助、ID 编解码）。
//!
//! G00-02 纯移动拆分：内容自 lib.rs 原样搬出，签名零改动；
//! 可见性经 lib.rs 的 pub(crate) 再导出 + `use super::*` 保持。

use super::*;

/// Runs `fut` to completion from sync command code. Commands execute on
/// tauri's blocking pool (no ambient runtime) so plain `block_on` is fine
/// there; tests call the same methods from inside a tokio runtime, where
/// `block_in_place` keeps the worker alive.
pub(crate) fn wait<F: std::future::Future>(fut: F) -> F::Output {
    if tokio::runtime::Handle::try_current().is_ok() {
        tokio::task::block_in_place(|| tauri::async_runtime::block_on(fut))
    } else {
        tauri::async_runtime::block_on(fut)
    }
}

pub(crate) fn hex_str(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// 32-char hex → 16-byte msg id (no panics on odd input).
pub(crate) fn decode_msg_id(s: &str) -> Option<MsgId> {
    let bytes = hex::decode(s).ok()?;
    <[u8; 16]>::try_from(bytes).ok()
}
