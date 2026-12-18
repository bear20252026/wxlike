package com.wxlike.mobile.ui.v2

import kotlinx.coroutines.CancellationException

/**
 * 与标准库 [runCatching] 相同的结果包装，但**协程取消异常 [CancellationException] 必须重新抛出**，
 * 不能被 `Result` 吞掉（issue #637 P1-6）。
 *
 * 背景：`runCatching` 捕获 `Throwable`（含 [CancellationException]）。在 `viewModelScope.launch`
 * 里用它包裹 suspend 网关调用时，页面退出/作用域取消会被当成普通失败落进 `onFailure`，
 * 破坏结构化并发（协程本应立即停止，却继续写 UI 状态）。本工具在返回 `Result` 前把取消异常
 * 原样抛出，其余异常仍按 `Result.failure` 处理。
 *
 * 仅用于包裹 suspend 调用；纯同步 JSON 解析等不涉及协程取消的场景仍可直接用 `runCatching`。
 */
inline fun <T> runCatchingCancellable(block: () -> T): Result<T> {
    val result = runCatching(block)
    result.exceptionOrNull()?.let { error ->
        if (error is CancellationException) throw error
    }
    return result
}
