package com.wxlike.mobile.core.session

/**
 * 登录后本地持久化结果。
 *
 * 凭证落盘由 Rust `Secrets` seam 状态机驱动（登录/续期成功自动覆盖写入，登出/被拒
 * 自动删除）；壳侧只读取 Rust 记录的持久化错误并如实展示，不再自己写加密存储。
 */
sealed interface SessionSaveResult {
    data object Saved : SessionSaveResult
    data class Failed(val reason: String) : SessionSaveResult
}
