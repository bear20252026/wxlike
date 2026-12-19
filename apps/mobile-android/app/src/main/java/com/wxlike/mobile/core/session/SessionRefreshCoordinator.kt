package com.wxlike.mobile.core.session

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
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
 *  4. 失败分三类：
 *     - 服务端明确拒绝（401 REFRESH_INVALID / 一次性 refresh 重放吊销 / 缺 refresh）：
 *       **这才**降级为未登录——清会话密文 + 清内存 + 清核心 token，返回 [SessionRefreshOutcome.Failed]；
 *     - 请求已到服务端（2xx）但响应体没读全/没解析出来（[SessionRefreshResponse.Failure.rotated]）：
 *       旧票**已被消费**，既不能继续当有效凭据，也不能当作"什么都没发生"。在服务端宽限窗口内
 *       立即重试一次，服务端会补发后继；重试仍失败则收敛为 [SessionRefreshOutcome.Unavailable]；
 *     - 网络/5xx 等瞬时失败（invalid=false 且未轮换）：**不清密文、不踢登录**，返回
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
    /** 轮换已发生但响应没读全时的重试次数（服务端宽限窗口内，重试会拿到补发的后继）。 */
    private val rotatedRetry: Int = 1,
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

        // 领导者执行刷新。try/finally 保证：成功 / 普通失败 / 取消 / degrade() 自身抛异常，
        // 都会完成 deferred（并发等待者不卡死）并清掉在飞槽位（下一轮 401 可重新发起）。
        var outcome: SessionRefreshOutcome? = null
        try {
            outcome = doRefresh()
        } catch (cancel: CancellationException) {
            // 取消不是失败：领跑协程被取消（用户切页/退出当前界面）时，等待者必须收到
            // "稍后重试"，绝不能收到 Failed——那会把一次页面切换变成一次登出。
            // 这里绝不清凭据 / 不调 degrade()。
            flight.deferred.complete(
                SessionRefreshOutcome.Unavailable("静默续期被取消，可稍后重试"),
            )
            throw cancel
        } catch (t: Throwable) {
            // 编排自身异常（理论上 gateway 已收敛，这里兜底）也按失败降级：必须走 degrade()
            // 清掉密文/内存/核心 token。若只返回 Failed 而不清凭据，上层据 Failed 切登录页，
            // 本地却残留旧 refresh/access，造成"已登出但凭据未清"的不一致（issue #637 P1-6）。
            outcome = try {
                degrade("静默续期异常：${t.message ?: t.javaClass.simpleName}")
            } catch (degradeFailure: Throwable) {
                // degrade() 自身再抛（如存储/Keystore 极端故障）时，若不完成 deferred，
                // 并发等待者会永久挂起。先用 Failed 完成等待者，再把原始降级异常向上传播。
                flight.deferred.complete(
                    SessionRefreshOutcome.Failed(
                        "静默续期异常且降级清理失败：${degradeFailure.message ?: degradeFailure.javaClass.simpleName}",
                    ),
                )
                throw degradeFailure
            }
        } finally {
            // 成功/普通失败路径：outcome 已由 doRefresh/degrade 给出；取消/degrade 异常路径
            // 已在 catch 中 complete，用 isCompleted 守卫避免重复完成。
            if (outcome != null && !flight.deferred.isCompleted) {
                flight.deferred.complete(outcome)
            }
            withContextClearing(flight)
        }
        return outcome!!
    }

    /**
     * 清在飞槽位。已取消的作用域里 `withLock` 会立刻抛 [CancellationException]，
     * 所以这里包一层 `runCatching`：取消路径下 deferred 已完成（isActive=false），
     * 下一轮自动新建，不会卡死。
     */
    private suspend fun withContextClearing(flight: Flight) {
        runCatching {
            flightLock.withLock {
                if (inFlight === flight.deferred) inFlight = null
            }
        }
    }

    private suspend fun doRefresh(): SessionRefreshOutcome {
        val current = holder.get() ?: loadCredentialFromStore()
        val refreshToken = current?.refreshToken?.takeIf { it.isNotBlank() }
            ?: return degrade("本地缺少 refresh_token，无法静默续期，请重新登录")

        return completeRefresh(current, refreshToken)
    }

    /**
     * 调网关；对"已轮换但响应丢失"的响应在宽限窗口内重试 [rotatedRetry] 次。
     *
     * 为什么必须重试：服务端一次性消费旧票，没读到响应时本地只剩这枚已死令牌；
     * 服务端为这种场景留了 120 秒宽限，重复到达会补发后继。重试就是去吃这个宽限。
     */
    private suspend fun completeRefresh(
        current: SessionCredential,
        refreshToken: String,
    ): SessionRefreshOutcome {
        var attempt = 0
        while (true) {
            when (val response = gateway.refresh(refreshToken)) {
                is SessionRefreshResponse.Success -> return persistRotated(current, response)
                is SessionRefreshResponse.Failure -> {
                    if (response.rotated && attempt < rotatedRetry) {
                        attempt += 1
                        delay(ROTATED_RETRY_DELAY_MS)
                        continue
                    }
                    if (response.invalid) {
                        // 服务端明确拒绝（refresh 过期/已消费/重放吊销）：一次性钥匙已失效，
                        // 必须清密文降级未登录，否则会反复用同一把废钥匙撞 401。
                        return degrade(response.reason)
                    }
                    // 网络/5xx 等瞬时失败：钥匙本身仍有效，绝不清密文、绝不踢回登录页；
                    // 保留内存/密文，返回可重试的临时不可用，等网络恢复后再次续期。
                    return SessionRefreshOutcome.Unavailable(response.reason)
                }
            }
        }
    }

    /** 内存副本缺失（如进程刚恢复）时从加密存储读回当前凭证；存储损坏/空则返回 null。 */
    private fun loadCredentialFromStore(): SessionCredential? =
        when (val result = store.load()) {
            is SessionRestoreResult.Restored -> result.credential
            else -> null
        }

    /**
     * 轮换成功：覆盖落盘 + 回灌内存/核心。
     *
     * 关键不变量：**轮换一旦成功，旧 refresh 就已经死了**。落盘失败时绝不能保留旧密文
     * 让下次冷启动拿它去撞服务端——那会命中重放检测、把整条链吊销（比让用户重登一次更糟）。
     * 因此这里：重试落盘一次 → 仍失败则清掉旧密文（宁可下次要求重登，也不留已死令牌），
     * 返回 [SessionRefreshOutcome.RefreshedUnpersisted]，当前进程内会话照常可用。
     */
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
        if (store.save(updated) is SessionSaveResult.Saved) {
            return refreshed(updated)
        }
        if (store.save(updated) is SessionSaveResult.Saved) {
            return refreshed(updated)
        }
        // 旧密文里是**已消费**的 refresh：留着只会在下次冷启动触发重放吊销。
        // clear() 本身异常（磁盘/Keystore 极端故障）不得穿透外层 catch(Throwable) 变成 Failed，
        // 再被上层误映射为 Rejected 踢登录——落盘失败分支的契约是「本次进程可用、不踢登录」，
        // clear 仅 best-effort 清理已死旧密文，失败安全忽略（下次冷启动 load 失败另有降级路径）。
        runCatching { store.clear() }
            .onFailure { /* 安全忽略：不影响本次内存会话与核心注入 */ }
        holder.set(updated)
        val inject = runCatching { injector.injectToken(updated.token) }
        return if (inject.isSuccess) {
            SessionRefreshOutcome.RefreshedUnpersisted(
                updated,
                "新登录态加密落盘失败，已清除旧密文：本次使用不受影响，重启后需要重新登录",
            )
        } else {
            // 注入失败不得静默返回 RefreshedUnpersisted（上层会映射 Restored 造成假恢复）：
            // 服务端轮换已完成、holder 已更新，按可重试的临时不可用处理，不踢登录、不宣告 Restored。
            SessionRefreshOutcome.RefreshedInjectionFailed(
                updated,
                "新登录态已刷新但注入业务核心失败，本次暂不可用，请重试",
            )
        }
    }

    /**
     * 轮换成功且加密落盘成功：回灌内存 + 注入核心。
     * 注入失败不得静默返回 [SessionRefreshOutcome.Refreshed]（否则上层映射 Restored 假恢复、
     * 后续请求仍 401），收敛为 [SessionRefreshOutcome.RefreshedInjectionFailed]，
     * 由上层按可重试临时不可用处理（不踢登录）。
     */
    private fun refreshed(updated: SessionCredential): SessionRefreshOutcome {
        holder.set(updated)
        val inject = runCatching { injector.injectToken(updated.token) }
        return if (inject.isSuccess) {
            SessionRefreshOutcome.Refreshed(updated)
        } else {
            SessionRefreshOutcome.RefreshedInjectionFailed(
                updated,
                "新登录态已刷新但注入业务核心失败，本次暂不可用，请重试",
            )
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

    private companion object {
        /** 服务端宽限是 120 秒；一次 300ms 的重试足够覆盖"响应体没读全"的抖动。 */
        const val ROTATED_RETRY_DELAY_MS = 300L
    }
}

/**
 * 静默续期对外结果。
 *  - [Refreshed]：续期成功，新凭证已落盘/回灌并注入核心；
 *  - [RefreshedUnpersisted]：续期成功、内存与核心已用新令牌，但**加密落盘失败**（旧密文已清除）。
 *    调用方应按"已续期"重试本次请求，只提示"重启后需重新登录"——**不得**踢登录页；
 *  - [RefreshedInjectionFailed]：服务端轮换已成功、新凭证已写入内存 holder，但**注入业务核心失败**
 *    （核心未就绪/setToken 异常）。核心未拿到 token，**不得**映射为 Restored（假恢复），也不得按
 *    [Failed] 踢登录；上层按可重试的临时不可用处理（冷启动落 Unavailable 重试屏，运行期抛临时不可用、
 *    不重试原请求）。重试时 holder 中的新 refresh 可再次续期；
 *  - [Unavailable]：网络/5xx 等瞬时失败或续期被取消，**凭证与密文均保留**，调用方不得踢登录，
 *    应如实提示「临时不可用」并允许稍后重试；
 *  - [Failed]：服务端明确拒绝/缺 refresh，[reason] 必须可展示；降级已完成（清密文/内存/核心 token）。
 */
sealed interface SessionRefreshOutcome {
    /** 携带可用新凭证的结果：调用方可以拿它重试原请求。 */
    interface CarriesCredential {
        val credential: SessionCredential
    }

    data class Refreshed(
        override val credential: SessionCredential,
    ) : SessionRefreshOutcome, CarriesCredential

    data class RefreshedUnpersisted(
        override val credential: SessionCredential,
        val reason: String,
    ) : SessionRefreshOutcome, CarriesCredential

    data class RefreshedInjectionFailed(
        override val credential: SessionCredential,
        val reason: String,
    ) : SessionRefreshOutcome, CarriesCredential

    data class Unavailable(val reason: String) : SessionRefreshOutcome
    data class Failed(val reason: String) : SessionRefreshOutcome
}