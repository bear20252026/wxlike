package com.wxlike.mobile.core

import uniffi.wxlike_ffi.WxlikeException

/**
 * 把 Rust 侧 [WxlikeException] 与 result/error 帧统一映射成 UI 可展示的失败。
 *
 * 硬约束：**不吞成成功**。任何失败都必须落到某个具体子类，UI 据此决定
 * 重试 / 重新登录 / 展示"核心未导出"缺口，而不是塞一条假成功。
 */
sealed class CoreFailure(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause) {

    /** 401 / token 过期：需要重新登录，不应自动重试。 */
    class Unauthorized(detail: String) : CoreFailure(detail)

    /** 网络/传输层不可达：可重试，core outbox 会自行退避。 */
    class Offline(detail: String, val retryable: Boolean = true) : CoreFailure(detail)

    /** 403 / 本地 Policy 拒绝。 */
    class Permission(detail: String) : CoreFailure(detail)

    /** 409 / 状态冲突（如 QR_ALREADY_CONSUMED、分片 offset 错位）。 */
    class Conflict(detail: String) : CoreFailure(detail)

    /**
     * 资金域服务端错误（commerce actions）。[code] 是归一化稳定码：
     * INSUFFICIENT_FUNDS / NOT_PAYEE / INVALID_AMOUNT / DUPLICATE / NOT_FOUND /
     * NOT_CONFIGURED / EXPIRED / MEMBERSHIP_UNAVAILABLE / UNAUTHORIZED / ...
     * UI 必须按 code 分支展示真实失败态，不得兜底假装成功。
     */
    class Commerce(val code: String, detail: String) : CoreFailure(detail)

    /** 该能力在当前 CoreHandle FFI 面没有导出：明确缺口，不是服务端 5xx。 */
    class NotImplemented(val missingExport: String, detail: String) :
        CoreFailure("$missingExport：$detail")

    /** 请求/配置非法（调用方 bug）。 */
    class Invalid(detail: String) : CoreFailure(detail)

    /** 句柄已 dispose（生命周期 bug）。 */
    class Disposed(detail: String) : CoreFailure(detail)

    /** 等待结果帧超时。 */
    class Timeout(val requestId: String) : CoreFailure("等待 core 结果超时：$requestId")

    /** 其余未分类失败（5xx、解码失败、本地库错误）。 */
    class Unexpected(detail: String) : CoreFailure(detail)

    /**
     * 稳定错误码（供 UI 错误态展示真实 code 与埋点，不依赖易变的 message 文案）。
     * 资金域直接复用服务端归一化 [Commerce.code]。
     */
    fun stableCode(): String = when (this) {
        is Unauthorized -> "UNAUTHORIZED"
        is Offline -> "OFFLINE"
        is Permission -> "PERMISSION_DENIED"
        is Conflict -> "CONFLICT"
        is Commerce -> code
        is NotImplemented -> "NOT_IMPLEMENTED"
        is Invalid -> "INVALID_REQUEST"
        is Disposed -> "CORE_DISPOSED"
        is Timeout -> "TIMEOUT"
        is Unexpected -> "UNEXPECTED"
    }

    /** 是否可重试：网络/超时类默认可重试，鉴权/权限/冲突/未实现类不自动重试。 */
    fun isRetriable(): Boolean = when (this) {
        is Offline -> retryable
        is Timeout -> true
        else -> false
    }

    companion object {
        /** 映射 CoreHandle 直接抛出的 UniFFI 异常（open/dispatch/subscribe）。 */
        fun from(ex: WxlikeException): CoreFailure = when (ex) {
            is WxlikeException.Network -> Offline(ex.detail)
            is WxlikeException.Unauthorized -> Unauthorized(ex.detail)
            is WxlikeException.Permission -> Permission(ex.detail)
            is WxlikeException.Invalid -> Invalid(ex.detail)
            is WxlikeException.Disposed -> Disposed(ex.detail)
            is WxlikeException.NotImplemented -> NotImplemented("CoreHandle", ex.detail)
            is WxlikeException.Unexpected -> Unexpected(ex.detail)
            is WxlikeException.Commerce -> Commerce(ex.code, ex.detail)
        }

        /**
         * 映射 error 帧里的规范 DomainError。
         * 帧形状：`{"kind":"error","request_id":"...","error":{"code":"...","message":"..."},"retryable":bool}`
         */
        fun fromErrorFrame(code: String, message: String, retryable: Boolean): CoreFailure {
            val c = code.lowercase()
            return when {
                c.contains("unauthorized") || c.contains("authentication") ->
                    Unauthorized(message)
                c.contains("forbidden") || c.contains("permission") || c.contains("denied") ->
                    Permission(message)
                c.contains("conflict") || c.contains("already") || c.contains("consumed") ||
                    c.contains("offset") ->
                    Conflict(message)
                c.contains("not_implemented") || c.contains("unimplemented") ->
                    NotImplemented("CoreHandle.dispatch($code)", message)
                c.contains("invalid") || c.contains("missing") || c.contains("bad_request") ||
                    c == "validation" ->
                    Invalid(message)
                c.contains("unavailable") || c.contains("network") || c.contains("timeout") ||
                    c.contains("connection") || c.contains("transport") || retryable ->
                    Offline(message, retryable)
                else -> Unexpected("[$code] $message")
            }
        }
    }
}
