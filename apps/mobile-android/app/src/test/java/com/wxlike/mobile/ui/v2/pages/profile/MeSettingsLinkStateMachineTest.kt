package com.wxlike.mobile.ui.v2.pages.profile

import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadEvent
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadMachine
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadState
import com.wxlike.mobile.ui.v2.pages.settings.SettingsLogoutEvent
import com.wxlike.mobile.ui.v2.pages.settings.SettingsLogoutMachine
import com.wxlike.mobile.ui.v2.pages.settings.SettingsLogoutState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 核心链路⑤我（含设置）：
 *  - 「我」头部资料读链路走 RepositoryLoadMachine（真实 meProfile()/me()）；
 *  - 设置退出登录写链路走 SettingsLogoutMachine（成功才跳转，失败带真实码可重试）。
 */
class MeSettingsLinkStateMachineTest {

    private val load = RepositoryLoadMachine

    @Test
    fun meProfile_success_content() {
        val state = load.reduce(
            load.initial<String>(),
            RepositoryLoadEvent.LoadSucceeded(listOf("wxid-me")),
        )
        assertTrue(state is RepositoryLoadState.Content)
    }

    @Test
    fun meProfile_empty_entersEmpty() {
        assertEquals(
            RepositoryLoadState.Empty,
            load.reduce(load.initial<String>(), RepositoryLoadEvent.LoadSucceeded(emptyList())),
        )
    }

    @Test
    fun meProfile_failure_code_andRetryRecovers() {
        val failed = load.reduce(
            load.initial<String>(),
            RepositoryLoadEvent.LoadFailed("UNAUTHORIZED", "登录态失效", retriable = false),
        )
        assertEquals("UNAUTHORIZED", (failed as RepositoryLoadState.Error).code)
        val retrying = load.reduce(failed, RepositoryLoadEvent.RetryRequested)
        assertEquals(RepositoryLoadState.Loading, retrying)
        val ok = load.reduce(retrying, RepositoryLoadEvent.LoadSucceeded(listOf("wxid-me")))
        assertTrue(ok is RepositoryLoadState.Content)
    }

    @Test
    fun logout_idleToLoggingOutToLoggedOut() {
        var state = SettingsLogoutMachine.initial()
        assertEquals(SettingsLogoutState.Idle, state)
        state = SettingsLogoutMachine.reduce(state, SettingsLogoutEvent.LogoutStarted)
        assertEquals(SettingsLogoutState.LoggingOut, state)
        state = SettingsLogoutMachine.reduce(state, SettingsLogoutEvent.LogoutSucceeded)
        assertEquals(SettingsLogoutState.LoggedOut, state)
    }

    @Test
    fun logout_failure_carriesCode_andRetrySucceeds() {
        var state: SettingsLogoutState = SettingsLogoutMachine.reduce(
            SettingsLogoutMachine.initial(),
            SettingsLogoutEvent.LogoutStarted,
        )
        state = SettingsLogoutMachine.reduce(
            state,
            SettingsLogoutEvent.LogoutFailed("OFFLINE", "核心登出失败"),
        )
        assertTrue(state is SettingsLogoutState.Failed)
        assertEquals("OFFLINE", (state as SettingsLogoutState.Failed).code)

        state = SettingsLogoutMachine.reduce(state, SettingsLogoutEvent.RetryRequested)
        assertEquals(SettingsLogoutState.LoggingOut, state)
        state = SettingsLogoutMachine.reduce(state, SettingsLogoutEvent.LogoutSucceeded)
        assertEquals(SettingsLogoutState.LoggedOut, state)
    }
}
