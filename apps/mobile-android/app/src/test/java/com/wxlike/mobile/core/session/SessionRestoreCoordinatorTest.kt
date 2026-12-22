package com.wxlike.mobile.core.session

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

/**
 * [SessionRestoreCoordinator] 编排单测：恢复注入、空态、拒绝不注入、登录持久化、退出三清。
 * 用内存假 Store / Injector / Holder，不依赖 Android 与 native。
 *
 * 注：冷启动恢复在 access 过期且有 refresh 时会 await 一次统一刷新端口（issue #685 起为
 * `suspend () -> SessionRefreshOutcome`，生产接 AppContainer → FFI `refresh_session()`），
 * 故 [SessionRestoreCoordinator.restore] 为 suspend；本文件用 runBlocking 调用。
 * 刷新单飞/401 分类/旋转重试等内核级回归已迁至 Rust client-core 与 FFI 集成测试。
 */
class SessionRestoreCoordinatorTest {

    private val credential = SessionCredential(
        token = "tok-restore-999",
        userId = "wxid_20002",
        serverUrl = "https://wxlike.example",
        displayName = "恢复用户",
        savedAtMs = 1_700_000_000_123L,
    )

    private class FakeStore : SessionStore {
        var saved: SessionCredential? = null
        var loadResult: SessionRestoreResult = SessionRestoreResult.Empty
        var clearCalls = 0
        var saveFailReason: String? = null

        override fun load(): SessionRestoreResult = loadResult
        override fun save(credential: SessionCredential): SessionSaveResult {
            return if (saveFailReason != null) {
                SessionSaveResult.Failed(saveFailReason!!)
            } else {
                saved = credential
                SessionSaveResult.Saved
            }
        }
        override fun clear() {
            clearCalls++
            saved = null
        }
    }

    /** 旧 token-only 注入器：[injectCredential] 默认委托 [injectToken]，记录 token。 */
    private class FakeInjector : SessionTokenInjector {
        val injected = mutableListOf<String>()
        var clearCalls = 0
        var injectThrows: Throwable? = null

        override fun injectToken(token: String) {
            injectThrows?.let { throw it }
            injected.add(token)
        }
        override fun clearToken() {
            clearCalls++
        }
    }

    /** 覆写完整凭证端口：记录整份凭证（生产 WxlikeTokenInjector 走 FFI set_session_credentials）。 */
    private class RecordingCredentialInjector : SessionTokenInjector {
        val injectedCredentials = mutableListOf<SessionCredential>()
        var clearCalls = 0

        override fun injectToken(token: String) {
            error("完整凭证路径不应回退到 token-only 注入：$token")
        }

        override fun injectCredential(credential: SessionCredential) {
            injectedCredentials.add(credential)
        }

        override fun clearToken() {
            clearCalls++
        }
    }

    @Test
    fun restore_restored_writesHolderAndInjectsToken() = runBlocking {
        val store = FakeStore().apply { loadResult = SessionRestoreResult.Restored(credential) }
        val holder = SessionTokenHolder()
        val injector = FakeInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val outcome = coordinator.restore()

        assertTrue(outcome is SessionRestoreOutcome.Restored)
        assertEquals(credential, holder.get())
        assertEquals("tok-restore-999", holder.token())
        assertEquals(listOf("tok-restore-999"), injector.injected)
    }

    @Test
    fun restore_validCredential_injectsFullCredentialViaInjectCredential() = runBlocking {
        val store = FakeStore().apply { loadResult = SessionRestoreResult.Restored(credential) }
        val holder = SessionTokenHolder()
        val injector = RecordingCredentialInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val outcome = coordinator.restore()

        assertTrue(outcome is SessionRestoreOutcome.Restored)
        assertEquals(credential, holder.get())
        // 恢复路径必须走完整凭证端口（access/refresh/expires 一次写齐），而非只注入 access。
        assertEquals(listOf(credential), injector.injectedCredentials)
    }

    @Test
    fun restore_empty_clearsHolderAndCoreToken() = runBlocking {
        val store = FakeStore()
        val holder = SessionTokenHolder().apply { set(credential) }
        val injector = FakeInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val outcome = coordinator.restore()

        assertEquals(SessionRestoreOutcome.LoggedOut, outcome)
        assertNull(holder.get())
        assertEquals(1, injector.clearCalls)
        assertTrue(injector.injected.isEmpty())
    }

    @Test
    fun restore_rejected_doesNotInject_andClearsMemoryAndCore() = runBlocking {
        val store = FakeStore().apply {
            loadResult = SessionRestoreResult.Rejected("密文被篡改")
        }
        val holder = SessionTokenHolder().apply { set(credential) }
        val injector = FakeInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val outcome = coordinator.restore()

        assertTrue(outcome is SessionRestoreOutcome.Rejected)
        assertEquals("密文被篡改", (outcome as SessionRestoreOutcome.Rejected).reason)
        assertNull("拒绝恢复时内存副本不得残留", holder.get())
        assertTrue("拒绝恢复时绝不能把坏 token 注入核心", injector.injected.isEmpty())
        assertEquals(1, injector.clearCalls)
    }

    @Test
    fun saveAfterLogin_success_persistsSetsHolderAndInjects() {
        val store = FakeStore()
        val holder = SessionTokenHolder()
        val injector = FakeInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val result = coordinator.saveAfterLogin(credential)

        assertTrue(result is SessionSaveResult.Saved)
        assertEquals(credential, store.saved)
        assertEquals(credential, holder.get())
        assertEquals(listOf("tok-restore-999"), injector.injected)
    }

    @Test
    fun saveAfterLogin_encryptionFailed_doesNotSetHolderOrInject() {
        val store = FakeStore().apply { saveFailReason = "Keystore 不可用" }
        val holder = SessionTokenHolder()
        val injector = FakeInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val result = coordinator.saveAfterLogin(credential)

        assertTrue(result is SessionSaveResult.Failed)
        assertNull(holder.get())
        assertTrue(injector.injected.isEmpty())
    }

    @Test
    fun logout_clearsCiphertextHolderAndCoreToken() {
        val store = FakeStore()
        val holder = SessionTokenHolder().apply { set(credential) }
        val injector = FakeInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)
        coordinator.saveAfterLogin(credential)

        coordinator.logout()

        assertEquals(1, store.clearCalls)
        assertNull(holder.get())
        assertEquals(1, injector.clearCalls)
    }

    // ------------------------------------------------------------------
    // P2-6：冷启动轮换成功但核心注入失败 → 不得映射 Restored（假恢复），也不得 Rejected 踢登录
    // ------------------------------------------------------------------

    @Test
    fun coldStart_refreshRotatedButInjectFails_returnsTemporarilyUnavailable_notRestored() = runBlocking {
        val expired = SessionCredential(
            token = "old-access-token",
            userId = "user-16",
            serverUrl = "https://wxlike.example",
            displayName = "测试用户",
            savedAtMs = 1_000L,
            refreshToken = "old-refresh-token",
            expiresAtMs = 1_000L, // 已过期，冷启动会先刷新
        )
        val fresh = expired.copy(
            token = "fresh-access",
            refreshToken = "fresh-refresh",
            expiresAtMs = 9_999L,
        )
        val store = FakeStore().apply { loadResult = SessionRestoreResult.Restored(expired) }
        val holder = SessionTokenHolder().apply { set(expired) }
        val injector = FakeInjector().apply { injectThrows = RuntimeException("WxlikeCore 未就绪") }
        val refreshCalls = AtomicInteger(0)
        val restore = SessionRestoreCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            refresh = {
                refreshCalls.incrementAndGet()
                SessionRefreshOutcome.Refreshed(fresh)
            },
            clock = { 2_000L },
        )

        val outcome = restore.restore()

        assertTrue(
            "注入失败必须落 TemporarilyUnavailable（可重试），不得映射为 Restored 造成假恢复",
            outcome is SessionRestoreOutcome.TemporarilyUnavailable,
        )
        assertFalse("绝不能 Rejected 踢登录（轮换已成功，仅注入失败）", outcome is SessionRestoreOutcome.Rejected)
        val unavailable = outcome as SessionRestoreOutcome.TemporarilyUnavailable
        assertEquals("保留轮换后的新凭证供重试", "fresh-access", unavailable.credential.token)
        assertEquals(
            "holder 必须保留新凭证，不得被旧凭证覆盖（旧 refresh 已消费，覆盖后重试会撞重放吊销）",
            "fresh-access",
            holder.get()?.token,
        )
        assertTrue("注入失败时不得记录成功注入", injector.injected.isEmpty())
        assertEquals("refresh 端口恰好调用一次", 1, refreshCalls.get())
    }

    @Test
    fun coldStart_refreshSuccess_injectsFreshCredentialAndRestores() = runBlocking {
        val expired = SessionCredential(
            token = "old-access-token",
            userId = "user-16",
            serverUrl = "https://wxlike.example",
            savedAtMs = 1_000L,
            refreshToken = "old-refresh-token",
            expiresAtMs = 1_000L,
        )
        val fresh = expired.copy(
            token = "fresh-access",
            refreshToken = "fresh-refresh",
            expiresAtMs = 9_999L,
        )
        val store = FakeStore().apply { loadResult = SessionRestoreResult.Restored(expired) }
        val holder = SessionTokenHolder().apply { set(expired) }
        val injector = RecordingCredentialInjector()
        val refreshCalls = AtomicInteger(0)
        val coordinator = SessionRestoreCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            refresh = {
                refreshCalls.incrementAndGet()
                SessionRefreshOutcome.Refreshed(fresh)
            },
            clock = { 2_000L },
        )

        val outcome = coordinator.restore()

        assertTrue("刷新成功且完整凭证注入成功必须 Restored", outcome is SessionRestoreOutcome.Restored)
        assertEquals(fresh, holder.get())
        assertEquals(listOf(fresh), injector.injectedCredentials)
        assertEquals("refresh 端口恰好调用一次", 1, refreshCalls.get())
    }

    // ------------------------------------------------------------------
    // 补回被删 SessionColdStartRefreshTest 场景 3a/3b（lambda 刷新端口版）：
    // 5xx/Unavailable 保留密文与 holder 旧凭证；Failed 幂等清 store/holder/核心 token 并 Rejected。
    // ------------------------------------------------------------------

    @Test
    fun coldStart_refreshUnavailable_keepsCiphertextAndReturnsTemporarilyUnavailable() = runBlocking {
        val expired = SessionCredential(
            token = "old-access-token",
            userId = "user-16",
            serverUrl = "https://wxlike.example",
            displayName = "测试用户",
            savedAtMs = 1_000L,
            refreshToken = "old-refresh-token",
            expiresAtMs = 1_000L, // 已过期，冷启动会先刷新
        )
        val store = FakeStore().apply {
            loadResult = SessionRestoreResult.Restored(expired)
            saved = expired // 模拟密文已加密落盘
        }
        val holder = SessionTokenHolder().apply { set(expired) }
        val injector = FakeInjector()
        val refreshCalls = AtomicInteger(0)
        val coordinator = SessionRestoreCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            refresh = {
                refreshCalls.incrementAndGet()
                SessionRefreshOutcome.Unavailable("网络不可达：connect timed out")
            },
            clock = { 2_000L },
        )

        val outcome = coordinator.restore()

        assertTrue(
            "网络/5xx 瞬时失败必须返回 TemporarilyUnavailable（保留凭证、可重试），不得 Rejected/LoggedOut",
            outcome is SessionRestoreOutcome.TemporarilyUnavailable,
        )
        val unavailable = outcome as SessionRestoreOutcome.TemporarilyUnavailable
        assertEquals("TemporarilyUnavailable 必须携带旧凭证供网络恢复后重试", expired, unavailable.credential)
        assertEquals("5xx/瞬时失败不得清加密密文（store.clearCalls=0）", 0, store.clearCalls)
        assertEquals("密文副本必须保留", expired, store.saved)
        assertEquals("holder 必须保留旧凭证副本", expired, holder.get())
        assertTrue("过期 access 不得注入核心（注入即 401）", injector.injected.isEmpty())
        assertEquals("瞬时失败不得清核心 token", 0, injector.clearCalls)
        assertEquals("refresh 端口恰好调用一次", 1, refreshCalls.get())
    }

    @Test
    fun coldStart_refreshRejected_clearsStoreHolderAndReturnsRejected() = runBlocking {
        val expired = SessionCredential(
            token = "old-access-token",
            userId = "user-16",
            serverUrl = "https://wxlike.example",
            displayName = "测试用户",
            savedAtMs = 1_000L,
            refreshToken = "old-refresh-token",
            expiresAtMs = 1_000L,
        )
        val store = FakeStore().apply {
            loadResult = SessionRestoreResult.Restored(expired)
            saved = expired
        }
        val holder = SessionTokenHolder().apply { set(expired) }
        val injector = FakeInjector()
        val refreshCalls = AtomicInteger(0)
        val coordinator = SessionRestoreCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            refresh = {
                refreshCalls.incrementAndGet()
                SessionRefreshOutcome.Failed("REFRESH_INVALID: refresh 已被消费/过期")
            },
            clock = { 2_000L },
        )

        val outcome = coordinator.restore()

        assertTrue("服务端明确拒绝必须 Rejected 进登录页", outcome is SessionRestoreOutcome.Rejected)
        assertEquals(
            "拒绝必须清加密密文（协调器幂等兜底，生产适配通常已先清一次）",
            1,
            store.clearCalls,
        )
        assertNull("降级后 holder 内存凭证必须清空", holder.get())
        assertEquals("拒绝必须清核心 token", 1, injector.clearCalls)
        assertTrue("拒绝路径不得注入任何 token", injector.injected.isEmpty())
        assertEquals("refresh 端口恰好调用一次", 1, refreshCalls.get())
    }
}
