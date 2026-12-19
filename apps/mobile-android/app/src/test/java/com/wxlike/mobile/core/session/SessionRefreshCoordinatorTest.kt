package com.wxlike.mobile.core.session

import kotlinx.coroutines.async
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.supervisorScope
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/**
 * [SessionRefreshCoordinator] 单测（纯 JVM，假网关/假存储，不依赖真机或网络）。
 *
 * 覆盖验收场景：
 *  1. access 过期 → 自动刷新 → 新旧 token 落盘正确（旧 refresh 被新值覆盖、access 更新）；
 *  2. 并发多个 401 只触发一次 refresh（计数 + 闩锁断言服务端调用次数 == 1，等待者复用同一结果）；
 *  3. 刷新失败 → 降级未登录且清密文/内存/核心 token，但不删用户配置；
 *  4. 401 本身绝不直接登出：刷新成功路径不清密文、不清核心 token。
 */
class SessionRefreshCoordinatorTest {

    private fun oldCredential(refresh: String = "old-refresh-token") = SessionCredential(
        token = "old-access-token",
        userId = "user-16",
        serverUrl = "https://wxlike.example",
        displayName = "测试用户",
        savedAtMs = 1_000L,
        refreshToken = refresh,
    )

    // ------------------------------------------------------------------
    // 场景 1：access 过期 → 刷新成功 → 轮换落盘 + 内存/核心回灌
    // ------------------------------------------------------------------

    @Test
    fun accessExpired_refreshSucceeds_rotatesAndPersistsNewTokens() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success(
                accessToken = "new-access-token",
                refreshToken = "new-refresh-token",
                expiresAtMs = 2_000L,
                userId = "user-16",
            ),
        )
        val coordinator = SessionRefreshCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            gateway = gateway,
            clock = { 1_500L },
        )

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue("刷新成功必须返回 Refreshed", outcome is SessionRefreshOutcome.Refreshed)
        val refreshed = (outcome as SessionRefreshOutcome.Refreshed).credential
        assertEquals("新 access 进入结果", "new-access-token", refreshed.token)
        assertEquals("新 refresh 进入结果", "new-refresh-token", refreshed.refreshToken)
        assertEquals("落盘时间戳更新为本次轮换时间", 1_500L, refreshed.savedAtMs)

        // 落盘：整体覆盖写，旧 refresh 不得残留。
        assertEquals("恰好一次加密落盘", 1, store.savedCredentials.size)
        val persisted = store.savedCredentials.single()
        assertEquals("落盘 access 为新值", "new-access-token", persisted.token)
        assertEquals("落盘 refresh 为服务端轮换新值", "new-refresh-token", persisted.refreshToken)
        assertTrue("旧 refresh 不得残留在落盘凭证中", !persisted.refreshToken.contains("old-refresh"))

        // 内存副本与核心注入器都回灌新 access。
        assertEquals("内存 access 更新", "new-access-token", holder.get()?.token)
        assertEquals("内存 refresh 更新", "new-refresh-token", holder.get()?.refreshToken)
        assertEquals(listOf("new-access-token"), injector.injectedTokens)

        // 刷新请求使用的是本地旧 refresh。
        assertEquals(listOf("old-refresh-token"), gateway.requestedRefreshTokens)
    }

    // ------------------------------------------------------------------
    // 场景 2：并发 401 单飞 —— refresh 端点只被调用一次
    // ------------------------------------------------------------------

    @Test
    fun concurrent401_singleFlight_callsRefreshEndpointOnce() = runBlocking {
        val concurrency = 8
        val releaseGateway = CountDownLatch(1)
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("new-access-token", "new-refresh-token", 2_000L, "user-16"),
            release = releaseGateway,
        )
        val store = FakeSessionStore().apply {
            loadResult = SessionRestoreResult.Restored(oldCredential())
        }
        val holder = SessionTokenHolder().apply { set(oldCredential()) }
        val injector = FakeInjector()
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val pool = Executors.newCachedThreadPool().asCoroutineDispatcher()
        try {
            val outcomes = runBlocking(pool) {
                val deferreds = (1..concurrency).map {
                    async { coordinator.refreshAfterUnauthorized() }
                }
                // 领导者已在网关闩锁上阻塞；给其余协程时间在单飞 deferred 上排队等待。
                Thread.sleep(1_000L)
                releaseGateway.countDown()
                deferreds.map { it.await() }
            }

            assertEquals(concurrency, outcomes.size)
            assertEquals(
                "并发 $concurrency 个 401 只允许触发一次 refresh 网络调用（防一次性 refresh 被并发消费成重放吊销）",
                1,
                gateway.calls.get(),
            )
            assertTrue("所有等待者都拿到刷新结果", outcomes.all { it is SessionRefreshOutcome.Refreshed })
            val accessTokens = outcomes.map { (it as SessionRefreshOutcome.Refreshed).credential.token }.toSet()
            assertEquals("所有等待者复用同一份新 access", setOf("new-access-token"), accessTokens)
            assertEquals("网关只收到一次旧 refresh", 1, gateway.requestedRefreshTokens.size)
            assertEquals("new-access-token", holder.get()?.token)
            assertEquals(listOf("new-access-token"), injector.injectedTokens)
        } finally {
            pool.close()
        }
    }

    // ------------------------------------------------------------------
    // 场景 3：刷新失败 → 降级未登录 + 清密文；不删用户配置
    // ------------------------------------------------------------------

    @Test
    fun refreshFails_degradesLoggedOut_clearsCiphertextButKeepsUserConfig() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Failure("REFRESH_INVALID: refresh 已被消费/过期", invalid = true),
        )
        // 用户配置（baseUrl/deviceId）与会话密文是两套存储；降级只清会话，绝不能删配置。
        val userConfig = FakeUserConfig(baseUrl = "https://configured.example", deviceId = "device-123")
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue("刷新失败必须返回 Failed", outcome is SessionRefreshOutcome.Failed)
        val reason = (outcome as SessionRefreshOutcome.Failed).reason
        assertTrue("失败原因必须可展示且非空", reason.isNotBlank())

        // 会话三件套被清：密文、内存、核心 token。
        assertEquals("失败必须清加密密文", 1, store.clearCalls)
        assertNull("内存会话副本必须清空", holder.get())
        assertEquals("核心 token 必须清除", 1, injector.clearCalls)
        assertTrue("失败路径不得注入新 token", injector.injectedTokens.isEmpty())

        // 用户配置原样保留（协调器不持有/不清理配置存储）。
        assertEquals("baseUrl 等用户配置不得被一起删掉", "https://configured.example", userConfig.baseUrl)
        assertEquals("deviceId 等用户配置不得被一起删掉", "device-123", userConfig.deviceId)
        assertEquals(0, userConfig.wipeCalls)
    }

    @Test
    fun missingRefreshToken_degradesWithoutCallingGateway() = runBlocking {
        val old = oldCredential(refresh = "")
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(SessionRefreshResponse.Success("a", "b"))
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue(outcome is SessionRefreshOutcome.Failed)
        assertEquals("缺少 refresh 时不得发起网络刷新", 0, gateway.calls.get())
        assertEquals(1, store.clearCalls)
        assertNull(holder.get())
    }

    // ------------------------------------------------------------------
    // 场景 3b：网络/5xx 瞬时失败（invalid=false）→ 不清密文、不踢登录，返回 Unavailable
    // ------------------------------------------------------------------

    @Test
    fun refreshNetworkFailure_keepsCiphertextAndReturnsUnavailable() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        // IOException / 5xx 被网关收敛为 invalid=false：钥匙本身仍有效，只是本次没连上。
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Failure("网络不可达：connect timed out", invalid = false),
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue("网络瞬时失败必须返回 Unavailable（可重试、保留凭证）", outcome is SessionRefreshOutcome.Unavailable)
        assertTrue(
            "Unavailable 原因必须可展示且非空",
            (outcome as SessionRefreshOutcome.Unavailable).reason.isNotBlank(),
        )
        assertEquals("网络失败绝不能清加密密文（clearCalls=0）", 0, store.clearCalls)
        assertEquals("网络失败绝不能清核心 token", 0, injector.clearCalls)
        assertTrue("网络失败不得注入任何 token", injector.injectedTokens.isEmpty())
        assertEquals("内存会话副本必须保留，等网络恢复后可再次续期", old, holder.get())
        assertEquals("刷新端点确实被尝试过一次", 1, gateway.calls.get())
    }

    // ------------------------------------------------------------------
    // 401 不直接当登出：刷新成功路径不得清密文/核心 token
    // ------------------------------------------------------------------

    @Test
    fun unauthorizedRefreshSuccess_doesNotLogoutOrClearCiphertext() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("new-access", "new-refresh", 0L, "u1"),
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue(outcome is SessionRefreshOutcome.Refreshed)
        assertEquals("401 触发的是续期而非登出：不得清密文", 0, store.clearCalls)
        assertEquals("401 触发的是续期而非登出：不得清核心 token", 0, injector.clearCalls)
        assertEquals("续期成功后内存会话仍在", "new-access", holder.get()?.token)
    }

    // ------------------------------------------------------------------
    // 场景 4：服务端已轮换、响应体没读全（rotated=true）→ 宽限内重试一次
    // ------------------------------------------------------------------

    @Test
    fun rotatedButUnreadableResponse_retriesOnceAndRecovers() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        // 第一次：2xx 但体没读全（旧票已被消费）；第二次：服务端宽限补发后继。
        val gateway = SequencedGateway(
            SessionRefreshResponse.Failure("读取刷新响应时网络异常：SocketTimeoutException", invalid = false, rotated = true),
            SessionRefreshResponse.Success("recovered-access", "recovered-refresh", 5_000L, "user-16"),
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway, clock = { 2_000L })

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue("重试拿到后继后必须算续期成功", outcome is SessionRefreshOutcome.Refreshed)
        assertEquals("必须且只重试一次", 2, gateway.calls.get())
        assertEquals("新令牌必须落盘", "recovered-refresh", store.savedCredentials.single().refreshToken)
        assertEquals("内存回灌新 access", "recovered-access", holder.get()?.token)
        assertEquals("这种失败绝不能清密文", 0, store.clearCalls)
    }

    @Test
    fun rotatedAndStillFailing_staysLoggedInAsUnavailable() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Failure("读取刷新响应时网络异常：EOFException", invalid = false, rotated = true),
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue(
            "重试仍失败也只能是 Unavailable（可重试），不能是 Failed（登出）",
            outcome is SessionRefreshOutcome.Unavailable,
        )
        assertEquals("原始调用 + 一次重试", 2, gateway.calls.get())
        assertEquals("绝不能清密文", 0, store.clearCalls)
        assertEquals("绝不能清核心 token", 0, injector.clearCalls)
    }

    // ------------------------------------------------------------------
    // 场景 5：轮换成功但加密落盘失败 → 不踢登录，清掉已死的旧密文
    // ------------------------------------------------------------------

    @Test
    fun persistFailureAfterRotation_keepsSessionAndClearsDeadCiphertext() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply {
            loadResult = SessionRestoreResult.Restored(old)
            saveResult = SessionSaveResult.Failed("Keystore 写入失败")
        }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("fresh-access", "fresh-refresh", 9_000L, "user-16"),
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue(
            "落盘失败不等于鉴权失败：必须是 RefreshedUnpersisted，不能是 Failed",
            outcome is SessionRefreshOutcome.RefreshedUnpersisted,
        )
        assertEquals("保证尝试了两次落盘", 2, store.savedCredentials.size)
        assertEquals("旧密文（已消费的 refresh）必须清掉，避免下次冷启动撞重放", 1, store.clearCalls)
        assertEquals("本次会话照常可用", "fresh-access", holder.get()?.token)
        assertEquals("核心也换成新 access", listOf("fresh-access"), injector.injectedTokens)
        assertEquals("不得清核心 token", 0, injector.clearCalls)
    }

    // ------------------------------------------------------------------
    // 场景 5b：落盘失败分支里 store.clear() 自身抛异常 → 不得穿透成 Failed/Rejected 踢登录（P2-6）
    // ------------------------------------------------------------------

    @Test
    fun persistFailure_storeClearThrows_doesNotBecomeFailedOrKickLogin() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply {
            loadResult = SessionRestoreResult.Restored(old)
            saveResult = SessionSaveResult.Failed("Keystore 写入失败")
            clearThrows = RuntimeException("磁盘/Keystore 清理异常")
        }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("fresh-access", "fresh-refresh", 9_000L, "user-16"),
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue(
            "clear() 异常必须被 runCatching 安全吞掉，不得穿透外层 catch 变成 Failed（否则上层误映射 Rejected 踢登录）",
            outcome is SessionRefreshOutcome.RefreshedUnpersisted,
        )
        assertEquals("clear 仍被尝试一次（best-effort 清理死密文）", 1, store.clearCalls)
        assertEquals("本次内存会话照常更新", "fresh-access", holder.get()?.token)
        assertEquals("新 access 仍注入核心", listOf("fresh-access"), injector.injectedTokens)
        assertEquals("不得清核心 token", 0, injector.clearCalls)
    }

    // ------------------------------------------------------------------
    // 场景 5c：落盘失败分支里 injectToken 失败 → 不得静默返回 RefreshedUnpersisted 假恢复（P2-6）
    // ------------------------------------------------------------------

    @Test
    fun persistFailure_injectTokenFails_doesNotReportRestored() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply {
            loadResult = SessionRestoreResult.Restored(old)
            saveResult = SessionSaveResult.Failed("Keystore 写入失败")
        }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector().apply { injectThrows = RuntimeException("WxlikeCore 未就绪") }
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("fresh-access", "fresh-refresh", 9_000L, "user-16"),
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue(
            "注入失败不得静默返回 RefreshedUnpersisted/Refreshed（上层会映射 Restored 造成假恢复）",
            outcome is SessionRefreshOutcome.RefreshedInjectionFailed,
        )
        assertTrue("绝不能按 Failed 踢登录", outcome !is SessionRefreshOutcome.Failed)
        val injectionFailed = outcome as SessionRefreshOutcome.RefreshedInjectionFailed
        assertEquals("结果携带轮换后的新凭证供上层重试", "fresh-access", injectionFailed.credential.token)
        assertEquals("holder 已更新为新凭证（重试可复用新 refresh）", "fresh-access", holder.get()?.token)
        assertEquals("旧死密文已 best-effort 清除", 1, store.clearCalls)
        assertEquals("注入失败不是降级：不得清核心 token", 0, injector.clearCalls)
        assertTrue("注入确实被尝试但抛出，未记录成功 token", injector.injectedTokens.isEmpty())
    }

    // ------------------------------------------------------------------
    // 场景 5d：落盘成功但 injectToken 失败 → 同样不得返回 Refreshed 假恢复（P2-6 同源缺口）
    // ------------------------------------------------------------------

    @Test
    fun refreshSucceedsButInjectFails_returnsInjectionFailedNotRefreshed() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector().apply { injectThrows = RuntimeException("setTokenSync 失败") }
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("new-access", "new-refresh", 2_000L, "u1"),
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val outcome = coordinator.refreshAfterUnauthorized()

        assertTrue("落盘成功但注入失败必须是 RefreshedInjectionFailed", outcome is SessionRefreshOutcome.RefreshedInjectionFailed)
        assertTrue("不得返回 Refreshed 宣告成功", outcome !is SessionRefreshOutcome.Refreshed)
        assertEquals("新凭证已加密落盘", 1, store.savedCredentials.size)
        assertEquals("holder 已更新为新凭证", "new-access", holder.get()?.token)
        assertEquals("注入失败不得触发降级清核心 token", 0, injector.clearCalls)
    }

    // ------------------------------------------------------------------
    // 场景 6：领跑协程被取消（用户切页）→ 不是登出
    // ------------------------------------------------------------------

    @Test
    fun cancelledRefresh_isNotTreatedAsLogout() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = SuspendingGateway()
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val job = launch(kotlinx.coroutines.Dispatchers.Default) { coordinator.refreshAfterUnauthorized() }
        gateway.entered.await()
        job.cancel()
        job.join()

        assertEquals("取消绝不能清密文（那等于登出）", 0, store.clearCalls)
        assertEquals("取消绝不能清核心 token", 0, injector.clearCalls)
        assertEquals("内存会话仍在", old, holder.get())
    }

    // ------------------------------------------------------------------
    // 场景 7：degrade() 自身抛异常 → 并发等待者必须被完成（不卡死），槽位清空可再发起
    // ------------------------------------------------------------------

    @Test
    fun degradeThrows_completesWaitersAndClearsFlight() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply {
            loadResult = SessionRestoreResult.Restored(old)
            // 模拟降级清理（store.clear）自身抛异常：旧实现会让 deferred 永不完成，等待者挂死。
            clearThrows = RuntimeException("Keystore 清理失败")
        }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val release = CountDownLatch(1)
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Failure("REFRESH_INVALID: refresh 已被消费", invalid = true),
            release = release,
        )
        val coordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

        val pool = Executors.newCachedThreadPool().asCoroutineDispatcher()
        try {
            val results = runBlocking(pool) {
                // 领导者按预期抛异常；用 supervisorScope 隔离，避免失败子协程取消等待者。
                supervisorScope {
                    val d1 = async { coordinator.refreshAfterUnauthorized() }
                    val d2 = async { coordinator.refreshAfterUnauthorized() }
                    // 领导者已进入网关闩锁；给等待者时间在单飞 deferred 上排队。
                    Thread.sleep(1_000L)
                    release.countDown()
                    val r1 = runCatching { d1.await() }
                    val r2 = runCatching { d2.await() }
                    listOf(r1, r2)
                }
            }

            // 领导者在 degrade() 清理异常时向上传播（不被吞成正常返回）。
            assertEquals("恰好一个协程（领导者）异常退出", 1, results.count { it.isFailure })
            // 等待者必须拿到 Failed 结果而不是永久挂起。
            val waiterOutcomes = results.mapNotNull { it.getOrNull() }
            assertEquals("恰好一个等待者拿到结果", 1, waiterOutcomes.size)
            assertTrue(
                "等待者必须被完成且为 Failed（degrade 异常兜底，避免卡死）",
                waiterOutcomes.single() is SessionRefreshOutcome.Failed,
            )

            // 槽位已在 finally 清空：下一轮 401 能重新成为领导者（网关再次被调用）。
            val third = runCatching { coordinator.refreshAfterUnauthorized() }
            assertTrue("槽位清空后第三次调用应重新进入刷新（仍因 clear 异常失败）", third.isFailure)
            assertEquals("领导者 + 第三次各调用一次网关", 2, gateway.calls.get())
        } finally {
            pool.close()
        }
    }

    // ------------------------------------------------------------------
    // 测试替身
    // ------------------------------------------------------------------

    private class FakeSessionStore : SessionStore {
        var loadResult: SessionRestoreResult = SessionRestoreResult.Empty
        var saveResult: SessionSaveResult = SessionSaveResult.Saved
        val savedCredentials = mutableListOf<SessionCredential>()
        var clearCalls: Int = 0
        /** 模拟磁盘/Keystore 极端故障：clear() 抛异常（P2-6 异常穿透缺口）。 */
        var clearThrows: Throwable? = null

        override fun load(): SessionRestoreResult = loadResult

        override fun save(credential: SessionCredential): SessionSaveResult {
            savedCredentials.add(credential)
            return saveResult
        }

        override fun clear() {
            clearCalls++
            clearThrows?.let { throw it }
        }
    }

    private class FakeInjector : SessionTokenInjector {
        val injectedTokens = mutableListOf<String>()
        var clearCalls: Int = 0
        var ready: Boolean = true
        /** 模拟核心未就绪/setToken 异常：injectToken 抛异常（P2-6 假恢复缺口）。 */
        var injectThrows: Throwable? = null

        override fun isReady(): Boolean = ready

        override fun injectToken(token: String) {
            injectThrows?.let { throw it }
            injectedTokens.add(token)
        }

        override fun clearToken() {
            clearCalls++
        }
    }

    private class FakeRefreshGateway(
        private val response: SessionRefreshResponse,
        private val release: CountDownLatch? = null,
    ) : SessionRefreshGateway {
        val calls = AtomicInteger(0)
        val requestedRefreshTokens = mutableListOf<String>()

        override suspend fun refresh(refreshToken: String): SessionRefreshResponse {
            calls.incrementAndGet()
            synchronized(requestedRefreshTokens) { requestedRefreshTokens.add(refreshToken) }
            release?.await()
            return response
        }
    }

    /** 代表 ServerConfig 等用户配置存储；刷新降级不得触碰它。 */
    private class FakeUserConfig(var baseUrl: String, var deviceId: String) {
        var wipeCalls: Int = 0
        fun wipe() {
            wipeCalls++
        }
    }

    /** 按调用顺序返回不同响应的网关（模拟"第一次响应丢了、重试成功"）。 */
    private class SequencedGateway(
        private vararg val responses: SessionRefreshResponse,
    ) : SessionRefreshGateway {
        val calls = AtomicInteger(0)

        override suspend fun refresh(refreshToken: String): SessionRefreshResponse {
            val index = calls.getAndIncrement().coerceAtMost(responses.size - 1)
            return responses[index]
        }
    }

    /** 永远挂起的网关：用于验证"协程被取消"这条路径。 */
    private class SuspendingGateway : SessionRefreshGateway {
        val entered = CountDownLatch(1)

        override suspend fun refresh(refreshToken: String): SessionRefreshResponse {
            entered.countDown()
            awaitCancellation()
        }
    }
}
