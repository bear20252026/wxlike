package com.wxlike.mobile.core.session

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

/**
 * 冷启动恢复触发线回归（登录永久持久化 follow-up）。
 *
 * 覆盖用户要求的前三条行为（纯 JVM，真实 [SessionRefreshCoordinator] 单飞 + 假网关/存储/注入器）：
 *  1. access 已过期 + 有 refresh + 在线：恢复前先做一次单飞刷新，**只注入新 access**（旧 access 不注入），
 *     轮换后的 refresh 覆盖落盘；
 *  2. access 仍在有效期：**不触发刷新**（网关调用 0 次），直接注入；
 *  3. 过期 + 刷新网络失败（invalid=false）：不清密文、不踢登录（clearCalls=0），保留凭证；
 *     服务端明确拒绝（invalid=true）：才清密文降级（clearCalls=1）。
 */
class SessionColdStartRefreshTest {

    private val nowMs = 2_000L

    private fun expiredCredential(refresh: String = "old-refresh-token") = SessionCredential(
        token = "old-access-token",
        userId = "user-16",
        serverUrl = "https://wxlike.example",
        displayName = "测试用户",
        savedAtMs = 1_000L,
        refreshToken = refresh,
        expiresAtMs = 1_000L, // 早于 nowMs，已过期
    )

    private fun validCredential() = SessionCredential(
        token = "valid-access-token",
        userId = "user-16",
        serverUrl = "https://wxlike.example",
        displayName = "测试用户",
        savedAtMs = 1_000L,
        refreshToken = "valid-refresh-token",
        expiresAtMs = 9_999_999L, // 远在未来，仍有效
    )

    private fun buildRestore(
        store: FakeSessionStore,
        holder: SessionTokenHolder,
        injector: FakeInjector,
        gateway: FakeRefreshGateway,
    ): SessionRestoreCoordinator {
        val refreshCoordinator = SessionRefreshCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            gateway = gateway,
            clock = { nowMs },
        )
        return SessionRestoreCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            refresh = refreshCoordinator,
            clock = { nowMs },
        )
    }

    // ------------------------------------------------------------------
    // 场景 1：冷启动 access 过期 + 有 refresh + 在线 → 先刷新，注入新 access，落盘新 refresh
    // ------------------------------------------------------------------

    @Test
    fun coldStart_expiredAccess_refreshesBeforeInject_andPersistsRotatedRefresh() = runBlocking {
        val old = expiredCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder() // 冷启动内存为空
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success(
                accessToken = "new-access-token",
                refreshToken = "new-refresh-token",
                expiresAtMs = 5_000L,
                userId = "user-16",
            ),
        )
        val restore = buildRestore(store, holder, injector, gateway)

        val outcome = restore.restore()

        assertTrue("过期 access 冷启动刷新成功后必须 Restored", outcome is SessionRestoreOutcome.Restored)
        val restored = (outcome as SessionRestoreOutcome.Restored).credential
        assertEquals("恢复结果凭证必须是刷新后的新 access", "new-access-token", restored.token)

        // 注入器：刷新协调器回灌一次 + 恢复器注入一次，全部是新 access；旧 access 绝不能注入。
        assertTrue("必须发生核心 token 注入", injector.injectedTokens.isNotEmpty())
        assertTrue(
            "注入的必须是刷新后的新 access，旧 access 未被注入",
            injector.injectedTokens.all { it == "new-access-token" },
        )
        assertTrue(
            "旧 access 绝不能出现在注入列表中",
            injector.injectedTokens.none { it == "old-access-token" },
        )

        // 落盘：轮换后的新 refresh 覆盖旧值。
        val persisted = store.savedCredentials.last()
        assertEquals("落盘 access 为刷新后的新值", "new-access-token", persisted.token)
        assertEquals("落盘 refresh 为服务端轮换后的新值", "new-refresh-token", persisted.refreshToken)
        assertTrue("旧 refresh 不得残留在落盘凭证中", !persisted.refreshToken.contains("old-refresh"))

        // 刷新只发生一次（单飞）。
        assertEquals("冷启动过期刷新必须调用 refresh 端点恰好一次", 1, gateway.calls.get())
        assertEquals(listOf("old-refresh-token"), gateway.requestedRefreshTokens)
    }

    // ------------------------------------------------------------------
    // 场景 2：access 仍在有效期 → 不触发刷新，直接注入
    // ------------------------------------------------------------------

    @Test
    fun coldStart_validAccess_doesNotRefresh_andInjectsDirectly() = runBlocking {
        val valid = validCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(valid) }
        val holder = SessionTokenHolder()
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("should-not-be-used", "should-not-be-used", 0L, "u"),
        )
        val restore = buildRestore(store, holder, injector, gateway)

        val outcome = restore.restore()

        assertTrue("未过期凭证应直接 Restored", outcome is SessionRestoreOutcome.Restored)
        assertEquals("valid-access-token", holder.token())
        assertEquals(listOf("valid-access-token"), injector.injectedTokens)
        assertEquals("access 仍有效时不得触发 refresh（调用次数 0）", 0, gateway.calls.get())
        assertEquals("未发生轮换落盘", 0, store.savedCredentials.size)
    }

    // ------------------------------------------------------------------
    // 场景 3a：过期 + 刷新网络失败（非服务端拒绝）→ 不清密文、不踢登录、保留凭证
    // ------------------------------------------------------------------

    @Test
    fun coldStart_expiredAccess_refreshNetworkFailure_keepsCiphertextAndCredentials() = runBlocking {
        val old = expiredCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder()
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Failure("网络不可达：connect timed out", invalid = false),
        )
        val restore = buildRestore(store, holder, injector, gateway)

        val outcome = restore.restore()

        assertTrue(
            "网络瞬时失败必须返回 TemporarilyUnavailable（保留凭证、可重试），不得 Rejected/LoggedOut",
            outcome is SessionRestoreOutcome.TemporarilyUnavailable,
        )
        assertEquals(
            "网络失败不得清加密密文（store.clearCalls=0）",
            0,
            store.clearCalls,
        )
        assertEquals("网络失败不得清核心 token", 0, injector.clearCalls)
        assertTrue("过期 access 不得被注入核心（注入即 401）", injector.injectedTokens.isEmpty())
        assertEquals("内存凭证副本必须保留，等网络恢复后可再次续期", old, holder.get())
        assertEquals("refresh 端点确实被尝试过一次", 1, gateway.calls.get())
    }

    // ------------------------------------------------------------------
    // 场景 3b：过期 + 服务端明确拒绝（401 REFRESH_INVALID / 重放吊销）→ 清密文降级
    // ------------------------------------------------------------------

    @Test
    fun coldStart_expiredAccess_refreshRejected_clearsCiphertextAndRejects() = runBlocking {
        val old = expiredCredential()
        val store = FakeSessionStore().apply { loadResult = SessionRestoreResult.Restored(old) }
        val holder = SessionTokenHolder().apply { set(old) }
        val injector = FakeInjector()
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Failure("REFRESH_INVALID: refresh 已被消费/过期", invalid = true),
        )
        val restore = buildRestore(store, holder, injector, gateway)

        val outcome = restore.restore()

        assertTrue("服务端明确拒绝必须 Rejected 进登录页", outcome is SessionRestoreOutcome.Rejected)
        assertEquals(
            "服务端拒绝（一次性 refresh 重放吊销）必须清加密密文（store.clearCalls=1）",
            1,
            store.clearCalls,
        )
        assertEquals("服务端拒绝必须清核心 token", 1, injector.clearCalls)
        assertNull("降级后内存凭证必须清空", holder.get())
        assertTrue("拒绝路径不得注入任何 token", injector.injectedTokens.isEmpty())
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
    ) : SessionRefreshGateway {
        val calls = AtomicInteger(0)
        val requestedRefreshTokens = mutableListOf<String>()

        override suspend fun refresh(refreshToken: String): SessionRefreshResponse {
            calls.incrementAndGet()
            synchronized(requestedRefreshTokens) { requestedRefreshTokens.add(refreshToken) }
            return response
        }
    }
}
