package com.wxlike.mobile.core.session

import com.wxlike.mobile.core.CoreFailure
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/**
 * 运行期 401 触发线回归（issue #685 适配：旧测试直接构造已删除的 SessionRefreshCoordinator/
 * HTTP 网关；现 [SessionRequestRetry] 只依赖 `suspend () -> SessionRefreshOutcome` 端口，
 * 生产由 SessionExecutor 接 AppContainer → FFI `refresh_session()`）。
 *
 * 数据层 [SessionRequestRetry] 遇到 [CoreFailure.Unauthorized] 时：
 *  - 调 refresh 端口（生产接 [SessionRefreshTrigger] → AppContainer → FFI 单飞/轮换状态机）；
 *  - 续期成功 → 用新 access **重试原请求恰好一次**；
 *  - 网络/5xx 瞬时失败 → 抛 [SessionRefreshUnavailableException]，不清密文、不把 401 当登出；
 *  - 服务端明确拒绝 → 原始 401 异常上抛由容器切登录页；
 *  - 并发多个 401 时，refresh 端口自身的单飞（生产在 Rust 内核）只刷一次，本测试用
 *    [SingleFlightFakeRefresh] 在端口层模拟同一语义。
 *
 * 单飞/并发只刷一次、invalid 401 清会话、瞬时失败保留凭证、2xx 旋转损坏重试等
 * 内核级回归已迁至 Rust `client-core::refresh_kernel` 与 FFI 集成测试，本文件只保留
 * Kotlin 重试编排（捕获 → 刷新 → 一次重试 → 异常收敛）的纯 JVM 覆盖。
 */
class SessionRequestRetryTest {

    private fun oldCredential() = SessionCredential(
        token = "old-access-token",
        userId = "user-16",
        serverUrl = "https://wxlike.example",
        refreshToken = "old-refresh-token",
    )

    private fun newCredential() = oldCredential().copy(
        token = "new-access-token",
        refreshToken = "new-refresh-token",
        savedAtMs = 5_000L,
        expiresAtMs = 9_999L,
    )

    // ------------------------------------------------------------------
    // 场景 4a：首次 401 → 刷新成功 → 重试原请求一次并返回结果
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_refreshesAndRetriesOriginalRequestOnce() = runBlocking {
        val holder = SessionTokenHolder().apply { set(oldCredential()) }
        val trigger = FakeRefreshTrigger(SessionRefreshOutcome.Refreshed(newCredential()), holder)
        val retry = SessionRequestRetry(refresh = { trigger.invoke() })

        var attempt = 0
        val result = retry.execute {
            attempt++
            if (attempt == 1) throw CoreFailure.Unauthorized("401 access expired")
            // 第二次尝试必须读到刷新后的新 access（由刷新端口/容器写回 holder）。
            holder.token() ?: "missing-token"
        }

        assertEquals("重试成功后必须返回原请求结果", "new-access-token", result)
        assertEquals("原请求恰好执行两次（首次 + 一次重试）", 2, attempt)
        assertEquals("refresh 端口只调用一次", 1, trigger.calls.get())
        assertEquals("重试使用的是刷新后的新 access", "new-access-token", holder.get()?.token)
    }

    // ------------------------------------------------------------------
    // 场景 4b：并发多个 401 → 刷新端口单飞，refresh 只刷一次，各自重试成功
    // ------------------------------------------------------------------

    @Test
    fun concurrentUnauthorized_singleFlight_refreshCalledOnceAndAllRetry() = runBlocking {
        val concurrency = 8
        val entered = CountDownLatch(1)
        val release = CountDownLatch(1)
        val trigger = SingleFlightFakeRefresh(
            outcome = SessionRefreshOutcome.Refreshed(newCredential()),
            entered = entered,
            release = release,
        )
        val retry = SessionRequestRetry(refresh = { trigger.invoke() })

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
                // 领导者已进入刷新并阻塞在 release 闩锁上；其余协程在单飞 deferred 上排队。
                assertTrue("领导者必须在 5s 内进入刷新", entered.await(5, TimeUnit.SECONDS))
                release.countDown()
                deferreds.map { it.await() }
            }

            assertEquals(concurrency, results.size)
            assertEquals(
                "并发 $concurrency 个 401 只允许触发一次 refresh（端口单飞）",
                1,
                trigger.calls.get(),
            )
            assertTrue("所有并发请求重试后都成功", results.all { it.startsWith("ok-") })
        } finally {
            pool.close()
        }
    }

    // ------------------------------------------------------------------
    // 场景 4c：刷新网络失败（非服务端拒绝）→ 不重试、抛临时不可用，绝不登出
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_refreshNetworkFailure_keepsCredentialAndThrowsUnavailable() = runBlocking {
        val old = oldCredential()
        val holder = SessionTokenHolder().apply { set(old) }
        val trigger = FakeRefreshTrigger(SessionRefreshOutcome.Unavailable("网络不可达"))
        val retry = SessionRequestRetry(refresh = { trigger.invoke() })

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
        assertEquals("重试编排不得改动内存凭证（保留，等网络恢复）", old, holder.get())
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
    // 场景 4d：服务端明确拒绝（Failed）→ 原始 401 上抛切登录
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_refreshRejected_propagatesUnauthorized() = runBlocking {
        val retry = SessionRequestRetry(
            refresh = { SessionRefreshOutcome.Failed("REFRESH_INVALID") },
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

        assertTrue("服务端拒绝后原始 Unauthorized 必须上抛（容器据此切登录页）", thrown is CoreFailure.Unauthorized)
        assertEquals("刷新被拒时不得重试原请求", 1, blockCalls)
    }

    // ------------------------------------------------------------------
    // 场景 4e：刷新成功但重试仍 401 → 只重试一次，不无限循环
    // ------------------------------------------------------------------

    @Test
    fun runtimeUnauthorized_retryStillUnauthorized_retriesExactlyOnce() = runBlocking {
        val trigger = FakeRefreshTrigger(SessionRefreshOutcome.Refreshed(newCredential()))
        val retry = SessionRequestRetry(refresh = { trigger.invoke() })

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
        assertEquals("refresh 只调用一次", 1, trigger.calls.get())
    }

    // ------------------------------------------------------------------ 测试替身

    /** 直接返回预置 outcome 的刷新端口；Refreshed 时可选地模拟容器写回 holder。 */
    private class FakeRefreshTrigger(
        private val outcome: SessionRefreshOutcome,
        private val holder: SessionTokenHolder? = null,
    ) {
        val calls = AtomicInteger(0)

        suspend fun invoke(): SessionRefreshOutcome {
            calls.incrementAndGet()
            if (outcome is SessionRefreshOutcome.Refreshed) {
                holder?.set(outcome.credential)
            }
            return outcome
        }
    }

    /**
     * 端口层单飞替身：首个调用成为 leader 并阻塞在 [release] 上，其余并发调用等待同一个
     * [CompletableDeferred]，模拟生产 FFI `refresh_session()` 的单飞/轮换状态机语义。
     */
    private class SingleFlightFakeRefresh(
        private val outcome: SessionRefreshOutcome,
        private val entered: CountDownLatch,
        private val release: CountDownLatch,
    ) {
        private val lock = Mutex()
        private var flight: CompletableDeferred<SessionRefreshOutcome>? = null
        val calls = AtomicInteger(0)

        suspend fun invoke(): SessionRefreshOutcome {
            val leader = lock.withLock {
                val active = flight?.isActive == true
                if (!active) {
                    flight = CompletableDeferred()
                }
                !active
            }
            return if (leader) {
                calls.incrementAndGet()
                entered.countDown()
                release.await()
                val result = outcome
                flight?.complete(result)
                result
            } else {
                flight?.await() ?: outcome
            }
        }
    }
}
