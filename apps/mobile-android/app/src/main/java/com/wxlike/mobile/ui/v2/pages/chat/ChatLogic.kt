package com.wxlike.mobile.ui.v2.pages.chat

import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage

/**
 * 聊天详情页（CHAT）纯 Kotlin 逻辑层（架构债 B-1 拆分）。
 *
 * 边界：本文件**零 `androidx.compose` 依赖、零 `uniffi` import**，只放
 *  - [ChatPageUiState]：聊天页唯一 UiState（页面全部可变 UI 状态的单一归属）；
 *  - 气泡归并、群标题/未读、预览文案、发送/重试/上传判定、会话内过滤、收藏快照等纯函数。
 *
 * 气泡模型 [ChatBubble] / [LocalSentBubble] 与 `toChatBubble` 映射放在 [ChatBubbles.kt]
 * （它们是渲染模型，且映射本身不依赖 Compose）；本文件仅在归并函数里以同包类型引用。
 * 所有输入均为 domain 层稳定模型或基本类型，UI 不直接接触 FFI。
 */

/**
 * 聊天详情页唯一 UiState。
 *
 * 字段与拆分前聊天合集 `ChatPage` 内的 `remember` 状态一一对应（行为保真，不增不减）：
 *  - 会话/历史：[userId] [myName] [realTitle] [realMessages] [realGroup] [realMuted]
 *    [realMembers] [realUnread] [historyError] [loading] [refreshKey]；
 *  - 输入/发送：[input] [draftEmoji] [sending] [sendError] [localSeq]；
 *  - 面板：[showAttach] [showEmoji]；
 *  - 消息操作：[replyTo] [forwardTarget] [forwardConvs] [forwardBusy] [recallTarget]
 *    [favoriteTarget] [showSearch] [searchQuery] [searchResults] [searchLoading]；
 *  - 图片上传进度：[uploadProgress] [uploadTotal]；
 *  - outbox 汇总：[outboxInfo]。
 *
 * 本地乐观气泡列表 `localBubbles` 因需原地增删改（`SnapshotStateList`），作为 Compose
 * 可变集合留在 Screen 层，但其归并/清理规则全部收口到本文件纯函数，不另立 UiState。
 */
internal data class ChatPageUiState(
    // 会话 / 历史
    val userId: String? = null,
    val myName: String = "",
    val realTitle: String? = null,
    val realMessages: List<ChatMessage>? = null,
    val realGroup: Boolean = false,
    val realMuted: Boolean = false,
    val realMembers: Int = 0,
    val realUnread: Int = 0,
    val historyError: String? = null,
    val loading: Boolean = false,
    val refreshKey: Int = 0,
    // 输入 / 发送
    val input: String = "",
    val draftEmoji: List<Int> = emptyList(),
    val sending: Boolean = false,
    val sendError: String? = null,
    val localSeq: Int = 0,
    // 面板
    val showAttach: Boolean = false,
    val showEmoji: Boolean = false,
    // 消息操作（回复 / 转发 / 撤回 / 收藏 / 会话内搜索）
    val replyTo: ChatBubble? = null,
    val forwardTarget: ChatBubble? = null,
    val forwardConvs: List<ChatConversation> = emptyList(),
    val forwardBusy: Boolean = false,
    val recallTarget: ChatBubble? = null,
    val favoriteTarget: ChatBubble? = null,
    val showSearch: Boolean = false,
    val searchQuery: String = "",
    val searchResults: List<ChatMessage> = emptyList(),
    val searchLoading: Boolean = false,
    // 图片分片上传进度
    val uploadProgress: Long? = null,
    val uploadTotal: Long = 0L,
    // outbox 汇总
    val outboxInfo: String = "",
)

/**
 * 气泡归并（顺序规则，与原 `ChatPage` 内 `buildList` 完全一致）：
 * 先按历史返回顺序加入服务端权威消息（`realMessages` → `ChatMessage.toChatBubble`），
 * 再按本地乐观气泡插入顺序追加 `localBubbles`（`LocalSentBubble.toChatBubble`）。
 *
 * 归并本身不做去重/排序：历史权威返回后，仅“排队中”的本地气泡由
 * [shouldDropQueuedAfterHistory] 判定清理，失败气泡保留以便重试（见 Screen 历史成功分支）。
 *
 * 映射器由调用方传入，使本函数不依赖具体映射实现，便于 JVM 单测直接验证顺序与合并规则。
 */
internal fun mergeChatBubbles(
    realMessages: List<ChatMessage>,
    localBubbles: List<LocalSentBubble>,
    userId: String?,
    realMapper: (ChatMessage, String?) -> ChatBubble,
    localMapper: (LocalSentBubble) -> ChatBubble,
): List<ChatBubble> = buildList {
    realMessages.forEach { add(realMapper(it, userId)) }
    localBubbles.forEach { add(localMapper(it)) }
}

/**
 * 群判定（与原 `ChatPage` conversations 成功分支口径一致）：
 * `kind` 含 group（忽略大小写）或成员数 > 2。
 */
fun computeIsGroup(kind: String?, members: Long): Boolean =
    kind?.contains("group", ignoreCase = true) == true || members > 2

/**
 * 聊天页标题（与原 `groupTitle` 完全一致）：
 * - 群聊：标题缺失/等于 chatId 时回退 chatId；有成员数追加 `(N)`；
 * - 单聊：标题缺失/等于 chatId 时回退 chatId。
 */
fun buildGroupTitle(
    realTitle: String?,
    chatId: String?,
    isGroup: Boolean,
    realMembers: Int,
): String {
    val base = realTitle?.takeIf { it.isNotBlank() && it != chatId } ?: chatId.orEmpty()
    return if (isGroup) {
        if (realMembers > 0) "$base($realMembers)" else base
    } else {
        base
    }
}

/** 群聊未读胶囊文案：仅群聊且未读数 > 0 时返回数字字符串，否则 null（不渲染胶囊）。 */
fun groupUnreadLabel(isGroup: Boolean, realUnread: Int): String? =
    if (isGroup && realUnread > 0) realUnread.toString() else null

/**
 * 回复条预览兜底文案（原 `quote.text` 经 `BuiltInEmoji.displayText` 降级后仍为空时）：
 * 图片消息显示 `[图片]`，其余显示原始 kind。
 */
fun quoteKindFallback(kind: String): String = if (kind == "image") "[图片]" else kind

/** 发送前置判定：payload 非空且当前不在发送中（与原 `sendText` 守卫一致）。 */
fun canSendText(payload: String, sending: Boolean): Boolean =
    payload.isNotEmpty() && !sending

/**
 * 历史权威返回后是否清理该本地气泡：仅“排队中”（status == 1）的本地气泡移除；
 * 失败气泡（status == 2）保留以便用户重试，发送中（0）不在这里处理。
 */
fun shouldDropQueuedAfterHistory(localStatus: Int): Boolean = localStatus == 1

/** 失败本地气泡是否可点击重试：仅失败态（status == 2）。 */
fun canRetryLocal(localStatus: Int): Boolean = localStatus == 2

/** 重试时是否走持久 outbox 重发：已有 taskId（入过队）走 `retryOutbox`，否则重新 `sendText`。 */
fun retryUsesOutbox(taskId: String): Boolean = taskId.isNotBlank()

/** 图片上传进度比例，钳制在 0f..1f（原 `coerceIn(0f, 1f)`）。 */
fun uploadFraction(done: Long, total: Long): Float =
    if (total <= 0L) 0f else (done.toFloat() / total.toFloat()).coerceIn(0f, 1f)

/** 图片上传百分比（整数，原 `upDone * 100 / uploadTotal`）。 */
fun uploadPercent(done: Long, total: Long): Int =
    if (total <= 0L) 0 else (done * 100 / total).toInt()

/** 会话内搜索过滤：服务端全局搜索结果按 `ChatMessage.conv == chatId` 过滤。 */
fun filterMessagesByConv(messages: List<ChatMessage>, chatId: String): List<ChatMessage> =
    messages.filter { it.conv == chatId }

/**
 * 收藏快照标签：先由调用方完成 token 降级（`BuiltInEmoji.sanitizeTokens`），
 * 再截断 40 字，避免把 `[emoji:0xx]` 切成残片（原 `doFavorite` 口径）。
 */
fun favoriteSnapshotLabel(sanitizedText: String): String = sanitizedText.take(40)

/**
 * 附件面板中“无 FFI/服务端通道”动作的诚实缺失说明（原 `onAttachPick` 静态分支）。
 * 返回 null 表示该动作有真实通道（相册/收藏/转账/红包），由 UI 层继续分发。
 * 群聊转账单独由 [groupTransferBlockedReason] 处理。
 */
fun attachUnavailableReason(label: String): String? = when (label) {
    "拍摄" -> "拍摄发送未接入：暂无相机采集入口，可先用「相册」选择图片发送"
    "位置" -> "位置消息暂不可发：服务端 SendBody 尚无 location 枚举与经纬度字段（BLOCKED）"
    "个人名片" -> "名片消息暂不可发：服务端尚无 card 枚举与 userId 字段，FFI 无名片发送方法（BLOCKED）"
    "文件" -> "文件消息暂不可发：服务端 msg.send 仅支持 text/image，文件落库与气泡渲染待服务端扩展（BLOCKED）"
    "音乐" -> "音乐分享暂不可发：无音乐媒体平面与服务端路由（BLOCKED）"
    else -> null
}

/** 群聊转账/群收款在当前服务端仅支持单聊收款人，明确不支持（原 `onAttachPick` 群分支）。 */
fun groupTransferBlockedReason(): String =
    "群聊转账暂不支持：当前转账面向单聊收款人，群收款/群转账待服务端扩展（BLOCKED）"
