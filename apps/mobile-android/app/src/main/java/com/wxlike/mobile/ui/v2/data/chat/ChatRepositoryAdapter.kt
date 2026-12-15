package com.wxlike.mobile.ui.v2.data.chat

import android.net.Uri
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatHistoryPage
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage
import com.wxlike.mobile.ui.v2.domain.chat.ChatRepository
import com.wxlike.mobile.ui.v2.domain.chat.ChatSendResult

/**
 * 聊天线 domain 仓库的 UI 层适配入口（A-1 试点模板）。
 *
 * 本类位于 `ui/v2/data/chat`，**不 import uniffi**：它只把 domain 接口调用委托给
 * [CoreRepository] 的 chat 投影方法（`chat*`），FFI ↔ domain 映射全部在 data 层
 * `com.wxlike.mobile.data.chat.ChatMappers` 完成。UI（chat/ChatPageScreen / ChatsPage / 旧 ChatScreen）
 * 只依赖 [ChatRepository] 接口与 `ui.v2.domain.chat.*` 模型。
 *
 * 构造方式：UI 已持有 `CoreRepository`（LocalWxRepository / 导航参数），用
 * `remember(repository) { ChatRepositoryAdapter(repository) }` 派生即可，无需改导航/DI。
 */
class ChatRepositoryAdapter(
    private val core: CoreRepository,
) : ChatRepository {

    override suspend fun conversations(): List<ChatConversation> = core.chatConversations()

    override suspend fun history(conv: String, beforeSeq: Long, limit: Long): ChatHistoryPage =
        core.chatHistory(conv, beforeSeq, limit)

    override suspend fun markRead(conv: String, uptoSeq: Long) = core.chatMarkRead(conv, uptoSeq)

    override suspend fun sendText(conv: String, text: String): ChatSendResult =
        core.chatSendText(conv, text)

    override suspend fun sendTextReply(conv: String, text: String, quoteOf: String): ChatSendResult =
        core.chatSendTextReply(conv, text, quoteOf)

    override suspend fun sendImage(
        conv: String,
        uri: String,
        text: String,
        onProgress: (uploaded: Long, total: Long) -> Unit,
        mime: String?,
        idempotencyKey: String?,
    ): ChatSendResult =
        // domain 层用纯 Kotlin String 承载 content:// URI；这里解析回 Uri 交给 data 层 ContentResolver。
        core.chatSendImage(
            conv = conv,
            uri = Uri.parse(uri),
            text = text,
            onProgress = onProgress,
            mime = mime,
            idempotencyKey = idempotencyKey,
        )

    override suspend fun forwardMessage(fromConv: String, toConv: String, msgId: String) =
        core.chatForwardMessage(fromConv, toConv, msgId)

    override suspend fun recallMessage(conv: String, msgId: String) =
        core.chatRecallMessage(conv, msgId)

    override suspend fun favoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    ) = core.chatFavoriteMessage(
        sourceConv, sourceMsgId, kind, text, mediaId, sender, sentAtMs, snapshotLabel,
    )

    override suspend fun searchMessages(q: String, limit: Long): List<ChatMessage> =
        core.chatSearchMessages(q, limit)

    override suspend fun retryOutbox(taskId: String) = core.chatRetryOutbox(taskId)

    override suspend fun mediaBytes(mediaId: String, thumb: Boolean): ByteArray =
        core.chatMediaBytes(mediaId, thumb)
}
