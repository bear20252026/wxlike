package com.wxlike.mobile.ui.v2.domain.chat

/**
 * 聊天线领域仓库接口（A-1 试点模板）。
 *
 * UI（chat/ChatPageScreen / ChatsPage / 旧 ChatScreen）只依赖本接口与 [ChatModels] 中的值类型，
 * 不 import 任何 `uniffi` 类型。实现位于 `ui/v2/data/chat/ChatRepositoryAdapter`
 * （FFI-free 适配层），它委托 `com.wxlike.mobile.data.CoreRepository` 的 chat 投影方法；
 * FFI ↔ domain 映射在 `com.wxlike.mobile.data.chat.ChatMappers`（data 层允许 import FFI）。
 *
 * 约定：
 * - 所有方法均为 suspend（底层 FFI 为阻塞 IO，由 data 层切到 Dispatchers.IO）。
 * - 失败原样抛出 `com.wxlike.mobile.core.CoreFailure`（或异常），UI 落真实错误态，不造假成功。
 * - 发送状态真相在 Rust 持久 outbox；本接口不维护第二套发送队列。
 */
interface ChatRepository {

    /** 会话列表（真实 conv.list；无演示数据）。 */
    suspend fun conversations(): List<ChatConversation>

    /** 拉取一页历史消息；[beforeSeq]=0 表示最新一页，[limit] 默认 30。 */
    suspend fun history(conv: String, beforeSeq: Long, limit: Long = 30L): ChatHistoryPage

    /** 上报已读；[uptoSeq] 默认 0（服务端按会话最新位点处理）。 */
    suspend fun markRead(conv: String, uptoSeq: Long = 0L)

    /** 发送文本消息；返回持久 outbox 发送结果（PENDING/SENT/FAILED）。 */
    suspend fun sendText(conv: String, text: String): ChatSendResult

    /** 回复文本消息（quoteOf 为被引消息 msg_id）。 */
    suspend fun sendTextReply(conv: String, text: String, quoteOf: String): ChatSendResult

    /**
     * 发送图片：data 层完成 选图→SHA-256→分片上传→complete→sendImage 编排。
     *
     * @param uri 选图 content:// URI 的字符串形式（domain 层保持纯 Kotlin，不依赖 Android Uri）；
     *   适配层解析回 Uri 交给 data 层 ContentResolver。
     * @param onProgress 仅回传服务端分片回执确认过的 `(uploaded,total)` 字节偏移。
     * @param mime 显式 MIME；缺省由 data 层按 URI 查询。
     * @param idempotencyKey 显式幂等键（同时作为 outbox task_id）；缺省由 data 层生成。
     */
    suspend fun sendImage(
        conv: String,
        uri: String,
        text: String = "",
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        mime: String? = null,
        idempotencyKey: String? = null,
    ): ChatSendResult

    /** 转发消息到目标会话（服务端在目标会话落一条转发消息）；结果回执 UI 不读，故返回 Unit。 */
    suspend fun forwardMessage(fromConv: String, toConv: String, msgId: String)

    /** 撤回本人消息（UI 须先弹确认；服务端强制作者鉴权与时间窗）。 */
    suspend fun recallMessage(conv: String, msgId: String)

    /** 收藏一条聊天消息快照到收藏域。 */
    suspend fun favoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    )

    /** 全局消息搜索；会话内过滤由 UI 按 [ChatMessage.conv] 做（服务端不接受 conv 范围参数）。 */
    suspend fun searchMessages(q: String, limit: Long = 50L): List<ChatMessage>

    /** 重试持久 outbox 任务（复用同一 task_id=幂等键）；回执 UI 不读，返回 Unit。 */
    suspend fun retryOutbox(taskId: String)

    /** 取媒体字节（图片气泡缩略图等）；[thumb]=true 取缩略图。 */
    suspend fun mediaBytes(mediaId: String, thumb: Boolean = false): ByteArray
}
