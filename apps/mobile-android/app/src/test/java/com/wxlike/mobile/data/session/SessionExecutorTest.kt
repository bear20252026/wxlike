package com.wxlike.mobile.data.session

import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.session.SessionCredential
import com.wxlike.mobile.core.session.SessionRefreshOutcome
import com.wxlike.mobile.core.session.SessionRefreshTrigger
import com.wxlike.mobile.core.session.SessionRefreshUnavailableException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

/**
 * [SessionExecutor] 构造注入回归（issue #528 Batch C2）。
 *
 * 锁定「SessionExecutor 构造函数直接注入 [SessionRefreshTrigger]」这一接线：
 * 数据层不再持有构造后回填的 `@Volatile var sessionRefreshTrigger`。重试编排本身由
 * `SessionRequestRetryTest` 覆盖，这里只验证执行器把注入的 trigger 正确接到 401 续期线上。
 */
class SessionExecutorTest {

    private fun credential() = SessionCredential(
        token = "new-access-token",
        userId = "user-16",
        serverUrl = "https://wxlike.example",
        refreshToken = "new-refresh-token",
    )

    private class FakeTrigger(
        private val outcome: SessionRefreshOutcome,
        val calls: AtomicInteger = AtomicInteger(0),
    ) : SessionRefreshTrigger {
        override suspend fun refreshSessionAfterUnauthorized(): SessionRefreshOutcome {
            calls.incrementAndGet()
            return outcome
        }
    }

    @Test
    fun firstUnauthorized_invokesInjectedTriggerOnce_andRetriesOriginalRequest() = runBlocking {
        val trigger = FakeTrigger(SessionRefreshOutcome.Refreshed(credential()))
        val executor = SessionExecutor(trigger)

        var attempt = 0
        val result = executor.withSessionRetry {
            attempt++
            if (attempt == 1) throw CoreFailure.Unauthorized("401 access expired")
            "request-ok"
        }

        assertEquals("续期成功后必须返回原请求结果", "request-ok", result)
        assertEquals("原请求恰好执行两次（首次 + 一次重试）", 2, attempt)
        assertEquals("注入的 trigger 恰好被调用一次", 1, trigger.calls.get())
    }

    @Test
    fun successFirst_doesNotInvokeTrigger() = runBlocking {
        val trigger = FakeTrigger(SessionRefreshOutcome.Refreshed(credential()))
        val executor = SessionExecutor(trigger)

        val result = executor.withSessionRetry { "ok" }

        assertEquals("ok", result)
        assertEquals("首次成功不得触发续期", 0, trigger.calls.get())
    }

    @Test
    fun refreshFailed_propagatesOriginalUnauthorized() = runBlocking {
        val trigger = FakeTrigger(SessionRefreshOutcome.Failed("REFRESH_INVALID"))
        val executor = SessionExecutor(trigger)

        val thrown = try {
            executor.withSessionRetry { throw CoreFailure.Unauthorized("401") }
            null
        } catch (e: Throwable) {
            e
        }

        assertTrue("服务端拒绝时原始 401 必须上抛（容器据此切登录页）", thrown is CoreFailure.Unauthorized)
        assertEquals(1, trigger.calls.get())
    }

    @Test
    fun refreshUnavailable_throwsUnavailableExceptionWithoutRetry() = runBlocking {
        val trigger = FakeTrigger(SessionRefreshOutcome.Unavailable("network down"))
        val executor = SessionExecutor(trigger)

        var blockCalls = 0
        val thrown = try {
            executor.withSessionRetry {
                blockCalls++
                throw CoreFailure.Unauthorized("401")
            }
            null
        } catch (e: Throwable) {
            e
        }

        assertTrue("网络/5xx 瞬时失败必须抛 SessionRefreshUnavailableException", thrown is SessionRefreshUnavailableException)
        assertEquals("续期未成功不得重试原请求", 1, blockCalls)
        assertEquals(1, trigger.calls.get())
    }
}
