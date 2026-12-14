package com.wxlike.mobile.ui.v2.pages.chat

/**
 * 单聊「发送消息」写操作状态机（纯 Kotlin，JVM 可测）。
 *
 * 与历史加载的 [com.wxlike.mobile.ui.v2.domain.common.RepositoryLoadMachine] 配对：
 * 历史是读链路，发送是写链路。发送失败必须落到 [ChatSendState.Failed] 并携带真实错误码、
 * 可重试标记，由 UI 渲染失败气泡 + 重试，禁止假 toast 假装发送成功。
 */
sealed interface ChatSendState {
    data object Idle : ChatSendState
    data object Sending : ChatSendState
    data class Sent(val messageId: String) : ChatSendState
    data class Failed(
        val code: String,
        val message: String,
        val retriable: Boolean = true,
    ) : ChatSendState
}

sealed interface ChatSendEvent {
    data object SendStarted : ChatSendEvent
    data class SendSucceeded(val messageId: String) : ChatSendEvent
    data class SendFailed(
        val code: String,
        val message: String,
        val retriable: Boolean = true,
    ) : ChatSendEvent
    data object RetryRequested : ChatSendEvent
}

object ChatSendMachine {

    fun initial(): ChatSendState = ChatSendState.Idle

    fun reduce(state: ChatSendState, event: ChatSendEvent): ChatSendState = when (event) {
        is ChatSendEvent.SendStarted,
        ChatSendEvent.RetryRequested -> ChatSendState.Sending

        is ChatSendEvent.SendSucceeded -> ChatSendState.Sent(event.messageId)

        is ChatSendEvent.SendFailed -> ChatSendState.Failed(
            code = event.code,
            message = event.message,
            retriable = event.retriable,
        )
    }
}
