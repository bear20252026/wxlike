package com.wxlike.mobile.ui.v2.pages

import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadEvent
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadMachine
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 核心链路①会话列表：Repository 加载状态机迁移（成功/空/失败/重试）。
 * 真实数据由 ChatsPage 经 CoreRepository.conversations() 拉取，本测试锁定纯状态迁移。
 */
class ChatsListLoadStateMachineTest {

    private val machine = RepositoryLoadMachine

    @Test
    fun initial_isLoading() {
        assertEquals(RepositoryLoadState.Loading, machine.initial<String>())
    }

    @Test
    fun loadSucceeded_nonEmpty_entersContent() {
        val next = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadSucceeded(listOf("conv-1", "conv-2")),
        )
        assertTrue(next is RepositoryLoadState.Content)
        assertEquals(listOf("conv-1", "conv-2"), (next as RepositoryLoadState.Content).items)
    }

    @Test
    fun loadSucceeded_empty_entersEmpty() {
        val next = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadSucceeded(emptyList()),
        )
        assertEquals(RepositoryLoadState.Empty, next)
    }

    @Test
    fun loadFailed_carriesRealCodeAndRetriable() {
        val next = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadFailed(code = "OFFLINE", message = "网络不可达", retriable = true),
        )
        assertTrue(next is RepositoryLoadState.Error)
        val error = next as RepositoryLoadState.Error
        assertEquals("OFFLINE", error.code)
        assertEquals("网络不可达", error.message)
        assertTrue(error.retriable)
    }

    @Test
    fun retry_fromError_returnsLoadingThenContent() {
        val failed = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadFailed("TIMEOUT", "超时"),
        )
        val retrying = machine.reduce(failed, RepositoryLoadEvent.RetryRequested)
        assertEquals(RepositoryLoadState.Loading, retrying)
        val ok = machine.reduce(retrying, RepositoryLoadEvent.LoadSucceeded(listOf("conv-9")))
        assertTrue(ok is RepositoryLoadState.Content)
    }

    @Test
    fun retry_fromContent_refreshesToLoading() {
        val content = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadSucceeded(listOf("conv-1")),
        )
        assertEquals(RepositoryLoadState.Loading, machine.reduce(content, RepositoryLoadEvent.RetryRequested))
    }

    @Test
    fun unauthorizedFailure_isNotRetriable() {
        val next = machine.reduce(
            machine.initial<String>(),
            RepositoryLoadEvent.LoadFailed("UNAUTHORIZED", "token 过期", retriable = false),
        )
        assertEquals(false, (next as RepositoryLoadState.Error).retriable)
    }
}
