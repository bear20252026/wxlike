package com.wxlike.mobile.core.session

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 缺口 B 回归：CoreGateway.open 失败被吞成 null 时，GatewayTokenInjector 是空操作，
 * 恢复编排**绝不能**对外报 Restored（否则 UI 进会话列表后所有请求 401）。
 *
 * 断言状态机：gw 未就绪 → [SessionRestoreOutcome.Rejected]（带 gateway 未就绪原因），
 * 不注入 token、不写 Restored；gw 就绪时正常 Restored 并注入。
 */
class SessionGatewayReadinessTest {

    private fun credential() = SessionCredential(
        token = "access-token",
        userId = "user-16",
        serverUrl = "https://wxlike.example",
        displayName = "测试用户",
        savedAtMs = 1_000L,
        refreshToken = "refresh-token",
    )

    @Test
    fun gatewayNull_restoreDoesNotReportRestored_andRejectsWithReason() = runBlocking {
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(credential()) }
        val holder = SessionTokenHolder()
        val injector = FakeInjector(ready = false)
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val outcome = coordinator.restore()

        assertTrue("gw=null 时不得报 Restored", outcome !is SessionRestoreOutcome.Restored)
        assertTrue("必须落到 Rejected 并如实展示原因", outcome is SessionRestoreOutcome.Rejected)
        val reason = (outcome as SessionRestoreOutcome.Rejected).reason
        assertTrue("原因必须点明 gateway 未就绪", reason.contains("gateway", ignoreCase = true))

        // 注入是空操作：不得把 token 注入核心。
        assertTrue("gateway 未就绪时不得执行注入", injector.injectedTokens.isEmpty())
        // 内存副本被清，避免残留一个未注入的 token。
        assertNull("未注入成功时内存副本必须清空", holder.get())
        assertEquals("必须清掉核心残留 token", 1, injector.clearCalls)
        // 密文保留：gateway 瞬时未就绪时，重试打开成功后仍可再次恢复，不应直接删密文。
        assertEquals("gateway 未就绪不是登出，不得清加密密文", 0, store.clearCalls)
    }

    @Test
    fun gatewayReady_restoreReportsRestored_andInjectsToken() = runBlocking {
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(credential()) }
        val holder = SessionTokenHolder()
        val injector = FakeInjector(ready = true)
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val outcome = coordinator.restore()

        assertTrue("gw 就绪时应正常 Restored", outcome is SessionRestoreOutcome.Restored)
        assertEquals("access-token", holder.get()?.token)
        assertEquals(listOf("access-token"), injector.injectedTokens)
        assertEquals(0, injector.clearCalls)
    }

    @Test
    fun gatewayNull_restoreDoesNotInjectEvenWhenCredentialValid() = runBlocking {
        // 即使密文可解密、凭证有效，注入通道未就绪也不能假装已登录。
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(credential()) }
        val holder = SessionTokenHolder()
        val injector = FakeInjector(ready = false)
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val outcome = coordinator.restore()

        assertTrue(outcome is SessionRestoreOutcome.Rejected)
        assertTrue(injector.injectedTokens.isEmpty())
    }

    private class FakeSessionStore : SessionStore {
        var loadResult: SessionRestoreResult = SessionRestoreResult.Empty
        var clearCalls: Int = 0
        override fun load(): SessionRestoreResult = loadResult
        override fun save(credential: SessionCredential): SessionSaveResult = SessionSaveResult.Saved
        override fun clear() {
            clearCalls++
        }
    }

    private class FakeInjector(val ready: Boolean) : SessionTokenInjector {
        val injectedTokens = mutableListOf<String>()
        var clearCalls: Int = 0
        override fun isReady(): Boolean = ready
        override fun injectToken(token: String) {
            injectedTokens.add(token)
        }
        override fun clearToken() {
            clearCalls++
        }
    }
}
