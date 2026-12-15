package com.wxlike.mobile.core.session

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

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
}
