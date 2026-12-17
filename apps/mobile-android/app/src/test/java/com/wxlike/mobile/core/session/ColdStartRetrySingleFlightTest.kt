package com.wxlike.mobile.core.session

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/**
 * [ColdStartRetrySingleFlight] 纯 JVM 单测（审计 P1-3）。
 *
 * 覆盖：
 *  1. 并发连点多次「重试」只执行一次恢复动作（第二次起复用同一在途 Deferred，不并发两次 refresh）；
 *  2. 在途结束后槽位清空，第一次失败落 Unavailable 后再次点击必须能重新发起；
 *  3. 调用方协程被取消（页面离开/重组）不取消容器级 appScope 里的在途恢复 Job（scope detach）。
 */
class ColdStartRetrySingleFlightTest {

    @Test
    fun concurrentRetries_singleFlight_invokesActionOnce() = runBlocking {
        val concurrency = 5
        val entered = CountDownLatch(1)
        val release = CountDownLatch(1)
        val calls = AtomicInteger(0)
        val gate = ColdStartRetrySingleFlight()
        val pool = Executors.newCachedThreadPool().asCoroutineDispatcher()
        val appScope = CoroutineScope(SupervisorJob() + pool)
        try {
            val results = runBlocking(pool) {
                val deferreds = (1..concurrency).map {
                    async {
                        gate.run(appScope) {
                            calls.incrementAndGet()
                            entered.countDown()
                            release.await()
                        }
                    }
                }
                // 领导者已进入动作并阻塞在 release 上；给其余调用方时间在同一在途 Deferred 上排队。
                assertTrue("领导者动作必须已进入", entered.await(5, TimeUnit.SECONDS))
                Thread.sleep(300L)
                release.countDown()
                deferreds.map { it.await() }
            }

            assertEquals(concurrency, results.size)
            assertEquals(
                "并发连点 $concurrency 次重试只允许执行一次恢复动作（绝不并发两次 restoreSession/refresh）",
                1,
                calls.get(),
            )
        } finally {
            appScope.cancel()
            pool.close()
        }
    }

    @Test
    fun afterCompletion_nextRetry_invokesActionAgain() = runBlocking {
        val calls = AtomicInteger(0)
        val gate = ColdStartRetrySingleFlight()
        val appScope = CoroutineScope(SupervisorJob() + kotlinx.coroutines.Dispatchers.Default)
        try {
            gate.run(appScope) { calls.incrementAndGet() }
            // 第一次恢复结束（无论成功还是失败落 Unavailable）后，槽位必须清空，下一次点击可重新发起。
            gate.run(appScope) { calls.incrementAndGet() }

            assertEquals("在途结束后再次重试必须重新执行动作", 2, calls.get())
        } finally {
            appScope.cancel()
        }
    }

    @Test
    fun callerCancellation_doesNotCancelSharedInFlightAction() = runBlocking {
        val entered = CountDownLatch(1)
        val completed = CountDownLatch(1)
        val calls = AtomicInteger(0)
        val gate = ColdStartRetrySingleFlight()
        val pool = Executors.newCachedThreadPool().asCoroutineDispatcher()
        val appScope = CoroutineScope(SupervisorJob() + pool)
        try {
            val caller = launch(pool) {
                gate.run(appScope) {
                    calls.incrementAndGet()
                    entered.countDown()
                    completed.await()
                }
            }
            assertTrue("在途动作已启动", entered.await(5, TimeUnit.SECONDS))

            // 屏级调用方协程被取消（页面离开/重组）：只中断 await，不应取消 appScope 里的恢复 Job。
            caller.cancel()
            caller.join()

            assertEquals("调用方取消不应中断容器级在途恢复", 1, calls.get())
            completed.countDown()
            assertTrue("容器级在途动作应继续执行到完成", completed.await(5, TimeUnit.SECONDS))
            assertEquals(1, calls.get())
        } finally {
            appScope.cancel()
            pool.close()
        }
    }
}
