package com.wxlike.mobile.ui.v2.pages.chat

import android.content.Context
import android.net.Uri
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.snapshots.SnapshotStateList
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.EmojiTokenLogic
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.data.chat.ChatRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatOutboxState
import com.wxlike.mobile.ui.v2.pages.money.MoneyFormat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * 聊天页动作编排（B-1 拆分）：把原 `ChatPage` 组合函数内的本地处理函数收口到一处。
 *
 * 这里只做 Compose/协程/仓库接线与状态写回；**纯判定与归并规则一律调用 [ChatLogic.kt]**，
 * 不在此重复实现。所有可见文案、状态迁移、toast 与拆分前聊天合集保持一致。
 */
internal class ChatPageActions(
    private val repo: CoreRepository?,
    private val chatRepo: ChatRepositoryAdapter?,
    private val scope: CoroutineScope,
    private val chatId: String?,
    private val nav: WxNav,
    private val context: Context,
    private val toast: (String) -> Unit,
    private val state: MutableState<ChatPageUiState>,
    private val localBubbles: SnapshotStateList<LocalSentBubble>,
) {
    private var ui: ChatPageUiState
        get() = state.value
        set(value) {
            state.value = value
        }

    fun sendText() {
        val id = chatId ?: return
        val text = ui.input.trim()
        // 草稿表情先转 token，再由纯逻辑层拼成单条 text（连续 token + 文字）；
        // 与 EmojiTokenLogicTest 同一链路：3 个表情只产生一次 sendText / 一个气泡。
        val emojiTokens = ui.draftEmoji.mapNotNull { resId ->
            BuiltInEmoji.token(context, resId).takeIf { it.isNotBlank() }
        }
        val payload = EmojiTokenLogic.composePayload(emojiTokens, text)
        val chat = chatRepo ?: run { toast("未连接本地核心，无法发送"); return }
        if (!canSendText(payload, ui.sending)) return
        val quote = ui.replyTo
        ui = ui.copy(sending = true, sendError = null)
        val newId = ui.localSeq
        ui = ui.copy(localSeq = newId + 1)
        val bubble = LocalSentBubble(
            id = newId,
            key = "local-$newId",
            text = if (quote != null) "回复：$payload" else payload,
            status = 0,
            error = "",
            taskId = "",
        )
        localBubbles.add(bubble)
        scope.launch {
            try {
                // 回复走 sendTextReply（quote_of）；普通文本走 sendText。
                val outcome = if (quote != null && quote.msgId.isNotBlank()) {
                    chat.sendTextReply(id, payload, quote.msgId)
                } else {
                    chat.sendText(id, payload)
                }
                val idx = localBubbles.indexOfFirst { it.id == bubble.id }
                if (outcome.state == ChatOutboxState.FAILED) {
                    if (idx >= 0) {
                        localBubbles[idx] = bubble.copy(
                            status = 2,
                            error = outcome.error.ifBlank { "发送失败" },
                            taskId = outcome.taskId,
                        )
                    }
                    ui = ui.copy(sendError = outcome.error.ifBlank { "发送失败" })
                } else {
                    if (idx >= 0) localBubbles[idx] = bubble.copy(status = 1, taskId = outcome.taskId)
                    ui = ui.copy(
                        input = "",
                        draftEmoji = emptyList(),
                        replyTo = null,
                        refreshKey = ui.refreshKey + 1,
                    )
                    // 持久 outbox：入队不等于服务端已送达，不能写“发送成功”。
                    toast("已加入发送队列")
                }
            } catch (e: Exception) {
                val idx = localBubbles.indexOfFirst { it.id == bubble.id }
                if (idx >= 0) {
                    localBubbles[idx] = bubble.copy(status = 2, error = e.message ?: e.toString())
                }
                ui = ui.copy(sendError = e.message ?: e.toString())
            } finally {
                ui = ui.copy(sending = false)
            }
        }
    }

    fun retryLocal(b: LocalSentBubble) {
        val chat = chatRepo ?: return
        val id = chatId ?: return
        scope.launch {
            try {
                if (retryUsesOutbox(b.taskId)) chat.retryOutbox(b.taskId) else chat.sendText(id, b.text)
                localBubbles.removeAll { it.id == b.id }
                toast("已重新加入发送队列")
                ui = ui.copy(refreshKey = ui.refreshKey + 1)
            } catch (e: Exception) {
                val idx = localBubbles.indexOfFirst { it.id == b.id }
                if (idx >= 0) localBubbles[idx] = b.copy(status = 2, error = e.message ?: e.toString())
            }
        }
    }

    fun sendImageUri(uri: Uri) {
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心，无法发送图片"); return }
        scope.launch {
            ui = ui.copy(sending = true, sendError = null, uploadProgress = 0L, uploadTotal = 0L)
            try {
                // onProgress 只回传服务端分片回执确认过的字节偏移，不做本地估算。
                val outcome = chat.sendImage(id, uri.toString(), onProgress = { uploaded, total ->
                    ui = ui.copy(uploadProgress = uploaded, uploadTotal = total)
                })
                val newId = ui.localSeq
                ui = ui.copy(localSeq = newId + 1)
                if (outcome.state == ChatOutboxState.FAILED) {
                    localBubbles.add(
                        LocalSentBubble(
                            id = newId,
                            key = "local-img-$newId",
                            text = "[图片]",
                            status = 2,
                            error = outcome.error.ifBlank { "发送失败" },
                            taskId = outcome.taskId,
                        ),
                    )
                    toast("图片发送失败：${outcome.error}")
                } else {
                    localBubbles.add(
                        LocalSentBubble(
                            id = newId,
                            key = "local-img-$newId",
                            text = "[图片]",
                            status = 1,
                            error = "",
                            taskId = outcome.taskId,
                        ),
                    )
                    toast("图片已加入发送队列")
                    ui = ui.copy(refreshKey = ui.refreshKey + 1)
                }
            } catch (e: Exception) {
                ui = ui.copy(sendError = e.message ?: e.toString())
                toast("图片发送失败：${e.message}")
            } finally {
                ui = ui.copy(sending = false, uploadProgress = null, uploadTotal = 0L)
            }
        }
    }

    fun refreshOutbox() {
        val r = repo ?: run { toast("未连接本地核心"); return }
        scope.launch {
            runCatching { r.outboxStatus() }
                .onSuccess {
                    ui = ui.copy(outboxInfo = it.toString())
                    toast("发送队列：${ui.outboxInfo}")
                }
                .onFailure { toast("队列状态读取失败：${it.message}") }
        }
    }

    fun flushOutbox() {
        val r = repo ?: run { toast("未连接本地核心"); return }
        scope.launch {
            runCatching { r.flushOutbox() }
                .onSuccess {
                    toast("已触发发送队列刷新：$it")
                    ui = ui.copy(refreshKey = ui.refreshKey + 1)
                }
                .onFailure { toast("刷新失败：${it.message}") }
        }
    }

    // 长按菜单分发：回复 / 转发 / 撤回 / 收藏。
    fun onMessageAction(action: String, b: ChatBubble) {
        when (action) {
            "reply" -> ui = ui.copy(replyTo = b)
            "forward" -> {
                if (b.msgId.isBlank()) {
                    toast("该消息缺少服务端 msg_id，无法转发")
                    return
                }
                ui = ui.copy(forwardTarget = b, forwardBusy = true)
                scope.launch {
                    val chat = chatRepo
                    if (chat == null) {
                        toast("未连接本地核心，无法转发")
                        ui = ui.copy(forwardBusy = false)
                        return@launch
                    }
                    runCatching { chat.conversations() }
                        .onSuccess { ui = ui.copy(forwardConvs = it) }
                        .onFailure { toast("加载会话失败：${it.message ?: it}") }
                    ui = ui.copy(forwardBusy = false)
                }
            }
            "recall" -> {
                if (b.msgId.isBlank()) {
                    toast("该消息缺少服务端 msg_id，无法撤回")
                    return
                }
                ui = ui.copy(recallTarget = b)
            }
            "favorite" -> {
                if (b.msgId.isBlank()) {
                    toast("该消息缺少服务端 msg_id，无法收藏")
                    return
                }
                ui = ui.copy(favoriteTarget = b)
            }
        }
    }

    fun doForward(targetConv: ChatConversation) {
        val msg = ui.forwardTarget ?: return
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心"); return }
        scope.launch {
            ui = ui.copy(forwardBusy = true)
            try {
                chat.forwardMessage(id, targetConv.conv, msg.msgId)
                toast("已转发到「${targetConv.title.ifBlank { targetConv.conv }}」")
                ui = ui.copy(forwardTarget = null, refreshKey = ui.refreshKey + 1)
            } catch (e: Exception) {
                toast("转发失败：${e.message ?: e}")
            } finally {
                ui = ui.copy(forwardBusy = false)
            }
        }
    }

    fun doRecall() {
        val msg = ui.recallTarget ?: return
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心"); return }
        scope.launch {
            try {
                chat.recallMessage(id, msg.msgId)
                toast("已撤回")
                ui = ui.copy(recallTarget = null, refreshKey = ui.refreshKey + 1)
            } catch (e: Exception) {
                toast("撤回失败：${e.message ?: e}")
            }
        }
    }

    fun doFavorite() {
        val msg = ui.favoriteTarget ?: return
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心"); return }
        scope.launch {
            try {
                chat.favoriteMessage(
                    sourceConv = id,
                    sourceMsgId = msg.msgId,
                    kind = msg.kind,
                    text = msg.text,
                    mediaId = msg.mediaId,
                    sender = msg.sender.orEmpty(),
                    sentAtMs = msg.sentAtMs,
                    // 收藏列表标签是纯文本：先降级 token 再截断，避免 take(40) 切断 [emoji:0xx] 留下残片。
                    snapshotLabel = favoriteSnapshotLabel(BuiltInEmoji.sanitizeTokens(msg.text)),
                )
                toast("已收藏")
                ui = ui.copy(favoriteTarget = null)
            } catch (e: Exception) {
                toast("收藏失败：${e.message ?: e}")
            }
        }
    }

    fun runSearch() {
        val q = ui.searchQuery.trim()
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心"); return }
        if (q.isEmpty() || ui.searchLoading) return
        scope.launch {
            ui = ui.copy(searchLoading = true)
            try {
                // 服务端 /api/search/messages 为全局跨会话搜索，不接受 conv 范围参数；
                // 会话内过滤在客户端按 ChatMessage.conv 做。
                val all = chat.searchMessages(q, 50L)
                ui = ui.copy(searchResults = filterMessagesByConv(all, id))
            } catch (e: Exception) {
                toast("搜索失败：${e.message ?: e}")
            } finally {
                ui = ui.copy(searchLoading = false)
            }
        }
    }

    // 附件面板动作：相册走真实图片分片发送；其余域无 FFI/服务端通道，点击只给原因，不做假成功。
    fun onAttachPick(label: String, launchAlbum: () -> Unit) {
        ui = ui.copy(showAttach = false)
        when (label) {
            "相册" -> launchAlbum()
            "拍摄", "位置", "个人名片", "文件", "音乐" ->
                attachUnavailableReason(label)?.let { toast(it) }
            "收藏" -> nav.push(WxDestination.Favorites)
            "转账" -> {
                if (ui.realGroup) {
                    toast(groupTransferBlockedReason())
                } else {
                    val peer = MoneyFormat.peerUserIdFromConv(chatId, ui.userId)
                    if (peer.isNullOrBlank()) {
                        toast("无法从当前会话解析收款人，请从好友资料页点「转账」发起")
                    } else {
                        nav.push(WxDestination.Transfer(peer))
                    }
                }
            }
            // 红包：绑定当前会话 id 进入发红包流程（群成员校验由服务端执行）。
            "红包" -> {
                val cid = chatId
                if (cid.isNullOrBlank()) {
                    toast("请先进入具体会话再发红包")
                } else {
                    nav.push(WxDestination.RedPacket(conversationId = cid))
                }
            }
            else -> toast("$label 未接入")
        }
    }
}
