package com.wxlike.mobile.ui.v2.pages.contacts

import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadEvent
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadMachine
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 核心链路④群聊（含建群改名）：
 *  - 群列表读链路走 RepositoryLoadMachine（真实 conversations() 过滤 group）；
 *  - 建群/改名在当前移动端 FFI 无导出，[GroupManagePolicy] 必须显式 NOT_IMPLEMENTED 降级，
 *    禁止假成功/假 toast。
 */
class GroupLinkStateMachineTest {

    private val machine = RepositoryLoadMachine

    @Test
    fun groupList_success_content() {
        val state = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadSucceeded(listOf("group-conv-1")),
        )
        assertTrue(state is RepositoryLoadState.Content)
        assertEquals(listOf("group-conv-1"), (state as RepositoryLoadState.Content).items)
    }

    @Test
    fun groupList_empty_entersEmpty() {
        assertEquals(
            RepositoryLoadState.Empty,
            machine.reduce(machine.initial<String>(), RepositoryLoadEvent.LoadSucceeded(emptyList())),
        )
    }

    @Test
    fun groupList_failure_code_andRetry() {
        val failed = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadFailed("OFFLINE", "群列表加载失败"),
        )
        assertEquals("OFFLINE", (failed as RepositoryLoadState.Error).code)
        val recovered = machine.reduce(
            machine.reduce(failed, RepositoryLoadEvent.RetryRequested),
            RepositoryLoadEvent.LoadSucceeded(listOf("g1")),
        )
        assertTrue(recovered is RepositoryLoadState.Content)
    }

    @Test
    fun createGroup_isHonestUnavailable_withFeatureAndReason() {
        assertFalse(GroupManagePolicy.isSupported(GroupManagePolicy.GroupManageAction.CREATE_GROUP))
        val reason = GroupManagePolicy.unavailableReason(GroupManagePolicy.GroupManageAction.CREATE_GROUP)
        assertEquals("NOT_IMPLEMENTED", reason.code)
        assertEquals("创建群聊", reason.feature)
        assertTrue(reason.reason.contains("group.create") || reason.reason.contains("FFI"))
    }

    @Test
    fun renameGroup_isHonestUnavailable_withFeatureAndReason() {
        assertFalse(GroupManagePolicy.isSupported(GroupManagePolicy.GroupManageAction.RENAME_GROUP))
        val reason = GroupManagePolicy.unavailableReason(GroupManagePolicy.GroupManageAction.RENAME_GROUP)
        assertEquals("NOT_IMPLEMENTED", reason.code)
        assertEquals("修改群名称", reason.feature)
        assertTrue(reason.reason.contains("group.rename") || reason.reason.contains("FFI"))
    }
}
