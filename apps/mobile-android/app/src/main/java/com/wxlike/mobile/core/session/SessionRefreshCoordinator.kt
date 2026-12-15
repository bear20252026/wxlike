package com.wxlike.mobile.core.session

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * access token 过期（HTTP 401 / 错误码 EXPIRED）后的**静默续期编排**（纯 JVM，可单测）。
 *
 * 闭环：
 *  1. 并发多个 401 只允许**一次** refresh 网络调用（single-flight）：其余调用等待同一个
 *     [CompletableDeferred] 结果，绝不能并发打出多个 refresh——服务端 refresh 一次性消费、
 *     重放会吊销整条链，并发重复消费会把合法 refresh 打成重放吊销；
 *  2. 用本地 [SessionTokenHolder]（或加密存储兜底）里的 refresh_token 调 [SessionRefreshGateway]；
 *  3. 成功：新 access 回灌内存 [SessionTokenHolder] 与核心注入器 [SessionTokenInjector]，
 *     新 refresh **整体覆盖**加密密文（旧值不残留），返回 [SessionRefreshOutcome.Refreshed]；
 *  4. 失败分两类（[SessionRefreshResponse.Failure.invalid]）：
 *     - 服务端明确拒绝（401 REFRESH_INVALID / 一次性 refresh 重放吊销 / 缺 refresh）：
 *       **这才**降级为未登录——清会话密文 + 清内存 + 清核心 token，返回 [SessionRefreshOutcome.Failed]；
 *     - 网络/5xx 等瞬时失败（invalid=false）：**不清密文、不踢登录**，返回
 *       [SessionRefreshOutcome.Unavailable]（凭证保留，等网络恢复后可再次续期）；
 *     **绝不**因为收到 401 就直接登出（401 只是触发续期，续期成功时不清任何东西）。
 *
 * 安全：本类不打印 refresh_token；[SessionRefreshGateway] 实现也不得把它写进日志。
 *
 * 配置边界：降级只清会话三件套（密文/内存/核心 token），**不持有也不清理** ServerConfig
 * （baseUrl/deviceId 等用户配置），避免把「登录态失效」扩大成「用户配置被删」。
 */
class SessionRefreshCoordinator(
    private val store: SessionStore,
    private val holder: SessionTokenHolder,
    private val injector: SessionTokenInjector,
    private val gateway: SessionRefreshGateway,
    private val clock: () -> Long = { System.currentTimeMillis() },
) {

    private val flightLock = Mutex()

    /** 当前在飞的刷新；null 表示没有进行中的刷新（完成后清空，允许下一轮 401 重新发起）。 */
    @Volatile
    private var inFlight: CompletableDeferred<SessionRefreshOutcome>? = null

    /**
     * 401/EXPIRED 后调用；并发调用复用同一次刷新结果。
     * 同一轮并发突发内 [gateway] 只被调用一次；刷新结束后下一轮 401 可再次发起。
     */
    suspend fun refreshAfterUnauthorized(): SessionRefreshOutcome {
        val flight = flightLock.withLock {
            val existing = inFlight
            if (existing != null && existing.isActive) {
                Flight(existing, leader = false)
            } else {
                CompletableDeferred<SessionRefreshOutcome>()
                    .also { inFlight = it }
                    .let { Flight(it, leader = true) }
            }
        }

        if (!flight.leader) {
            // 等待者：复用领导者的同一份结果，不发起第二次网络调用。
            return flight.deferred.await()
        }

        val outcome = try {
            doRefresh()
        } catch (t: Throwable) {
            // 编排自身异常（理论上 gateway 已收敛，这里兜底）也按失败降级，不穿透到 UI。
            SessionRefreshOutcome.Failed("静默续期异常：${t.message ?: t.javaClass.simpleName}")
        }
        flight.deferred.complete(outcome)
        flightLock.withLock {
            if (inFlight === flight.deferred) inFlight = null
        }
        return outcome
    }

    private suspend fun doRefresh(): SessionRefreshOutcome {
        val current = holder.get() ?: loadCredentialFromStore()
        val refreshToken = current?.refreshToken?.takeIf { it.isNotBlank() }
            ?: return degrade("本地缺少 refresh_token，无法静默续期，请重新登录")

        return when (val response = gateway.refresh(refreshToken)) {
            is SessionRefreshResponse.Success -> persistRotated(current, response)
            is SessionRefreshResponse.Failure -> if (response.invalid) {
                // 服务端明确拒绝（refresh 过期/已消费/重放吊销）：一次性钥匙已失效，
                // 必须清密文降级未登录，否则会反复用同一把废钥匙撞 401。
                degrade(response.reason)
            } else {
                // 网络/5xx 等瞬时失败：钥匙本身仍有效，绝不清密文、绝不踢回登录页；
                // 保留内存/密文，返回可重试的临时不可用，等网络恢复后再次续期。
                SessionRefreshOutcome.Unavailable(response.reason)
            }
        }
    }

    /** 内存副本缺失（如进程刚恢复）时从加密存储读回当前凭证；存储损坏/空则返回 null。 */
    private fun loadCredentialFromStore(): SessionCredential? =
        when (val result = store.load()) {
            is SessionRestoreResult.Restored -> result.credential
            else -> null
        }

    /** 轮换成功：覆盖落盘 + 回灌内存/核心；落盘失败不假装持久化，但本次 access 仍回灌。 */
    private fun persistRotated(
        current: SessionCredential,
        response: SessionRefreshResponse.Success,
    ): SessionRefreshOutcome {
        val updated = current.withRefreshedTokens(
            newAccessToken = response.accessToken,
            newRefreshToken = response.refreshToken,
            nowMs = clock(),
            newExpiresAtMs = response.expiresAtMs,
        )
        return when (val save = store.save(updated)) {
            is SessionSaveResult.Saved -> {
                holder.set(updated)
                runCatching { injector.injectToken(response.accessToken) }
                SessionRefreshOutcome.Refreshed(updated)
            }

            is SessionSaveResult.Failed -> {
                // 网络轮换已成功，但加密落盘失败：本次会话内存/核心先回灌新 access，
                // 旧密文保留（旧 refresh 仍可在下次重试），如实返回失败原因，不谎称已持久化。
                holder.set(updated)
                runCatching { injector.injectToken(response.accessToken) }
                SessionRefreshOutcome.Failed("新登录态加密落盘失败：${save.reason}")
            }
        }
    }

    /**
     * 刷新失败的唯一降级收口：清会话密文 + 内存副本 + 核心 token。
     * 不触碰任何用户配置存储；返回带原因的失败结果供 UI 如实展示。
     */
    private fun degrade(reason: String): SessionRefreshOutcome {
        store.clear()
        holder.clear()
        runCatching { injector.clearToken() }
        return SessionRefreshOutcome.Failed(reason)
    }

    private data class Flight(
        val deferred: CompletableDeferred<SessionRefreshOutcome>,
        val leader: Boolean,
    )
}

/**
 * 静默续期对外结果。
 *  - [Refreshed]：续期成功，新凭证已落盘/回灌；
 *  - [Unavailable]：网络/5xx 等瞬时失败，**凭证与密文均保留**，调用方不得踢登录，
 *    应如实提示「临时不可用」并允许稍后重试；
 *  - [Failed]：服务端明确拒绝/缺 refresh/本地落盘失败，[reason] 必须可展示；
 *    其中服务端拒绝与缺 refresh 已完成降级（清密文/内存/核心 token）。
 */
sealed interface SessionRefreshOutcome {
    data class Refreshed(val credential: SessionCredential) : SessionRefreshOutcome
    data class Unavailable(val reason: String) : SessionRefreshOutcome
    data class Failed(val reason: String) : SessionRefreshOutcome
}
