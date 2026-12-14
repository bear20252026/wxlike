package com.wxlike.mobile.ui.v2.pages.settings

/**
 * 设置页「退出登录」写操作状态机（纯 Kotlin，JVM 可测）。
 *
 * 退出必须成功才跳转登录屏；失败落到 [SettingsLogoutState.Failed] 并显示真实错误码，
 * 允许重试，禁止在核心 logout 失败时假跳转。实际清密文/内存/token 由
 * [com.wxlike.mobile.di.AppContainer.logoutSession] 执行，本状态机只收拢 UI 迁移。
 */
sealed interface SettingsLogoutState {
    data object Idle : SettingsLogoutState
    data object LoggingOut : SettingsLogoutState
    data object LoggedOut : SettingsLogoutState
    data class Failed(
        val code: String,
        val message: String,
        val retriable: Boolean = true,
    ) : SettingsLogoutState
}

sealed interface SettingsLogoutEvent {
    data object LogoutStarted : SettingsLogoutEvent
    data object LogoutSucceeded : SettingsLogoutEvent
    data class LogoutFailed(
        val code: String,
        val message: String,
        val retriable: Boolean = true,
    ) : SettingsLogoutEvent
    data object RetryRequested : SettingsLogoutEvent
}

object SettingsLogoutMachine {

    fun initial(): SettingsLogoutState = SettingsLogoutState.Idle

    fun reduce(state: SettingsLogoutState, event: SettingsLogoutEvent): SettingsLogoutState = when (event) {
        is SettingsLogoutEvent.LogoutStarted,
        SettingsLogoutEvent.RetryRequested -> SettingsLogoutState.LoggingOut

        is SettingsLogoutEvent.LogoutSucceeded -> SettingsLogoutState.LoggedOut

        is SettingsLogoutEvent.LogoutFailed -> SettingsLogoutState.Failed(
            code = event.code,
            message = event.message,
            retriable = event.retriable,
        )
    }
}
