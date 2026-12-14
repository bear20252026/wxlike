package com.wxlike.mobile.ui.v2.pages.chat

import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadEvent
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadMachine
import com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 核心链路②单聊收发：历史消息读状态机 + 发送写状态机。
 * 历史由 ChatPageScreen 经 CoreRepository.history() 拉取；发送经 sendText 持久 outbox。
 */
class ChatLinkStateMachineTest {

    private val load = RepositoryLoadMachine

    @Test
    fun history_success_nonEmpty_content() {
        val state = load.reduce(
            load.initial<String>(),
            RepositoryLoadEvent.LoadSucceeded(listOf("m1", "m2")),
        )
        assertTrue(state is RepositoryLoadState.Content)
        assertEquals(2, (state as RepositoryLoadState.Content).items.size)
    }

    @Test
    fun history_empty_entersEmpty() {
        assertEquals(
            RepositoryLoadState.Empty,
            load.reduce(load.initial<String>(), RepositoryLoadEvent.LoadSucceeded(emptyList())),
        )
    }

    @Test
    fun history_failure_carriesCode_andRetryRecovers() {
        val failed = load.reduce(
            load.initial<String>(),
            RepositoryLoadEvent.LoadFailed("OFFLINE", "历史拉取失败"),
        )
        assertTrue(failed is RepositoryLoadState.Error)
        val retrying = load.reduce(failed, RepositoryLoadEvent.RetryRequested)
        assertEquals(RepositoryLoadState.Loading, retrying)
        val recovered = load.reduce(retrying, RepositoryLoadEvent.LoadSucceeded(listOf("m1")))
        assertTrue(recovered is RepositoryLoadState.Content)
    }

    @Test
    fun send_idleToSendingToSent() {
        var state = ChatSendMachine.initial()
        assertEquals(ChatSendState.Idle, state)
        state = ChatSendMachine.reduce(state, ChatSendEvent.SendStarted)
        assertEquals(ChatSendState.Sending, state)
        state = ChatSendMachine.reduce(state, ChatSendEvent.SendSucceeded("msg-1"))
        assertEquals("msg-1", (state as ChatSendState.Sent).messageId)
    }

    @Test
    fun send_failure_carriesCode_andRetrySucceeds() {
        var state: ChatSendState = ChatSendMachine.reduce(
            ChatSendMachine.initial(),
            ChatSendEvent.SendStarted,
        )
        state = ChatSendMachine.reduce(
            state,
            ChatSendEvent.SendFailed("OFFLINE", "发送失败", retriable = true),
        )
        assertTrue(state is ChatSendState.Failed)
        assertEquals("OFFLINE", (state as ChatSendState.Failed).code)

        state = ChatSendMachine.reduce(state, ChatSendEvent.RetryRequested)
        assertEquals(ChatSendState.Sending, state)
        state = ChatSendMachine.reduce(state, ChatSendEvent.SendSucceeded("msg-2"))
        assertTrue(state is ChatSendState.Sent)
    }
}
