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
 * 注：冷启动恢复在 access 过期且有 refresh 时会 await 一次单飞刷新，故 [SessionRestoreCoordinator.restore]
 * 为 suspend；本文件用 runBlocking 调用。过期刷新/网络失败/服务端拒绝的细分场景见
 * [SessionColdStartRefreshTest]。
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
        // 两次落盘都失败 → 协调器走 persistRotated 未持久化分支（clear 旧密文 + holder.set + 注入）。
        val store = FakeStore().apply {
            loadResult = SessionRestoreResult.Restored(expired)
            saveFailReason = "Keystore 写入失败"
        }
        val holder = SessionTokenHolder().apply { set(expired) }
        val injector = FakeInjector().apply { injectThrows = RuntimeException("WxlikeCore 未就绪") }
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success("fresh-access", "fresh-refresh", 5_000L, "user-16"),
        )
        val refreshCoordinator = SessionRefreshCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            gateway = gateway,
            clock = { 2_000L },
        )
        val restore = SessionRestoreCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            refresh = refreshCoordinator,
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
        assertEquals("refresh 端点恰好调用一次", 1, gateway.calls.get())
    }

    // ------------------------------------------------------------------ 测试替身

    private class FakeRefreshGateway(
        private val response: SessionRefreshResponse,
    ) : SessionRefreshGateway {
        val calls = AtomicInteger(0)

        override suspend fun refresh(refreshToken: String): SessionRefreshResponse {
            calls.incrementAndGet()
            return response
        }
    }
}
