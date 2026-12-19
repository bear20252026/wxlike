//! FFI 导出方法的 panic 边界（issue #637 残留 1）。
//!
//! UniFFI 导出方法一旦让 panic 穿过 FFI 边界就是未定义行为（移动端会直接杀进程）。
//! 所有 `WxlikeClient` 导出方法（含 `#[uniffi::constructor]` 构造器）统一经本模块
//! helper 兜底：
//!
//! * 返回 `Result<T, WxlikeError>` 的方法：panic 转成可序列化的
//!   [`WxlikeError::Unexpected`]，不跨 FFI 展开；
//! * 无 `Result` 的方法（`SessionInfo` / `Option<String>` / `()` / `RealtimeInfo`
//!   等）：panic 时返回调用方给定的安全默认/降级值；
//! * 错误类型不是 `WxlikeError` 的导出对象（`FfiTranslationClient`）用泛型
//!   [`catch_unwind_result`] 配自己的错误映射；自由函数用 [`catch_or`] 降级。
//!
//! 与 `core_handle::guard` 同一套口径：`AssertUnwindSafe` 包裹闭包，panic payload
//! 优先取 `&str` / `String`，其余给通用文案。

use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::error::WxlikeError;

/// 把 panic payload 转成可读字符串。
pub(crate) fn panic_message(panic: Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "未知 panic".to_string())
}

/// `Result<T, WxlikeError>` 导出方法的 panic 边界。
///
/// 闭包内部的 `?` / 提前 `return Err(..)` 语义不变；只有 panic 被拦成错误。
pub(crate) fn catch_result<T>(
    work: impl FnOnce() -> Result<T, WxlikeError>,
) -> Result<T, WxlikeError> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        Err(WxlikeError::unexpected(format!(
            "Rust panic：{}",
            panic_message(panic)
        )))
    })
}

/// 泛型错误版 panic 边界：供错误类型不是 [`WxlikeError`] 的导出对象使用。
///
/// `map_panic` 把 panic 文案映射成该对象的 FFI 错误类型（例如
/// `FfiTranslationError::Translation`），保证错误可序列化、不跨 FFI 展开。
pub(crate) fn catch_unwind_result<T, E>(
    work: impl FnOnce() -> Result<T, E>,
    map_panic: impl FnOnce(String) -> E,
) -> Result<T, E> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|panic| Err(map_panic(panic_message(panic))))
}

/// 无 `Result` 返回方法的降级边界：panic 时返回调用方给定的 `fallback`。
///
/// `fallback` 在调用前构造（例如 `SessionInfo` 的未登录默认值），本身不得 panic；
/// 正常路径原样返回闭包结果，不改变返回值。
pub(crate) fn catch_or<T>(work: impl FnOnce() -> T, fallback: T) -> T {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catch_result_turns_panic_into_serializable_error() {
        let result = catch_result(|| -> Result<u32, WxlikeError> {
            panic!("boom");
        });
        let err = result.expect_err("panic 必须被拦成 Err，而不是穿过测试线程");
        match err {
            WxlikeError::Unexpected { detail } => {
                assert!(detail.contains("boom"), "detail={detail}");
                assert!(detail.contains("Rust panic"), "detail={detail}");
            }
            other => panic!("应当是 Unexpected，得到 {other:?}"),
        }
    }

    #[test]
    fn catch_result_keeps_normal_ok_and_err_paths() {
        let ok = catch_result(|| -> Result<u32, WxlikeError> { Ok(42) });
        assert_eq!(ok.expect("正常 Ok 路径不变"), 42);

        let err = catch_result(|| -> Result<u32, WxlikeError> {
            Err(WxlikeError::invalid("参数坏了"))
        });
        assert!(matches!(err, Err(WxlikeError::Invalid { .. })));
    }

    #[test]
    fn catch_or_returns_fallback_on_panic_and_value_on_success() {
        let fallback = catch_or(|| -> Option<String> { panic!("x") }, None);
        assert_eq!(fallback, None);

        let value = catch_or(|| -> String { "ok".to_string() }, "default".to_string());
        assert_eq!(value, "ok");
    }

    #[test]
    fn catch_unwind_result_maps_panic_to_custom_error() {
        let result = catch_unwind_result(
            || -> Result<u32, String> { panic!("custom boom") },
            |detail| format!("mapped:{detail}"),
        );
        assert_eq!(result.expect_err("自定义错误映射"), "mapped:custom boom");
    }
}
