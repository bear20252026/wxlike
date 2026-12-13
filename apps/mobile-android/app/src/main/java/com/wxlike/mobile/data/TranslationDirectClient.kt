package com.wxlike.mobile.data

import uniffi.wxlike_ffi.FfiConsentStatus
import uniffi.wxlike_ffi.FfiTranslationClient
import uniffi.wxlike_ffi.FfiTranslationException
import uniffi.wxlike_ffi.FfiTranslationResult
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * 客户端直连翻译的 Kotlin 薄封装（第二轮：Android 进程内 FFI → Rust 直连腾讯混元）。
 *
 * 架构口径：
 * - **Kotlin 不拼 HTTP、不接触匿名 token**：所有网络与 token 缓存都在 Rust
 *   `wxlike-translation::DirectTranslationClient`（默认 `local_direct`）内完成。
 * - UniFFI 导出的是**同步阻塞**方法（FFI 层无 tokio runtime），因此这里统一
 *   `withContext(Dispatchers.IO)`，禁止在主线程调用，避免阻塞 UI。
 * - 错误统一映射为 [TranslationDirectException]，`code` 为稳定机器码
 *   （如 `TRANSLATION_NO_NETWORK` / `TRANSLATION_UPSTREAM_RATE_LIMITED`），
 *   `message` 为 Rust 给出的静态中文文案；不含原文/token。
 *
 * 绑定由 `crates/ffi/generated/kotlin` 统一生成；FFI 错误类型为
 * `FfiTranslationException.Translation(code, detail)`（detail 避开 Throwable.message 冲突）。
 */
class TranslationDirectException(
    val code: String,
    override val message: String,
) : Exception(message)

/** 翻译结果（与 Rust `FfiTranslationResult` 对应，UI 只依赖此 Kotlin 模型）。 */
data class TranslationResult(
    val text: String,
    val sourceLanguage: String,
    val targetLanguage: String,
    val confidence: Float,
    val provider: String,
    val mode: String,
)

/** 本地 consent 状态。 */
data class TranslationConsent(
    val granted: Boolean,
    val expiresAtMs: Long,
)

class TranslationDirectClient private constructor(private val ffi: FfiTranslationClient) {

    companion object {
        /**
         * 创建客户端。
         * @param mode `local_direct`（默认）/ `server_proxy` / `off`；未知值 Rust 回退默认。
         * @param serverUrl 仅 `server_proxy` 模式需要的我方服务端基址；直连传 null。
         */
        fun create(mode: String = "local_direct", serverUrl: String? = null): TranslationDirectClient {
            return TranslationDirectClient(FfiTranslationClient(mode, serverUrl))
        }
    }

    /** 统一在 IO 线程执行同步 FFI，并把 UniFFI 错误映射为可区分异常。 */
    private suspend fun <T> run(block: () -> T): T = withContext(Dispatchers.IO) {
        try {
            block()
        } catch (e: FfiTranslationException) {
            // UniFFI 错误枚举当前只有 Translation { code, detail } 一个变体；
            // 字段名用 detail 以避开 Kotlin Throwable.message 冲突（见生成绑定 KDoc）。
            val code: String
            val msg: String
            when (e) {
                is FfiTranslationException.Translation -> {
                    code = e.code
                    msg = e.detail
                }
            }
            throw TranslationDirectException(code, msg)
        }
    }

    /** 翻译；[source] 为 null 表示自动检测源语言，[target] 如 `zh` / `en` / `zh-TR`。 */
    suspend fun translate(text: String, source: String?, target: String): TranslationResult =
        run {
            val r: FfiTranslationResult = ffi.translate(text, source, target)
            TranslationResult(
                text = r.text,
                sourceLanguage = r.sourceLanguage,
                targetLanguage = r.targetLanguage,
                confidence = r.confidence,
                provider = r.provider,
                mode = r.mode,
            )
        }

    /** 授予本地 consent；返回到期时间戳（毫秒）。默认 10 分钟。 */
    suspend fun grantConsent(ttlMs: Long? = 10 * 60 * 1000L): Long = run {
        ffi.grantConsent(ttlMs)
    }

    /** 撤回 consent（译文从不持久化，无需额外清理）。 */
    suspend fun revokeConsent(): Unit = run { ffi.revokeConsent() }

    /** 查询 consent 状态（不联网）。 */
    suspend fun consentStatus(): TranslationConsent = run {
        val s: FfiConsentStatus = ffi.consentStatus()
        TranslationConsent(granted = s.granted, expiresAtMs = s.expiresAtMs)
    }

    /** 切换模式；未知模式抛 TRANSLATION_INVALID_ARGUMENT。 */
    suspend fun setMode(mode: String): Unit = run { ffi.setMode(mode) }

    suspend fun mode(): String = run { ffi.mode() }

    /** 配置 `server_proxy` 模式的我方服务器地址。 */
    suspend fun setServerUrl(url: String): Unit = run { ffi.setServerUrl(url) }

    /** 协作式取消（阶段边界生效；进行中的阻塞 HTTP 由 60s 超时兜底）。 */
    suspend fun cancel(): Unit = run { ffi.cancel() }
}
