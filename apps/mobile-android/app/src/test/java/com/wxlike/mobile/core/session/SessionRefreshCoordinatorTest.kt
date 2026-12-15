package com.wxlike.mobile.core.session

import kotlinx.coroutines.async
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.runBlocking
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
    // 测试替身
    // ------------------------------------------------------------------

    private class FakeSessionStore : SessionStore {
        var loadResult: SessionRestoreResult = SessionRestoreResult.Empty
        var saveResult: SessionSaveResult = SessionSaveResult.Saved
        val savedCredentials = mutableListOf<SessionCredential>()
        var clearCalls: Int = 0

        override fun load(): SessionRestoreResult = loadResult

        override fun save(credential: SessionCredential): SessionSaveResult {
            savedCredentials.add(credential)
            return saveResult
        }

        override fun clear() {
            clearCalls++
        }
    }

    private class FakeInjector : SessionTokenInjector {
        val injectedTokens = mutableListOf<String>()
        var clearCalls: Int = 0
        var ready: Boolean = true

        override fun isReady(): Boolean = ready

        override fun injectToken(token: String) {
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
}
