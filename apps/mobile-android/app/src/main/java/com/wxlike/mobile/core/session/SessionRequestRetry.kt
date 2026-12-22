package com.wxlike.mobile.core.session

import com.wxlike.mobile.core.CoreFailure

/**
 * 运行期 401 → 静默续期 → **重试原请求一次** 的纯编排（不依赖 Android/native，JVM 可单测）。
 *
 * 触发线（修复「第 30 天 access 过期后所有请求 401、既不刷新也不降级、UI 卡死」）：
 *  1. 数据层请求抛出 [CoreFailure.Unauthorized]（WxlikeCore 已把 FFI 401 映射为此类型）；
 *  2. 调 [refresh]（生产接 [SessionRefreshTrigger] → AppContainer → FFI `refresh_session()`
 *     的单飞/轮换状态机），并发多个 401 复用同一次刷新，绝不并发打出多个一次性 refresh；
 *  3. [SessionRefreshOutcome.Refreshed] / [SessionRefreshOutcome.RefreshedUnpersisted]：
 *     用新 access **重试原请求恰好一次**；第二次仍失败则直接上抛，不做无限重试；
 *  3b. [SessionRefreshOutcome.RefreshedInjectionFailed]（轮换成功但核心注入失败）：核心未拿到
 *     token，重试原请求仍会 401，按临时不可用抛 [SessionRefreshUnavailableException]，不踢登录；
 *  4. [SessionRefreshOutcome.Unavailable]（网络/5xx 瞬时失败）：**不把 401 当登出**，
 *     凭证由协调器保留，抛 [SessionRefreshUnavailableException] 让 UI 如实提示「临时不可用」，
 *     网络恢复后可再次触发续期；
 *  5. [SessionRefreshOutcome.Failed]（服务端明确拒绝/缺 refresh）：协调器已清密文降级，
 *     这里把原始 401 异常原样上抛，由容器状态机切到登录页。
 *
 * 注意：本类只负责「捕获 + 续期 + 一次重试」，单飞/轮换与清密文规则分别在 Rust
 * `client-core::refresh_kernel` 与 AppContainer 的 FFI 适配中，避免两套并发/降级逻辑漂移。
 */
class SessionRequestRetry(
    private val refresh: suspend () -> SessionRefreshOutcome,
    private val isUnauthorized: (Throwable) -> Boolean = { it is CoreFailure.Unauthorized },
) {
    /** 执行 [block]；仅在首次抛出 Unauthorized 且续期成功时重试一次。 */
    suspend fun <T> execute(block: suspend () -> T): T {
        return try {
            block()
        } catch (e: Throwable) {
            if (!isUnauthorized(e)) throw e
            when (val outcome = refresh()) {
                // 两种"已续期"都重试：Unpersisted 的落盘失败只影响下次冷启动，
                // 本次内存与核心已经是新令牌。
                is SessionRefreshOutcome.Refreshed,
                is SessionRefreshOutcome.RefreshedUnpersisted,
                -> block()
                is SessionRefreshOutcome.RefreshedInjectionFailed ->
                    // 服务端已轮换但核心未拿到新 token：重试原请求仍会 401，按临时不可用抛出，
                    // 不踢登录；UI/数据层提示后可由下一次 401 或冷启动重试再次续期。
                    throw SessionRefreshUnavailableException(outcome.reason, e)
                is SessionRefreshOutcome.Unavailable ->
                    throw SessionRefreshUnavailableException(outcome.reason, e)
                is SessionRefreshOutcome.Failed -> throw e
            }
        }
    }
}

/**
 * 续期因网络/5xx 瞬时失败而无法重试原请求：**凭证保留、未登出**，UI 应提示临时不可用并允许重试。
 * 与「服务端拒绝 → 已清密文 → 回登录页」严格区分。
 */
class SessionRefreshUnavailableException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)

/**
 * 数据层 → 容器的续期触发端口（依赖倒置，避免 data 层直接 import di.AppContainer）。
 * 生产由 [com.wxlike.mobile.di.AppContainer] 实现，经
 * [com.wxlike.mobile.data.session.SessionExecutor] 在 [CoreRepository] 构造时直接注入
 * （issue #528 C2：删除构造后回填的 `@Volatile var sessionRefreshTrigger`）。
 */
interface SessionRefreshTrigger {
    /** 运行期 401 后调用；实现内部必须复用 FFI `refresh_session()` 的单飞/轮换状态机。 */
    suspend fun refreshSessionAfterUnauthorized(): SessionRefreshOutcome
}
