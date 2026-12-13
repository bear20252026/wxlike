package com.wxlike.mobile.ui.v2.domain.chat

/**
 * 聊天线领域模型（A-1 试点，架构边界 D6）。
 *
 * 本包只放 Kotlin 值类型与纯逻辑，**禁止 import uniffi**：FFI 记录（ChatMessage /
 * ConversationRow / SendOutcome / OutboxState …）只允许出现在 `com.wxlike.mobile.data`
 * 数据层，由 `data/chat/ChatMappers.kt` 投影成本文件的稳定模型。UI（chat/ChatPageScreen / ChatsPage /
 * 旧 ChatScreen）只依赖这里的类型与 [ChatRepository] 接口，FFI 字段改名只影响 mapper。
 *
 * 命名与 FFI 简单名刻意保持一致（如 [ChatMessage]），降低 UI 迁移 diff；包不同，不冲突。
 */

/** 会话列表一行（来源 `ChatRepository.conversations()` → FFI ConversationRow）。 */
data class ChatConversation(
    /** 会话 id（conv），也是跳转聊天页的 key。 */
    val conv: String,
    /** 服务端会话类型：direct / group（原样透传，群判定见 [isGroup]）。 */
    val kind: String,
    val title: String,
    val members: Long,
    /** 未读数；服务端查询失败为 -1，UI 不得当成 0。 */
    val unread: Long,
    /** 本会话 outbox 待发/失败条数。 */
    val pending: Long,
) {
    /**
     * 群判定（与旧 ChatsPage.toChatItem 完全一致）：kind 含 group（忽略大小写）或成员 > 2。
     * 纯逻辑，便于 JVM 单测。
     */
    val isGroup: Boolean
        get() = kind.contains("group", ignoreCase = true) || members > 2

    /**
     * 会话列表预览文案（与旧 ChatsPage.toChatItem 完全一致，不编造消息内容）：
     * 1. 有待发条数 → 「发送队列 N 条待发」；
     * 2. 群聊 → 「群聊 · N 人」；
     * 3. 其余 → 「单聊」。
     */
    fun previewText(): String = when {
        pending > 0L -> "发送队列 $pending 条待发"
        isGroup -> "群聊 · $members 人"
        else -> "单聊"
    }
}

/** 聊天消息（来源 `ChatRepository.history/searchMessages` → FFI ChatMessage）。 */
data class ChatMessage(
    val conv: String,
    val seq: Long,
    val msgId: String,
    val sender: String,
    /** text / image / system / recall / transfer / redpacket / voice … */
    val kind: String,
    val text: String,
    val mediaId: String,
    /** 被引用消息 msg_id；非回复为空串。 */
    val quoteOf: String,
    val sentAtMs: Long,
    val withdrawn: Boolean,
    /** 发送者是否当前登录用户（Rust 权威判定）。 */
    val mine: Boolean,
    val durationMs: Long,
    /** 语音波形，恰好 40 格 0..100；非语音为空。 */
    val waveform: List<Long>,
)

/** 历史消息分页（来源 `ChatRepository.history` → FFI MessagePage）。 */
data class ChatHistoryPage(
    val messages: List<ChatMessage>,
    /** 往前翻页游标；没有更多时为 -1。 */
    val nextBeforeSeq: Long,
    /** 是否来自本地缓存（UI 不据此声称“最新”）。 */
    val fromCache: Boolean = false,
)

/**
 * 发送/outbox 状态（来源 FFI OutboxState）。
 * 与 FFI 枚举一一对应，UI 不再直接引用 `uniffi...OutboxState`。
 */
enum class ChatOutboxState {
    /** 还没发出去，或在退避重试中。 */
    PENDING,

    /** 已被服务端确认发送。 */
    SENT,

    /** 不再自动重试（服务端明确拒绝或尝试次数用尽）。 */
    FAILED,
}

/** 发送动作结果（来源 FFI SendOutcome）。失败不返回假成功：[state]=FAILED 时 [error] 可展示。 */
data class ChatSendResult(
    val taskId: String,
    val state: ChatOutboxState,
    /** 服务端分配的 msg_id；未发出为空串。 */
    val msgId: String,
    /** 失败原因；成功为空串。 */
    val error: String,
)

/**
 * 媒体分片上传会话（来源 FFI FfiMediaUploadSession）。
 * 当前图片/语音上传编排内聚在 data 层 `CoreRepository.sendImage/sendVoiceFile`，
 * 本模型先作为稳定契约预留，供 A-2/A-3 把上传进度/续传接口下沉到 domain 时直接使用。
 */
data class MediaUploadSession(
    val uploadId: String,
    val purpose: String,
    val name: String,
    val size: Long,
    val mime: String,
    /** 服务端建议分片大小（字节）；未给为 0。 */
    val partSize: Long,
)
