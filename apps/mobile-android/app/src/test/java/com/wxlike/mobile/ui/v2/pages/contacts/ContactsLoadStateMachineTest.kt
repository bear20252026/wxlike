package com.wxlike.mobile.ui.v2.pages.contacts

import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadEvent
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadMachine
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 核心链路③通讯录：好友列表加载状态机迁移（成功/空/失败/重试）。
 * 真实数据由 ContactsHomeScreen 经 CoreRepository.contactFriends() 拉取。
 */
class ContactsLoadStateMachineTest {

    private val machine = RepositoryLoadMachine

    @Test
    fun friends_success_content() {
        val state = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadSucceeded(listOf("wxid-a", "wxid-b")),
        )
        assertTrue(state is RepositoryLoadState.Content)
        assertEquals(2, (state as RepositoryLoadState.Content).items.size)
    }

    @Test
    fun friends_empty_entersEmpty() {
        assertEquals(
            RepositoryLoadState.Empty,
            machine.reduce(machine.initial<String>(), RepositoryLoadEvent.LoadSucceeded(emptyList())),
        )
    }

    @Test
    fun friends_failure_showsRealCode_andRetryRecovers() {
        val failed = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadFailed("PERMISSION_DENIED", "无权限", retriable = false),
        )
        val error = failed as RepositoryLoadState.Error
        assertEquals("PERMISSION_DENIED", error.code)
        assertEquals(false, error.retriable)

        val retrying = machine.reduce(failed, RepositoryLoadEvent.RetryRequested)
        assertEquals(RepositoryLoadState.Loading, retrying)
        val ok = machine.reduce(retrying, RepositoryLoadEvent.LoadSucceeded(listOf("wxid-a")))
        assertTrue(ok is RepositoryLoadState.Content)
    }

    @Test
    fun retry_afterOfflineFailure_isRetriable() {
        val failed = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadFailed("OFFLINE", "网络不可达"),
        )
        assertTrue((failed as RepositoryLoadState.Error).retriable)
    }
}
