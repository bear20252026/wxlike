package com.wxlike.mobile.data.chat

import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.data.session.SessionExecutor
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatHistoryPage
import com.wxlike.mobile.ui.v2.domain.chat.ChatSendResult
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage as ChatMessageDomain
import uniffi.wxlike_ffi.ChatMessage
import uniffi.wxlike_ffi.ConversationList
import uniffi.wxlike_ffi.FfiFavoriteResult
import uniffi.wxlike_ffi.FfiForwardResult
import uniffi.wxlike_ffi.FfiRecallResult
import uniffi.wxlike_ffi.MessagePage
import uniffi.wxlike_ffi.SendOutcome
import uniffi.wxlike_ffi.UnreadState
import java.util.UUID

/**
 * 聊天域仓库（issue #528 Batch C2）：会话 / 消息 / 已读 / 撤回 / 转发 / 收藏 / 搜索及其
 * domain 投影（A-1）。
 *
 * 401 读重试统一走构造注入的 [SessionExecutor]；写操作（发送 / 撤回 / 转发 / 收藏）不重试，
 * 避免重复副作用。媒体分片上传 / 语音在 `data.media.MediaRepository`，outbox 重试在
 * `data.account.AccountRepository`，跨域投影由薄门面 `CoreRepository` 组合。
 */
class ChatRepository(
    private val wxlike: WxlikeCore,
    private val sessionExecutor: SessionExecutor,
) {
    suspend fun conversations(): ConversationList =
        sessionExecutor.withSessionRetry { wxlike.conversations() }

    suspend fun history(conv: String, beforeSeq: Long, limit: Long = 30): MessagePage =
        sessionExecutor.withSessionRetry { wxlike.history(conv, beforeSeq, limit) }

    suspend fun markRead(conv: String, uptoSeq: Long = 0L): UnreadState =
        wxlike.markRead(conv, uptoSeq)

    suspend fun unread(conv: String): UnreadState =
        sessionExecutor.withSessionRetry { wxlike.unread(conv) }

    suspend fun sendText(conv: String, text: String): SendOutcome =
        wxlike.sendText(conv, text)

    /** 回复文本消息（quoteOf 为被引消息 id）；幂等键每次发送生成，outbox 重试复用。 */
    suspend fun sendTextReply(conv: String, text: String, quoteOf: String): SendOutcome =
        wxlike.sendTextReply(conv, text, quoteOf, UUID.randomUUID().toString())

    /** 转发消息到目标会话。 */
    suspend fun forwardMessage(
        fromConv: String,
        toConv: String,
        msgId: String,
    ): FfiForwardResult = wxlike.forwardMessage(fromConv, toConv, msgId, UUID.randomUUID().toString())

    /** 撤回本人消息（UI 先确认）。 */
    suspend fun recallMessage(conv: String, msgId: String): FfiRecallResult =
        wxlike.recallMessage(conv, msgId)

    /** 收藏消息快照。 */
    suspend fun favoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    ): FfiFavoriteResult = wxlike.favoriteMessage(
        sourceConv, sourceMsgId, kind, text, mediaId, sender, sentAtMs, snapshotLabel,
    )

    /** 全局搜索；会话内过滤由 UI 按 [ChatMessage.conv] 做（服务端不接受 conv 范围参数）。 */
    suspend fun searchMessages(q: String, limit: Long = 50L): List<ChatMessage> =
        sessionExecutor.withSessionRetry { wxlike.searchMessages(q, limit) }

    // ---------------------------------------------------------------- chat-domain projections (A-1)

    /** 会话列表 domain 投影（conversations() → List<ChatConversation>）。 */
    suspend fun chatConversations(): List<ChatConversation> =
        conversations().conversations.map { it.toChatConversation() }

    /** 历史消息 domain 投影（history() → ChatHistoryPage）。 */
    suspend fun chatHistory(conv: String, beforeSeq: Long, limit: Long = 30L): ChatHistoryPage =
        history(conv, beforeSeq, limit).toChatHistoryPage()

    /** 上报已读（丢弃 FFI UnreadState 回执；UI 不读）。 */
    suspend fun chatMarkRead(conv: String, uptoSeq: Long = 0L) {
        markRead(conv, uptoSeq)
    }

    /** 发送文本 domain 投影。 */
    suspend fun chatSendText(conv: String, text: String): ChatSendResult =
        sendText(conv, text).toChatSendResult()

    /** 回复文本 domain 投影。 */
    suspend fun chatSendTextReply(conv: String, text: String, quoteOf: String): ChatSendResult =
        sendTextReply(conv, text, quoteOf).toChatSendResult()

    /** 转发消息（FFI 回执 UI 不读，返回 Unit）。 */
    suspend fun chatForwardMessage(fromConv: String, toConv: String, msgId: String) {
        forwardMessage(fromConv, toConv, msgId)
    }

    /** 撤回消息（FFI 回执 UI 不读，返回 Unit）。 */
    suspend fun chatRecallMessage(conv: String, msgId: String) {
        recallMessage(conv, msgId)
    }

    /** 收藏消息快照（FFI 回执 UI 不读，返回 Unit）。 */
    suspend fun chatFavoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    ) {
        favoriteMessage(sourceConv, sourceMsgId, kind, text, mediaId, sender, sentAtMs, snapshotLabel)
    }

    /** 全局消息搜索 domain 投影（会话内过滤由 UI 按 conv 做，服务端不接受 conv 范围参数）。 */
    suspend fun chatSearchMessages(q: String, limit: Long = 50L): List<ChatMessageDomain> =
        searchMessages(q, limit).map { it.toDomain() }
}
