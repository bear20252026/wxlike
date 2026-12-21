//! 进程级唯一共享 Tokio 运行时（issue #685：消灭 CoreHandle / WxlikeClient 双 runtime）。
//!
//! 历史上同一进程里并存三套 executor：`CoreHandle` 自建 multi-thread runtime、
//! `core_handle/worker.rs` 自建 current_thread runtime、`RealtimeSession` 又自建
//! 单 worker runtime——线程与任务互不共享，且每个对象 Drop 都可能关掉自己的
//! runtime。本模块用 [`OnceLock`] 持有进程级唯一的 multi-thread runtime：
//!
//! * [`handle`] 给需要 `tokio::spawn` / `Handle::enter` 的后台任务使用（实时长连接）；
//! * [`block_on`] 给同步 FFI 方法在壳调用线程上阻塞驱动异步核心（`open` / `outbox_*`）；
//! * runtime 随进程存活，**不随 `CoreHandle` / `WxlikeClient` / `RealtimeSession`
//!   释放而关闭**；对象 Drop 只停止自己的任务（如 `RealtimeHandle::stop` abort）。
//!
//! worker 线程统一命名 `wxlike-ffi-tokio`；worker 数按 CPU 并行度选择并夹在
//! 2..=4（移动端保守取值：旧 CoreHandle 固定 2、实时会话固定 1，合并后取并集量级，
//! 避免在小核设备上过度开线程）。

use std::future::Future;
use std::sync::OnceLock;

use tokio::runtime::{Handle, Runtime};

use crate::error::WxlikeError;

/// 进程级唯一共享 runtime；`OnceLock` 保证惰性初始化且全进程只建一次。
static SHARED_RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// 进程级共享 runtime 的句柄（克隆廉价，指向同一个 executor）。
pub(crate) fn handle() -> Result<Handle, WxlikeError> {
    Ok(shared_runtime()?.handle().clone())
}

/// 在共享 runtime 上阻塞执行一个 future（同步 FFI 方法在壳调用线程上使用）。
///
/// 仅在共享 runtime 首次初始化失败时返回 [`WxlikeError`]；future 自身的输出
/// 原样返回，由调用方按既有错误转换处理（与旧 `Runtime::block_on` 行为一致）。
pub(crate) fn block_on<F: Future>(future: F) -> Result<F::Output, WxlikeError> {
    Ok(shared_runtime()?.block_on(future))
}

/// 取进程级唯一 runtime；首次调用时惰性构建，并发首调竞争时只保留先放入的实例。
fn shared_runtime() -> Result<&'static Runtime, WxlikeError> {
    if let Some(runtime) = SHARED_RUNTIME.get() {
        return Ok(runtime);
    }
    let runtime = build_runtime()?;
    // 并发首调竞争：`set` 失败说明别的线程已先放入；返回已存在的实例，
    // 刚构建的 `runtime` 从未被使用，随 drop 关闭即可（不泄漏 worker 线程）。
    let _ = SHARED_RUNTIME.set(runtime);
    match SHARED_RUNTIME.get() {
        Some(runtime) => Ok(runtime),
        None => Err(WxlikeError::unexpected(
            "共享 tokio 运行时初始化后缺失（不应发生）".to_string(),
        )),
    }
}

/// 构建共享 multi-thread runtime；失败转成 FFI 错误（不 panic、不 unwrap）。
fn build_runtime() -> Result<Runtime, WxlikeError> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(shared_worker_threads())
        .thread_name("wxlike-ffi-tokio")
        .enable_all()
        .build()
        .map_err(|err| WxlikeError::unexpected(format!("共享 tokio 运行时创建失败：{err}")))
}

/// worker 数：CPU 并行度夹在 2..=4；探测失败回退 2（与旧 CoreHandle 下限一致）。
fn shared_worker_threads() -> usize {
    match std::thread::available_parallelism() {
        Ok(parallelism) => parallelism.get().clamp(2, 4),
        Err(_) => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_returns_same_process_wide_runtime() {
        let first = handle().expect("共享 runtime 句柄");
        let second = handle().expect("共享 runtime 句柄");
        assert_eq!(
            first.id(),
            second.id(),
            "两次 handle() 必须指向同一 runtime"
        );
    }

    #[test]
    fn spawned_task_completes_on_shared_runtime() {
        let runtime_handle = handle().expect("共享 runtime 句柄");
        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime_handle.spawn(async move {
            let _ = tx.send(42u32);
        });
        let value = runtime_handle
            .block_on(async { rx.await.expect("spawned task 必须回传结果") })
            .expect("block_on 不应失败");
        assert_eq!(value, 42);
    }

    #[test]
    fn block_on_drives_future_on_shared_runtime() {
        let value = block_on(async { 1 + 1 }).expect("block_on 应成功");
        assert_eq!(value, 2);
    }
}
