package com.wxlike.mobile.core.session

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

/**
 * 登录 → 加密落盘 → 401 静默续期 的端到端纯 JVM 回归（0.6.1 follow-up）。
 *
 * 背景：#510 只接通了「刷新协调器」，但真实登录路径（短信 verify / 密码 login）
 * 曾把服务端签发的 refresh_token 丢弃，导致落盘凭证 refresh 恒为空、首次 401 即降级。
 * 本测试在不依赖真机/网络/native 的前提下，用生产共用的 [SessionCredential.fromLogin]
 * 映射 + [SessionRestoreCoordinator.saveAfterLogin] 落盘，再把这条登录凭证直接喂给
 * [SessionRefreshCoordinator]，打通「登录落盘的钥匙 → 刷新端点 → 轮换值覆盖落盘」。
 *
 * QR 与短信/密码在壳侧的差异仅在 refresh 来源（QR 回执字段 vs `session_refresh_token()`
 * 访问器），进入 [SessionCredential.fromLogin] 后是同一条落盘链路，故两条来源各覆盖一例。
 */
class LoginSessionRefreshEndToEndTest {

    /** 场景 1a：QR 登录回执里的 refresh_token 必须原样落盘（QR 分支来源）。 */
    @Test
    fun loginQrRefresh_persistedCredentialCarriesQrRefreshToken() {
        val store = FakeSessionStore()
        val holder = SessionTokenHolder()
        val injector = FakeInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val credential = SessionCredential.fromLogin(
            accessToken = "qr-access-token",
            refreshToken = "qr-refresh-token",
            userId = "user-qr-16",
            serverUrl = "https://wxlike.example",
            savedAtMs = 1_000L,
        )
        val result = coordinator.saveAfterLogin(credential)

        assertTrue("QR 登录落盘必须成功", result is SessionSaveResult.Saved)
        assertEquals(
            "QR 登录回包 refresh 必须原样落盘",
            "qr-refresh-token",
            store.savedCredentials.single().refreshToken,
        )
        assertEquals(
            "QR 登录 access 必须同步落盘",
            "qr-access-token",
            store.savedCredentials.single().token,
        )
    }

    /** 场景 1b：短信/密码登录经访问器取得的 refresh_token 必须原样落盘（短信/密码分支来源）。 */
    @Test
    fun loginSmsRefresh_persistedCredentialCarriesSmsRefreshToken() {
        val store = FakeSessionStore()
        val holder = SessionTokenHolder()
        val injector = FakeInjector()
        val coordinator = SessionRestoreCoordinator(store, holder, injector)

        val credential = SessionCredential.fromLogin(
            accessToken = "sms-access-token",
            refreshToken = "sms-refresh-token",
            userId = "user-sms-16",
            serverUrl = "https://wxlike.example",
            savedAtMs = 1_000L,
        )
        val result = coordinator.saveAfterLogin(credential)

        assertTrue("短信登录落盘必须成功", result is SessionSaveResult.Saved)
        assertEquals(
            "短信/密码登录取得的 refresh 必须原样落盘",
            "sms-refresh-token",
            store.savedCredentials.single().refreshToken,
        )
        assertEquals(
            "短信登录 access 必须同步落盘",
            "sms-access-token",
            store.savedCredentials.single().token,
        )
    }

    /**
     * 场景 2：用「登录成功后落盘」的那条凭证直接喂 [SessionRefreshCoordinator]，
     * 断言 401 后真的调用 refresh 端点、使用登录落盘的旧 refresh，
     * 并把服务端轮换返回的新 access/refresh 整体覆盖落盘（旧值不残留）。
     */
    @Test
    fun loginPersistedCredential_feedsRefreshCoordinator_andRotatesOverwrite() = runBlocking {
        val loginRefresh = "login-refresh-token"
        val store = FakeSessionStore()
        val holder = SessionTokenHolder()
        val injector = FakeInjector()
        val restoreCoordinator = SessionRestoreCoordinator(store, holder, injector)

        // 1) 登录成功 → 经生产落盘链路保存（与 AppContainer.persistSessionAfterLogin 同构）。
        val loginCredential = SessionCredential.fromLogin(
            accessToken = "login-access-token",
            refreshToken = loginRefresh,
            userId = "user-16",
            serverUrl = "https://wxlike.example",
            savedAtMs = 1_000L,
        )
        assertTrue(
            "登录凭证必须落盘成功",
            restoreCoordinator.saveAfterLogin(loginCredential) is SessionSaveResult.Saved,
        )
        // 协调器在内存缺失时会从存储读回；显式让假存储返回这条登录凭证。
        store.loadResult = SessionRestoreResult.Restored(loginCredential)

        // 2) 用同一份存储/内存/注入器构造刷新协调器，网关返回轮换后的新令牌。
        val gateway = FakeRefreshGateway(
            SessionRefreshResponse.Success(
                accessToken = "rotated-access-token",
                refreshToken = "rotated-refresh-token",
                expiresAtMs = 2_000L,
                userId = "user-16",
            ),
        )
        val refreshCoordinator = SessionRefreshCoordinator(
            store = store,
            holder = holder,
            injector = injector,
            gateway = gateway,
            clock = { 1_500L },
        )

        // 3) 模拟 access 过期触发静默续期。
        val outcome = refreshCoordinator.refreshAfterUnauthorized()

        assertTrue("401 后续期必须成功（不得直接登出）", outcome is SessionRefreshOutcome.Refreshed)
        assertEquals(
            "刷新请求必须使用登录落盘的 refresh_token",
            listOf(loginRefresh),
            gateway.requestedRefreshTokens,
        )
        assertEquals("refresh 端点只被调用一次", 1, gateway.calls.get())

        // 4) 落盘：登录首条 + 轮换覆盖第二条；最终一条必须是服务端新值，旧 refresh 不残留。
        val persisted = store.savedCredentials.last()
        assertEquals(
            "刷新轮换后落盘 access 必须是服务端新值",
            "rotated-access-token",
            persisted.token,
        )
        assertEquals(
            "刷新轮换后落盘 refresh 必须是服务端新值，旧 login-refresh 不得残留",
            "rotated-refresh-token",
            persisted.refreshToken,
        )
        assertTrue(
            "最终落盘凭证不得残留旧 refresh",
            !persisted.refreshToken.contains(loginRefresh),
        )

        // 5) 内存副本与核心注入器同步回灌新 access。登录落盘时注入过一次旧 access，
        //    刷新成功后必须再注入轮换后的新 access（最后一次注入即新值）。
        assertEquals("内存 access 必须更新为轮换值", "rotated-access-token", holder.get()?.token)
        assertEquals("登录落盘时注入过旧 access", "login-access-token", injector.injectedTokens.first())
        assertEquals("刷新后核心注入器必须回灌轮换后的新 access", "rotated-access-token", injector.injectedTokens.last())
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
