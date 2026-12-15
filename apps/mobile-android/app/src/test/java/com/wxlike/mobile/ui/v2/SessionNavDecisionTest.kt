package com.wxlike.mobile.ui.v2

import com.wxlike.mobile.core.session.SessionCredential
import com.wxlike.mobile.di.SessionRestoreState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * issue #514 P0-3：会话恢复状态 → 导航动作纯决策的四条关键转移。
 *
 * 旧实现的两个反向 Bug 都在这里被锁死：
 *  - Restored 无条件 reset(CHATS)：运行期静默续期会把聊天详情页用户踢回列表；
 *  - Rejected/LoggedOut 是 Unit：续期失败/退出永远不回登录页。
 */
class SessionNavDecisionTest {

    private fun restored(token: String): SessionRestoreState.Restored =
        SessionRestoreState.Restored(
            SessionCredential(
                token = token,
                userId = "user-1",
                serverUrl = "https://wxlike.example",
                displayName = "测试用户",
                savedAtMs = 1_000L,
                refreshToken = "refresh-1",
            ),
        )

    private val restoredV1 = restored("token-v1")
    private val restoredV2 = restored("token-v2")

    /** 转移 1：Restoring → Restored（当前在 LOGIN）→ 去 CHATS。 */
    @Test
    fun restoring_to_restored_on_login_navigates_to_chats() {
        val action = decideSessionNavigation(
            previous = SessionRestoreState.Restoring,
            current = restoredV1,
            currentPage = WxPage.LOGIN,
        )
        assertTrue("应执行重置导航", action is SessionNavAction.ResetTo)
        assertEquals(
            WxPage.CHATS,
            (action as SessionNavAction.ResetTo).page,
        )
    }

    /** 转移 2：Restored(v1) → Restored(v2)（当前在 CHAT 聊天详情）→ 不动，不能踢回列表。 */
    @Test
    fun restored_v1_to_restored_v2_on_chat_detail_stays_put() {
        val action = decideSessionNavigation(
            previous = restoredV1,
            current = restoredV2,
            currentPage = WxPage.CHAT,
        )
        assertEquals(
            "运行期静默续期成功不得重置导航栈",
            SessionNavAction.Stay,
            action,
        )
    }

    /** 转移 3：Restored → Rejected（续期失败）→ 去 LOGIN 且透传 reason。 */
    @Test
    fun restored_to_rejected_navigates_to_login_and_passes_reason() {
        val reason = "登录已过期，请重新登录"
        val action = decideSessionNavigation(
            previous = restoredV1,
            current = SessionRestoreState.Rejected(reason),
            currentPage = WxPage.CHAT,
        )
        assertTrue("续期失败应回登录页", action is SessionNavAction.ResetTo)
        val reset = action as SessionNavAction.ResetTo
        assertEquals(WxPage.LOGIN, reset.page)
        assertEquals("必须透传失败原因供登录页提示", reason, reset.reason)
    }

    /** 转移 4：Restored → LoggedOut → 去 LOGIN。 */
    @Test
    fun restored_to_logged_out_navigates_to_login() {
        val action = decideSessionNavigation(
            previous = restoredV1,
            current = SessionRestoreState.LoggedOut,
            currentPage = WxPage.CHAT,
        )
        assertTrue("退出登录应回登录页", action is SessionNavAction.ResetTo)
        assertEquals(
            WxPage.LOGIN,
            (action as SessionNavAction.ResetTo).page,
        )
    }
}
