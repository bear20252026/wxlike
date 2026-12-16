package com.wxlike.mobile.ui.v2

import com.wxlike.mobile.di.SessionRestoreState

/**
 * 会话恢复状态 → 导航动作的纯决策（issue #514 P0-3）。
 *
 * 旧实现把 `LaunchedEffect(sessionState)` 写成「Restored 无条件 `reset(CHATS)`、
 * Rejected/LoggedOut 什么都不做」，导致两个反向 Bug：
 *  1. 运行期静默续期成功（Restored v1 → Restored v2）会把正在聊天详情页的用户踢回会话列表；
 *  2. 续期失败（Restored → Rejected）/ 退出登录（Restored → LoggedOut）永远不回登录页。
 *
 * 本文件无 Android/Compose 运行时依赖，可在 JVM 单测里覆盖全部转移；
 * [WxNav] 的 `LaunchedEffect` 只负责执行返回的 [SessionNavAction]。
 */
sealed interface SessionNavAction {
    /** 保持当前页面，不做导航（典型：运行期静默续期成功，用户正在聊天页）。 */
    data object Stay : SessionNavAction

    /** 重置导航栈到 [page]；[reason] 透传给登录页用于提示（如续期失败原因）。 */
    data class ResetTo(val page: WxPage, val reason: String? = null) : SessionNavAction
}

/**
 * 依据「旧 sessionState + 新 sessionState + 当前页面」决定导航动作。
 *
 * @param previous 上一次收集到的会话恢复状态；首次组合时由调用方初始化为
 *     [SessionRestoreState.Restoring]。
 * @param current 本次收集到的新状态。
 * @param currentPage 导航器当前页面（用于区分冷启动首次进 App 与运行期静默续期）。
 */
fun decideSessionNavigation(
    previous: SessionRestoreState?,
    current: SessionRestoreState,
    currentPage: WxPage,
): SessionNavAction = when (current) {
    is SessionRestoreState.Restored -> when {
        // 运行期静默续期：Restored(v1) → Restored(v2)。用户可能正在聊天详情页，
        // 绝不能 reset 回会话列表（P0-3 反向 Bug ①）。
        previous is SessionRestoreState.Restored -> SessionNavAction.Stay
        // 冷启动 / 重新登录后首次进入 Restored：仅当还停在登录页时才进主界面，
        // 避免在其它页面上被无条件踢走。
        currentPage == WxPage.LOGIN -> SessionNavAction.ResetTo(WxPage.CHATS)
        else -> SessionNavAction.Stay
    }
    // 续期失败 / 冷启动被拒：回登录页并透传 reason，便于提示「登录已过期，请重新登录」
    // （P0-3 反向 Bug ②）。
    is SessionRestoreState.Rejected ->
        SessionNavAction.ResetTo(WxPage.LOGIN, current.reason)
    // 退出登录：回登录页。
    SessionRestoreState.LoggedOut -> SessionNavAction.ResetTo(WxPage.LOGIN)
    // 恢复中 / 暂时不可用：不抢导航（Unavailable 有独立全屏占位与重试入口）。
    SessionRestoreState.Restoring,
    is SessionRestoreState.Unavailable -> SessionNavAction.Stay
}
