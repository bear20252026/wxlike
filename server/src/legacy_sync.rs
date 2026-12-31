//! 同步域端口 → 异步平台门面的受控桥接。
//!
//! 仅用于尚未迁成 async 的旧同步 feature crate（content / media / favorites /
//! commerce 的同步端口）；这些端口在 sync trait 签名下必须拿到平台关系事实。
//! 调用点均在既有 `spawn_blocking` / 同步域边界内；新代码禁止使用。

use std::future::Future;

/// 在同步上下文里驱动一个平台异步门面 future。
pub(crate) fn block_on_platform<F, T>(fut: F) -> T
where
    F: Future<Output = T> + Send,
    T: Send,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
            return tokio::task::block_in_place(|| handle.block_on(fut));
        }
        return std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap_or_else(|err| panic!("legacy sync bridge runtime: {err}"));
                    rt.block_on(fut)
                })
                .join()
                .unwrap_or_else(|_| panic!("legacy sync bridge thread panicked"))
        });
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|err| panic!("legacy sync bridge runtime: {err}"));
    rt.block_on(fut)
}
