package com.wxlike.mobile.core.session

import com.wxlike.mobile.core.CoreFailure
import kotlinx.coroutines.async
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

/**
 * 运行期 401 触发线回归（登录永久持久化 follow-up 第 4 条）。
 *
 * 数据层 [SessionRequestRetry] 遇到 [CoreFailure.Unauthorized] 时：
 *  - 调 [SessionRefreshTrigger]（生产接 AppContainer → [SessionRefreshCoordinator] 单飞）；
 *  - 续期成功 → 用新 access **重试原请求恰好一次**；
 *  - 网络/5xx 瞬时失败 → 抛 [SessionRefreshUnavailableException]，不清密文、不把 401 当登出；
 *  - 服务端明确拒绝 → 协调器已清密文，原始 401 异常上抛由容器切登录页；
 *  - 并发多个 401 复用协调器单飞，refresh 端点只调用一次。
 */
class SessionRequestRetryTest {

    private fun oldCredential() = SessionCredential(
        token = "old-access-token",
        userId = "user-16",
        serverUrl = "https://wxlike.example",
        refreshToken = "old-refresh-token",
    )

    private fun buildCoordinator(
        store: FakeSessionStore,
        holder: SessionTokenHolder,
        injector: FakeInjector,
        gateway: FakeRefreshGateway,
    ): SessionRefreshCoordinator = SessionRefreshCoordinator(store, holder, injector, gateway)

    // ------------------------------------------------------------------
    // 场景 4a：首次 401 → 刷新成功 → 重试原请求一次并返回结果
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_refreshesAndRetriesOriginalRequestOnce() = runBlocking {
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(oldCredential()) }
        val holder = SessionTokenHolder().apply { set(oldCredential()) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("new-access-token", "new-refresh-token", 5_000L, "u1"),
        )
        val coordinator = buildCoordinator(store, holder, injector, gateway)
        val retry = SessionRequestRetry(refresh = { coordinator.refreshAfterUnauthorized() })

        var attempt = 0
        val result = retry.execute {
            attempt++
            if (attempt == 1) throw CoreFailure.Unauthorized("401 access expired")
            "request-ok"
        }

        assertEquals("重试成功后必须返回原请求结果", "request-ok", result)
        assertEquals("原请求恰好执行两次（首次 + 一次重试）", 2, attempt)
        assertEquals("refresh 端点只调用一次", 1, gateway.calls.get())
        assertEquals("重试使用的是刷新后的新 access", "new-access-token", holder.get()?.token)
    }

    // ------------------------------------------------------------------
    // 场景 4b：并发多个 401 → 复用单飞，refresh 只刷一次，各自重试成功
    // ------------------------------------------------------------------

    @Test
    fun concurrentUnauthorized_singleFlight_refreshCalledOnceAndAllRetry() = runBlocking {
        val concurrency = 8
        val releaseGateway = CountDownLatch(1)
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(oldCredential()) }
        val holder = SessionTokenHolder().apply { set(oldCredential()) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("new-access-token", "new-refresh-token", 5_000L, "u1"),
            release = releaseGateway,
        )
        val coordinator = buildCoordinator(store, holder, injector, gateway)
        val retry = SessionRequestRetry(refresh = { coordinator.refreshAfterUnauthorized() })

        val pool = Executors.newCachedThreadPool().asCoroutineDispatcher()
        try {
            val results = runBlocking(pool) {
                val deferreds = (1..concurrency).map { index ->
                    async {
                        var attempt = 0
                        retry.execute {
                            attempt++
                            if (attempt == 1) throw CoreFailure.Unauthorized("401")
                            "ok-$index"
                        }
                    }
                }
                // 领导者已在网关闩锁上阻塞；给其余协程时间在单飞 deferred 上排队。
                Thread.sleep(1_000L)
                releaseGateway.countDown()
                deferreds.map { it.await() }
            }

            assertEquals(concurrency, results.size)
            assertEquals(
                "并发 $concurrency 个 401 只允许触发一次 refresh（复用协调器单飞）",
                1,
                gateway.calls.get(),
            )
            assertTrue("所有并发请求重试后都成功", results.all { it.startsWith("ok-") })
            assertEquals("网关只收到一次旧 refresh", 1, gateway.requestedRefreshTokens.size)
        } finally {
            pool.close()
        }
    }

    // ------------------------------------------------------------------
    // 场景 4c：刷新网络失败（非服务端拒绝）→ 不重试、不清密文、抛临时不可用，绝不登出
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_refreshNetworkFailure_keepsCiphertextAndThrowsUnavailable() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Failure("网络不可达", invalid = false),
        )
        val coordinator = buildCoordinator(store, holder, injector, gateway)
        val retry = SessionRequestRetry(refresh = { coordinator.refreshAfterUnauthorized() })

        var blockCalls = 0
        val thrown = try {
            retry.execute {
                blockCalls++
                throw CoreFailure.Unauthorized("401")
            }
            null
        } catch (e: Throwable) {
            e
        }

        assertTrue("网络失败必须抛 SessionRefreshUnavailableException（临时不可用）", thrown is SessionRefreshUnavailableException)
        assertEquals("续期未成功时不得重试原请求", 1, blockCalls)
        assertEquals("网络失败不得清密文（clearCalls=0）", 0, store.clearCalls)
        assertEquals("网络失败不得清核心 token", 0, injector.clearCalls)
        assertEquals("内存凭证保留，等网络恢复后可再次续期", old, holder.get())
    }

    // ------------------------------------------------------------------
    // 场景 4c-2：轮换成功但核心注入失败（RefreshedInjectionFailed）→ 不重试原请求、抛临时不可用、不踢登录（P2-6）
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_refreshInjectionFailed_throwsUnavailableAndDoesNotRetry() = runBlocking {
        val retry = SessionRequestRetry(
            refresh = {
                SessionRefreshOutcome.RefreshedInjectionFailed(oldCredential(), "核心注入失败")
            },
        )

        var blockCalls = 0
        val thrown = try {
            retry.execute {
                blockCalls++
                throw CoreFailure.Unauthorized("401")
            }
            null
        } catch (e: Throwable) {
            e
        }

        assertTrue(
            "注入失败必须抛 SessionRefreshUnavailableException（临时不可用，不踢登录）",
            thrown is SessionRefreshUnavailableException,
        )
        assertEquals("核心未拿到新 token，不得重试原请求（重试仍会 401）", 1, blockCalls)
    }

    // ------------------------------------------------------------------
    // 场景 4d：服务端明确拒绝（invalid=true）→ 协调器清密文，原始 401 上抛切登录
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_refreshRejected_clearsCiphertextAndPropagatesUnauthorized() = runBlocking {
        val old = oldCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Failure("REFRESH_INVALID", invalid = true),
        )
        val coordinator = buildCoordinator(store, holder, injector, gateway)
        val retry = SessionRequestRetry(refresh = { coordinator.refreshAfterUnauthorized() })

        val thrown = try {
            retry.execute { throw CoreFailure.Unauthorized("401") }
            null
        } catch (e: Throwable) {
            e
        }

        assertTrue("服务端拒绝后原始 Unauthorized 必须上抛（容器据此切登录页）", thrown is CoreFailure.Unauthorized)
        assertEquals("服务端拒绝必须清密文（clearCalls=1）", 1, store.clearCalls)
        assertEquals("服务端拒绝必须清核心 token", 1, injector.clearCalls)
        assertEquals("内存凭证已清空", null, holder.get())
    }

    // ------------------------------------------------------------------
    // 场景 4e：刷新成功但重试仍 401 → 只重试一次，不无限循环
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_retryStillUnauthorized_retriesExactlyOnce() = runBlocking {
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(oldCredential()) }
        val holder = SessionTokenHolder().apply { set(oldCredential()) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("new-access-token", "new-refresh-token", 5_000L, "u1"),
        )
        val coordinator = buildCoordinator(store, holder, injector, gateway)
        val retry = SessionRequestRetry(refresh = { coordinator.refreshAfterUnauthorized() })

        var blockCalls = 0
        val thrown = try {
            retry.execute {
                blockCalls++
                throw CoreFailure.Unauthorized("401 still")
            }
            null
        } catch (e: Throwable) {
            e
        }

        assertTrue("重试仍失败时异常必须上抛", thrown is CoreFailure.Unauthorized)
        assertEquals("原请求恰好执行两次（首次 + 一次重试），不得无限重试", 2, blockCalls)
        assertEquals("refresh 只调用一次", 1, gateway.calls.get())
    }

    // ------------------------------------------------------------------ 测试替身

    private class FakeSessionStore : SessionStore {
        var loadResult: SessionRestoreResult = SessionRestoreResult.Empty
        val savedCredentials = mutableListOf<SessionCredential>()
        var clearCalls: Int = 0

        override fun load(): SessionRestoreResult = loadResult
        override fun save(credential: SessionCredential): SessionSaveResult {
            savedCredentials.add(credential)
            return SessionSaveResult.Saved
        }
        override fun clear() {
            clearCalls++
        }
    }

    private class FakeInjector : SessionTokenInjector {
        val injectedTokens = mutableListOf<String>()
        var clearCalls: Int = 0
        override fun isReady(): Boolean = true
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
}
