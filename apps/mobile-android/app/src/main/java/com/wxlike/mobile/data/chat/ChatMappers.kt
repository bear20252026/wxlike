package com.wxlike.mobile.data.chat

import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatHistoryPage
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage
import com.wxlike.mobile.ui.v2.domain.chat.ChatOutboxState
import com.wxlike.mobile.ui.v2.domain.chat.ChatSendResult
import com.wxlike.mobile.ui.v2.domain.chat.MediaUploadSession
import uniffi.wxlike_ffi.ChatMessage as FfiChatMessage
import uniffi.wxlike_ffi.ConversationRow
import uniffi.wxlike_ffi.FfiMediaUploadSession
import uniffi.wxlike_ffi.MessagePage
import uniffi.wxlike_ffi.OutboxState
import uniffi.wxlike_ffi.SendOutcome

/**
 * 聊天线 FFI → domain 映射（架构边界 D6：只有 data 层允许 import uniffi）。
 *
 * UI 层只消费 `ui.v2.domain.chat.*`；FFI 字段改名/枚举调整只影响本文件。
 * 与既有 `data/mapper/ContactsMappers.kt` 同范式：扩展函数 + 纯投影，不做 IO。
 */

/** 会话列表行 → 领域模型；字段原样透传，群判定/预览文案在 domain 的 [ChatConversation] 上。 */
fun ConversationRow.toChatConversation(): ChatConversation = ChatConversation(
    conv = conv,
    kind = kind,
    title = title,
    members = members,
    unread = unread,
    pending = pending,
)

/** FFI 消息 → 领域消息；waveform 保持 Long 列表（UI 侧按需 toInt）。 */
fun FfiChatMessage.toDomain(): ChatMessage = ChatMessage(
    conv = conv,
    seq = seq,
    msgId = msgId,
    sender = sender,
    kind = kind,
    text = text,
    mediaId = mediaId,
    quoteOf = quoteOf,
    sentAtMs = sentAtMs,
    withdrawn = withdrawn,
    mine = mine,
    durationMs = durationMs,
    waveform = waveform,
)

/** 历史分页 → 领域分页。 */
fun MessagePage.toChatHistoryPage(): ChatHistoryPage = ChatHistoryPage(
    messages = messages.map { it.toDomain() },
    nextBeforeSeq = nextBeforeSeq,
    fromCache = fromCache,
)

/** 发送结果 → 领域发送结果；状态枚举一一映射，FAILED 不伪装成功。 */
fun SendOutcome.toChatSendResult(): ChatSendResult = ChatSendResult(
    taskId = taskId,
    state = state.toChatOutboxState(),
    msgId = msgId,
    error = error,
)

/** FFI outbox 状态 → 领域枚举（穷尽映射，新增 FFI 枚举值时编译期提醒补全）。 */
fun OutboxState.toChatOutboxState(): ChatOutboxState = when (this) {
    OutboxState.PENDING -> ChatOutboxState.PENDING
    OutboxState.SENT -> ChatOutboxState.SENT
    OutboxState.FAILED -> ChatOutboxState.FAILED
}

/** 媒体上传会话 → 领域模型（当前上传编排内聚在 CoreRepository，模型先为 A-2/A-3 预留）。 */
fun FfiMediaUploadSession.toMediaUploadSession(): MediaUploadSession = MediaUploadSession(
    uploadId = uploadId,
    purpose = purpose,
    name = name,
    size = size,
    mime = mime,
    partSize = partSize,
)
