package com.wxlike.mobile.ui.v2.pages

import android.graphics.BitmapFactory
import android.net.Uri
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.EmojiTokenLogic
import com.wxlike.mobile.data.model.ContactFriendRequestDetail
import com.wxlike.mobile.data.model.ContactFriendWithProfile
import com.wxlike.mobile.data.model.ContactProfile
import com.wxlike.mobile.ui.feature.voice.VoiceMessageBubble
import com.wxlike.mobile.ui.feature.voice.VoiceRecorderController
import com.wxlike.mobile.ui.feature.voice.VoiceRecorderHost
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.BuiltInEmojiPanel
import com.wxlike.mobile.ui.v2.components.InlineEmojiText
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxHomeTopBar
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIconSquare
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.pages.money.MoneyChatCard
import com.wxlike.mobile.ui.v2.pages.money.MoneyFormat
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxChatInputBar
import com.wxlike.mobile.ui.v2.components.WxSheet
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.data.chat.ChatRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage
import com.wxlike.mobile.ui.v2.domain.chat.ChatOutboxState
import kotlinx.coroutines.launch

// A 组：聊天详情 / 通讯录 / 好友资料 / 新的朋友（负责人：子代理 A）

/* ================================================================== 聊天详情 */

/**
 * 聊天详情（CHAT）。
 *
 * 数据来源（仅真实通道，不回退演示数据）：
 *  - repo != null：CoreRepository.history(conv,0,30) 拉历史、markRead、sendText 持久 outbox、
 *    图片选择发送、失败重试；会话标题/群属性来自 conversations()。
 *  - repo == null 或 conv == null：只读/空态，不渲染任何伪造消息或群系统流。
 *  - 附件面板中无 FFI/服务端通道的动作（拍摄/名片/文件/音乐等）点击只给具体缺失层原因。
 */
@Composable
fun ChatPage(nav: WxNav, conv: String?) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    // 聊天线走 domain 接口（A-1）：UI 不直接碰 FFI；adapter 由 CoreRepository 派生。
    val chatRepo = remember(repo) { repo?.let { ChatRepositoryAdapter(it) } }

    // 会话 id 来自真实会话列表 / 好友资料页；null 表示未选择会话的空态。
    val chatId: String? = conv?.takeIf { it.isNotBlank() }

    var userId by remember { mutableStateOf<String?>(null) }
    var myName by remember { mutableStateOf("") }
    var realTitle by remember { mutableStateOf<String?>(null) }
    var realMessages by remember { mutableStateOf<List<ChatMessage>?>(null) }
    var realGroup by remember { mutableStateOf(false) }
    var realMuted by remember { mutableStateOf(false) }
    var realMembers by remember { mutableStateOf(0) }
    var realUnread by remember { mutableStateOf(0) }
    var historyError by remember { mutableStateOf<String?>(null) }
    var loading by remember { mutableStateOf(false) }
    var refreshKey by remember { mutableStateOf(0) }

    var input by remember { mutableStateOf("") }
    // 表情草稿：点选只入草稿，发送时和文字合并成同一条 text 消息。
    var draftEmoji by remember { mutableStateOf<List<Int>>(emptyList()) }
    var sending by remember { mutableStateOf(false) }
    var sendError by remember { mutableStateOf<String?>(null) }
    val localBubbles = remember { mutableStateListOf<LocalSentBubble>() }
    var localSeq by remember { mutableStateOf(0) }

    var showAttach by remember { mutableStateOf(false) }
    var showEmoji by remember { mutableStateOf(false) }
    // 语音录音弹层控制器（显隐/只读守卫收在 voice feature，PagesA 仅持有与接线）。
    val voiceRecorder = remember { VoiceRecorderController() }
    val listState = rememberLazyListState()

    // 消息操作：回复 / 转发 / 撤回 / 收藏 / 会话内搜索 / 图片分片上传进度。
    var replyTo by remember { mutableStateOf<ChatBubble?>(null) }
    var forwardTarget by remember { mutableStateOf<ChatBubble?>(null) }
    var forwardConvs by remember { mutableStateOf<List<ChatConversation>>(emptyList()) }
    var forwardBusy by remember { mutableStateOf(false) }
    var recallTarget by remember { mutableStateOf<ChatBubble?>(null) }
    var favoriteTarget by remember { mutableStateOf<ChatBubble?>(null) }
    var showSearch by remember { mutableStateOf(false) }
    var searchQuery by remember { mutableStateOf("") }
    var searchResults by remember { mutableStateOf<List<ChatMessage>>(emptyList()) }
    var searchLoading by remember { mutableStateOf(false) }
    var uploadProgress by remember { mutableStateOf<Long?>(null) }
    var uploadTotal by remember { mutableStateOf(0L) }

    // 进入会话：读登录态、真实标题/群属性、上报已读、拉历史。
    LaunchedEffect(repo, chatId, refreshKey) {
        val r: CoreRepository = repo ?: return@LaunchedEffect
        val chat = chatRepo ?: return@LaunchedEffect
        val id = chatId ?: return@LaunchedEffect
        loading = true
        historyError = null
        runCatching { r.session() }.onSuccess { userId = it.userId }
        runCatching { r.me() }.onSuccess { myName = it.name }
        runCatching { chat.conversations() }.onSuccess { rows ->
            val c = rows.firstOrNull { it.conv == id }
            realTitle = c?.title
            realGroup = c?.kind?.contains("group", ignoreCase = true) == true || (c?.members ?: 0) > 2
            realMembers = c?.members?.toInt() ?: 0
            realUnread = c?.unread?.toInt() ?: 0
        }
        runCatching { chat.markRead(id) }
        runCatching { chat.history(id, 0L, 30L) }
            .onSuccess { page ->
                realMessages = page.messages
                // 历史权威返回后，清掉仅处于排队中的本地气泡（失败气泡保留以便重试）。
                localBubbles.removeAll { it.status == 1 }
            }
            .onFailure { historyError = it.message ?: it.toString() }
        loading = false
    }

    val bubbles: List<ChatBubble> = buildList {
        realMessages?.forEach { add(it.toChatBubble(userId)) }
        localBubbles.forEach { add(it.toChatBubble()) }
    }

    LaunchedEffect(bubbles.size, chatId) {
        if (bubbles.isNotEmpty()) listState.scrollToItem(bubbles.lastIndex)
    }

    val isGroup = realGroup
    val groupTitle: String = when {
        isGroup -> {
            val base = realTitle?.takeIf { it.isNotBlank() && it != chatId } ?: chatId.orEmpty()
            if (realMembers > 0) "$base($realMembers)" else base
        }
        else -> realTitle?.takeIf { it.isNotBlank() && it != chatId } ?: chatId.orEmpty()
    }
    val groupUnread: String? = if (isGroup && realUnread > 0) realUnread.toString() else null
    val groupMuted = realMuted

    fun sendText() {
        val id = chatId ?: return
        val text = input.trim()
        // 草稿表情先转 token，再由纯逻辑层拼成单条 text（连续 token + 文字）；
        // 与 EmojiTokenLogicTest 同一链路：3 个表情只产生一次 sendText / 一个气泡。
        val emojiTokens = draftEmoji.mapNotNull { resId ->
            BuiltInEmoji.token(context, resId).takeIf { it.isNotBlank() }
        }
        val payload = EmojiTokenLogic.composePayload(emojiTokens, text)
        val chat = chatRepo ?: run { toast("未连接本地核心，无法发送"); return }
        if (payload.isEmpty() || sending) return
        val quote = replyTo
        sending = true
        sendError = null
        val newId = localSeq++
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
                    sendError = outcome.error.ifBlank { "发送失败" }
                } else {
                    if (idx >= 0) localBubbles[idx] = bubble.copy(status = 1, taskId = outcome.taskId)
                    input = ""
                    draftEmoji = emptyList()
                    replyTo = null
                    // 持久 outbox：入队不等于服务端已送达，不能写“发送成功”。
                    toast("已加入发送队列")
                    refreshKey += 1
                }
            } catch (e: Exception) {
                val idx = localBubbles.indexOfFirst { it.id == bubble.id }
                if (idx >= 0) {
                    localBubbles[idx] = bubble.copy(status = 2, error = e.message ?: e.toString())
                }
                sendError = e.message ?: e.toString()
            } finally {
                sending = false
            }
        }
    }

    fun retryLocal(b: LocalSentBubble) {
        val chat = chatRepo ?: return
        val id = chatId ?: return
        scope.launch {
            try {
                if (b.taskId.isNotBlank()) chat.retryOutbox(b.taskId) else chat.sendText(id, b.text)
                localBubbles.removeAll { it.id == b.id }
                toast("已重新加入发送队列")
                refreshKey += 1
            } catch (e: Exception) {
                val idx = localBubbles.indexOfFirst { it.id == b.id }
                if (idx >= 0) localBubbles[idx] = b.copy(status = 2, error = e.message ?: e.toString())
            }
        }
    }

    var outboxInfo by remember { mutableStateOf("") }

    fun sendImageUri(uri: Uri) {
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心，无法发送图片"); return }
        scope.launch {
            sending = true
            sendError = null
            uploadProgress = 0L
            uploadTotal = 0L
            try {
                // onProgress 只回传服务端分片回执确认过的字节偏移，不做本地估算。
                val outcome = chat.sendImage(id, uri.toString(), onProgress = { uploaded, total ->
                    uploadProgress = uploaded
                    uploadTotal = total
                })
                val newId = localSeq++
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
                    refreshKey += 1
                }
            } catch (e: Exception) {
                sendError = e.message ?: e.toString()
                toast("图片发送失败：${e.message}")
            } finally {
                sending = false
                uploadProgress = null
                uploadTotal = 0L
            }
        }
    }

    fun refreshOutbox() {
        val r = repo ?: run { toast("未连接本地核心"); return }
        scope.launch {
            runCatching { r.outboxStatus() }
                .onSuccess {
                    outboxInfo = it.toString()
                    toast("发送队列：$outboxInfo")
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
                    refreshKey += 1
                }
                .onFailure { toast("刷新失败：${it.message}") }
        }
    }

    // 长按菜单分发：回复 / 转发 / 撤回 / 收藏。
    fun onMessageAction(action: String, b: ChatBubble) {
        when (action) {
            "reply" -> replyTo = b
            "forward" -> {
                if (b.msgId.isBlank()) {
                    toast("该消息缺少服务端 msg_id，无法转发")
                    return
                }
                forwardTarget = b
                forwardBusy = true
                scope.launch {
                    val chat = chatRepo
                    if (chat == null) {
                        toast("未连接本地核心，无法转发")
                        forwardBusy = false
                        return@launch
                    }
                    runCatching { chat.conversations() }
                        .onSuccess { forwardConvs = it }
                        .onFailure { toast("加载会话失败：${it.message ?: it}") }
                    forwardBusy = false
                }
            }
            "recall" -> {
                if (b.msgId.isBlank()) {
                    toast("该消息缺少服务端 msg_id，无法撤回")
                    return
                }
                recallTarget = b
            }
            "favorite" -> {
                if (b.msgId.isBlank()) {
                    toast("该消息缺少服务端 msg_id，无法收藏")
                    return
                }
                favoriteTarget = b
            }
        }
    }

    fun doForward(targetConv: ChatConversation) {
        val msg = forwardTarget ?: return
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心"); return }
        scope.launch {
            forwardBusy = true
            try {
                chat.forwardMessage(id, targetConv.conv, msg.msgId)
                toast("已转发到「${targetConv.title.ifBlank { targetConv.conv }}」")
                forwardTarget = null
                refreshKey += 1
            } catch (e: Exception) {
                toast("转发失败：${e.message ?: e}")
            } finally {
                forwardBusy = false
            }
        }
    }

    fun doRecall() {
        val msg = recallTarget ?: return
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心"); return }
        scope.launch {
            try {
                chat.recallMessage(id, msg.msgId)
                toast("已撤回")
                recallTarget = null
                refreshKey += 1
            } catch (e: Exception) {
                toast("撤回失败：${e.message ?: e}")
            }
        }
    }

    fun doFavorite() {
        val msg = favoriteTarget ?: return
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
                    snapshotLabel = BuiltInEmoji.sanitizeTokens(msg.text).take(40),
                )
                toast("已收藏")
                favoriteTarget = null
            } catch (e: Exception) {
                toast("收藏失败：${e.message ?: e}")
            }
        }
    }

    fun runSearch() {
        val q = searchQuery.trim()
        val id = chatId ?: return
        val chat = chatRepo ?: run { toast("未连接本地核心"); return }
        if (q.isEmpty() || searchLoading) return
        scope.launch {
            searchLoading = true
            try {
                // 服务端 /api/search/messages 为全局跨会话搜索，不接受 conv 范围参数；
                // 会话内过滤在客户端按 ChatMessage.conv 做。
                val all = chat.searchMessages(q, 50L)
                searchResults = all.filter { it.conv == id }
            } catch (e: Exception) {
                toast("搜索失败：${e.message ?: e}")
            } finally {
                searchLoading = false
            }
        }
    }

    // Paparazzi 快照环境无 ActivityResultRegistryOwner，此时不创建选图器；真机正常创建。
    val imagePicker = if (LocalActivityResultRegistryOwner.current != null) {
        rememberLauncherForActivityResult(
            contract = ActivityResultContracts.PickVisualMedia(),
        ) { uri -> if (uri != null) sendImageUri(uri) }
    } else {
        null
    }

    // 附件面板动作：相册走真实图片分片发送；其余域无 FFI/服务端通道，点击只给原因，不做假成功。
    fun onAttachPick(label: String) {
        showAttach = false
        when (label) {
            "相册" -> imagePicker?.launch(
                PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
            )
            "拍摄" -> toast("拍摄发送未接入：暂无相机采集入口，可先用「相册」选择图片发送")
            // 服务端 msg.send 的 kind 仅 text|image，无 location 枚举与经纬度字段；
            // 不再跳转到位置页假装可发送，明确禁用并说明缺失层。
            "位置" -> toast("位置消息暂不可发：服务端 SendBody 尚无 location 枚举与经纬度字段（BLOCKED）")
            "收藏" -> nav.push(WxPage.FAVORITES)
            "个人名片" -> toast("名片消息暂不可发：服务端尚无 card 枚举与 userId 字段，FFI 无名片发送方法（BLOCKED）")
            "文件" -> toast("文件消息暂不可发：服务端 msg.send 仅支持 text/image，文件落库与气泡渲染待服务端扩展（BLOCKED）")
            "音乐" -> toast("音乐分享暂不可发：无音乐媒体平面与服务端路由（BLOCKED）")
            // 转账：仅单聊可解析 peer；群聊转账/群收款服务端 transfer 只认 payee_id，明确不支持。
            "转账" -> {
                if (isGroup) {
                    toast("群聊转账暂不支持：当前转账面向单聊收款人，群收款/群转账待服务端扩展（BLOCKED）")
                } else {
                    val peer = MoneyFormat.peerUserIdFromConv(chatId, userId)
                    if (peer.isNullOrBlank()) {
                        toast("无法从当前会话解析收款人，请从好友资料页点「转账」发起")
                    } else {
                        nav.push(WxPage.TRANSFER, peer)
                    }
                }
            }
            // 红包：绑定当前会话 id 进入发红包流程（群成员校验由服务端执行）。
            "红包" -> {
                val cid = chatId
                if (cid.isNullOrBlank()) {
                    toast("请先进入具体会话再发红包")
                } else {
                    nav.push(WxPage.REDPACKET, cid)
                }
            }
            else -> toast("$label 未接入")
        }
    }

    // 核心未就绪或未选择会话时输入栏只读，避免静默丢弃输入。
    val readOnlyBar = repo == null || chatId == null

    WxScreen(bg = WxColor.pageBg) {
        when {
            isGroup && chatId != null -> ChatGroupNavBar(
                title = groupTitle,
                unread = groupUnread,
                muted = groupMuted,
                onBack = { nav.pop() },
                onTitle = { nav.push(WxPage.GROUP_INFO) },
                onMore = { nav.push(WxPage.CHAT_SETTINGS) },
            )
            chatId == null -> ChatEmptyNavBar(
                onBack = { nav.pop() },
                onMore = { nav.push(WxPage.CHAT_SETTINGS) },
            )
            else -> WxNavBar(
                title = groupTitle,
                onBack = { nav.pop() },
                right = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            WxIconsV4.Nav.Search,
                            contentDescription = "会话内搜索",
                            tint = WxColor.ink,
                            modifier = Modifier
                                .size(CHAT_NAV_RIGHT_ICON)
                                .clickable { showSearch = true },
                        )
                        Spacer(Modifier.width(14.dp))
                        Icon(
                            WxIconsV4.Nav.More,
                            contentDescription = "更多",
                            tint = WxColor.ink,
                            modifier = Modifier.size(CHAT_NAV_RIGHT_ICON),
                        )
                    }
                },
            )
        }

        // 正文区
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .background(WxColor.pageBg),
        ) {
            when {
                chatId == null -> Unit // 未选择会话的空态：#EFEFEF 全屏空白，无任何占位字
                historyError != null && realMessages == null -> ChatHistoryErrorPane(
                    message = historyError.orEmpty(),
                    onRetry = { refreshKey += 1 },
                )
                else -> LazyColumn(
                    state = listState,
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(vertical = CHAT_LIST_V_PAD),
                ) {
                    if (bubbles.isEmpty()) {
                        item {
                            Box(
                                Modifier.fillMaxWidth().padding(vertical = CHAT_EMPTY_V_PAD),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    if (loading) "正在加载历史消息…" else "暂无消息",
                                    style = WxType.caption.copy(color = WxColor.value),
                                )
                            }
                        }
                    }
                    items(bubbles, key = { it.key }) { b ->
                        ChatBubbleRow(
                            b = b,
                            chatTitle = groupTitle,
                            myName = myName,
                            repository = repo,
                            onRetry = { cb -> localBubbles.firstOrNull { it.key == cb.key }?.let { retryLocal(it) } },
                            onAction = { action, cb -> onMessageAction(action, cb) },
                        )
                    }
                }
            }
            // 附件面板展开时，正文区变为透明点击收起层（02 稿面无明显遮罩压暗）。
            if (showAttach) {
                Box(
                    Modifier
                        .fillMaxSize()
                        .clickable { showAttach = false },
                )
            }
        }

        // 回复条：长按「回复」后显示，发送走 quote_of；取消则清空。
        val quote = replyTo
        if (quote != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(WxColor.chatBar)
                    .padding(horizontal = 14.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "回复：${BuiltInEmoji.displayText(context, quote.text).ifBlank { if (quote.kind == "image") "[图片]" else quote.kind }}",
                    style = WxType.caption.copy(color = WxColor.ink3),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    "取消",
                    style = WxType.caption.copy(color = WxColor.link),
                    modifier = Modifier.clickable { replyTo = null },
                )
            }
        }

        // 图片分片上传真实进度：比例来自服务端分片回执偏移，非本地估算。
        val upDone = uploadProgress
        if (upDone != null && uploadTotal > 0L) {
            val fraction = (upDone.toFloat() / uploadTotal.toFloat()).coerceIn(0f, 1f)
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(WxColor.chatBar)
                    .padding(horizontal = 14.dp, vertical = 6.dp),
            ) {
                Box(
                    Modifier
                        .fillMaxWidth()
                        .height(4.dp)
                        .clip(RoundedCornerShape(2.dp))
                        .background(WxColor.switchOff),
                ) {
                    Box(
                        Modifier
                            .fillMaxWidth(fraction)
                            .height(4.dp)
                            .clip(RoundedCornerShape(2.dp))
                            .background(WxColor.tileBlue),
                    )
                }
                Text(
                    "图片上传中 ${upDone * 100 / uploadTotal}%（$upDone/$uploadTotal 字节）",
                    style = WxType.caption.copy(fontSize = 10.sp, color = WxColor.ink3),
                    modifier = Modifier.padding(top = 3.dp),
                )
            }
        }

        // 表情草稿条：点选多个表情后先留在这里，发送时与文字合并成同一条消息。
        if (draftEmoji.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(WxColor.chatBar)
                    .padding(horizontal = 14.dp, vertical = 5.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "表情 ${draftEmoji.size}",
                    fontSize = 11.sp,
                    color = WxColor.ink2,
                )
                Spacer(Modifier.width(8.dp))
                Row(
                    modifier = Modifier.weight(1f),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    draftEmoji.take(6).forEach { resId ->
                        Image(
                            painter = painterResource(resId),
                            contentDescription = BuiltInEmoji.label(context, resId),
                            modifier = Modifier.size(24.dp),
                            contentScale = ContentScale.Fit,
                        )
                    }
                    if (draftEmoji.size > 6) {
                        Text("+${draftEmoji.size - 6}", fontSize = 10.sp, color = WxColor.ink3)
                    }
                }
                Text(
                    text = "清空",
                    fontSize = 11.sp,
                    color = WxColor.link,
                    modifier = Modifier
                        .clip(RoundedCornerShape(4.dp))
                        .clickable { draftEmoji = emptyList() }
                        .padding(horizontal = 5.dp, vertical = 4.dp),
                )
            }
        }

        // 底部输入栏（v4 组件：52dp、#F8F8F8、顶 1px #E5E5E5）
        WxChatInputBar(
            value = input,
            onValueChange = { input = it },
            readOnlyHint = readOnlyBar,
            onVoice = {
                showAttach = false
                showEmoji = false
                voiceRecorder.open(repo, chatId, readOnlyBar) { toast(it) }
            },
            onEmoji = {
                if (readOnlyBar || repo == null || chatId == null) {
                    toast("当前会话为只读，无法发送表情")
                } else {
                    showAttach = false
                    showEmoji = !showEmoji
                }
            },
            onPlus = {
                showEmoji = false
                showAttach = !showAttach
            },
            onSend = { sendText() },
            // 表情草稿非空时输入栏也显示绿色发送钮（纯表情草稿无需先输入文字）。
            canSend = draftEmoji.isNotEmpty(),
            trailingIcon = if (showAttach) WxIconsV4.Chat.Mic else null,
        )

        if (showEmoji) {
            BuiltInEmojiPanel(
                onPick = { resId ->
                    if (draftEmoji.size >= 30) {
                        toast("一条消息最多添加 30 个表情")
                    } else {
                        draftEmoji = draftEmoji + resId
                    }
                },
                onDismiss = { showEmoji = false },
            )
        } else if (showAttach) {
            // 02 附件面板：流式置于输入栏之下，保证输入栏始终在面板之上。
            ChatAttachPanelV4(
                onDismiss = { showAttach = false },
                onPick = { label -> onAttachPick(label) },
            )
        } else if (readOnlyBar) {
            ChatHomeSafeArea()
        }
    }

    // 转发目标选择（仅单条转发；服务端无合并转发路由，合并转发在报告中记 BLOCKED）。
    if (forwardTarget != null) {
        AlertDialog(
            onDismissRequest = { if (!forwardBusy) forwardTarget = null },
            title = { Text("转发到") },
            text = {
                if (forwardBusy) {
                    Box(Modifier.fillMaxWidth().padding(20.dp), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(modifier = Modifier.size(24.dp))
                    }
                } else if (forwardConvs.isEmpty()) {
                    Text("暂无可选会话")
                } else {
                    Column(
                        Modifier.height(280.dp).verticalScroll(rememberScrollState()),
                    ) {
                        forwardConvs.forEach { c ->
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .clickable { doForward(c) }
                                    .padding(vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    c.title.ifBlank { c.conv },
                                    style = WxType.body,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { forwardTarget = null }) { Text("取消") }
            },
        )
    }

    // 撤回确认：服务端强制作者身份与时间窗，失败由 doRecall 弹真实错误。
    if (recallTarget != null) {
        AlertDialog(
            onDismissRequest = { recallTarget = null },
            title = { Text("撤回消息") },
            text = { Text("确定撤回这条消息吗？撤回后对方将看到撤回提示。") },
            confirmButton = {
                TextButton(onClick = { doRecall() }) { Text("撤回") }
            },
            dismissButton = {
                TextButton(onClick = { recallTarget = null }) { Text("取消") }
            },
        )
    }

    // 收藏确认：写入服务端 favorites 快照（favorite.message.add）。
    if (favoriteTarget != null) {
        AlertDialog(
            onDismissRequest = { favoriteTarget = null },
            title = { Text("收藏消息") },
            text = { Text("将该消息快照收藏到「我的收藏」？") },
            confirmButton = {
                TextButton(onClick = { doFavorite() }) { Text("收藏") }
            },
            dismissButton = {
                TextButton(onClick = { favoriteTarget = null }) { Text("取消") }
            },
        )
    }

    // 会话内搜索：服务端全局搜索后按 conv 过滤；无 conv 范围参数。
    if (showSearch) {
        AlertDialog(
            onDismissRequest = { showSearch = false; searchResults = emptyList(); searchQuery = "" },
            title = { Text("搜索本会话消息") },
            text = {
                Column {
                    OutlinedTextField(
                        value = searchQuery,
                        onValueChange = { searchQuery = it },
                        label = { Text("关键词") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.height(8.dp))
                    if (searchLoading) {
                        Box(Modifier.fillMaxWidth().padding(12.dp), contentAlignment = Alignment.Center) {
                            CircularProgressIndicator(modifier = Modifier.size(22.dp))
                        }
                    } else if (searchResults.isEmpty()) {
                        Text("输入关键词后点击搜索；仅展示当前会话内结果。", style = WxType.caption)
                    } else {
                        Column(
                            Modifier.height(240.dp).verticalScroll(rememberScrollState()),
                        ) {
                            searchResults.forEach { m ->
                                Column(Modifier.fillMaxWidth().padding(vertical = 6.dp)) {
                                    Text(
                                        BuiltInEmoji.displayText(context, m.text).ifBlank { "[${m.kind}]" },
                                        style = WxType.bodySm,
                                        maxLines = 3,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        m.sender.ifBlank { m.msgId },
                                        style = WxType.caption.copy(fontSize = 10.sp, color = WxColor.ink3),
                                    )
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { runSearch() }) { Text("搜索") }
            },
            dismissButton = {
                TextButton(onClick = { showSearch = false; searchResults = emptyList(); searchQuery = "" }) {
                    Text("关闭")
                }
            },
        )
    }

    // 语音录音弹层（独立 feature 文件 + StateHolder）；发送成功（进入持久 outbox）后刷新历史。
    VoiceRecorderHost(
        controller = voiceRecorder,
        conv = chatId,
        repository = repo,
        onSent = { refreshKey += 1 },
    )
}

/** 聊天历史加载失败：展示真实错误原因（含 FFI 错误码/服务端 message）与重试。 */
@Composable
private fun ChatHistoryErrorPane(message: String, onRetry: () -> Unit) {
    Box(
        modifier = Modifier.fillMaxSize().background(WxColor.pageBg),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                "聊天记录加载失败",
                style = WxType.rowTitleSm.copy(fontWeight = FontWeight.Medium, color = WxColor.red),
            )
            Text(
                message.ifBlank { "未知错误" },
                style = WxType.caption.copy(color = WxColor.ink2, lineHeight = 16.sp),
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(top = 10.dp),
            )
            Spacer(Modifier.height(20.dp))
            WxButtons.WxGreenButton(
                text = "重试",
                onClick = onRetry,
                modifier = Modifier.width(140.dp),
            )
        }
    }
}

/* ---------------- v4 聊天页私有控件（组件库未覆盖的稿面布局；颜色一律走 WxColor 令牌） ---------------- */

private val CHAT_NAV_H = 48.dp
private val CHAT_NAV_SIDE = 16.dp
private val CHAT_NAV_BACK_ICON = 20.dp
private val CHAT_NAV_RIGHT_ICON = 22.dp
private val CHAT_NAV_TOUCH = 32.dp
private val CHAT_CAPSULE_W = 46.dp
private val CHAT_CAPSULE_H = 22.dp
private val CHAT_CAPSULE_R = 11.dp
private val CHAT_SPEAKER_ICON = 14.dp
private val CHAT_HOME_SAFE_H = 20.7.dp
private val CHAT_INDICATOR_W = 118.dp
private val CHAT_INDICATOR_H = 4.dp
private val CHAT_INDICATOR_BOTTOM = 10.dp
private val CHAT_LIST_V_PAD = 8.dp
private val CHAT_EMPTY_V_PAD = 40.dp

// 02 附件面板稿面实测：面板总高 319dp、左 padding 33、磁贴 57×57 圆角 16、水平节距 92、行节距 106.7、顶留白 41。
// 原 7 项两行 319dp；追加“转账/红包”后 9 项三行，面板加高以容纳第三行。
private val ATTACH_PANEL_H = 366.dp
private val ATTACH_PAD_START = 33.dp
private val ATTACH_PAD_TOP = 41.dp
private val ATTACH_TILE = 57.dp
private val ATTACH_TILE_R = 16.dp
private val ATTACH_TILE_ICON = 22.dp
private val ATTACH_GAP_X = 35.dp
private val ATTACH_GAP_Y = 19.6.dp
private val ATTACH_LABEL_GAP = 6.dp

private val ATTACH_ITEMS_V4: List<Pair<String, ImageVector>> = listOf(
    "相册" to WxIconsV4.Attach.Album,
    "拍摄" to WxIconsV4.Attach.Camera,
    "位置" to WxIconsV4.Attach.Location,
    "收藏" to WxIconsV4.Attach.Favorite,
    "个人名片" to WxIconsV4.Attach.ContactCard,
    "文件" to WxIconsV4.Attach.File,
    "音乐" to WxIconsV4.Attach.Music,
    // 资金入口（真实 commerce FFI）：转账面向单聊收款人；红包绑定当前会话。
    "转账" to WxIcons.Wallet.Wallet,
    "红包" to WxIcons.Wallet.Gift,
)

/** 01 空态导航栏：仅左侧返回 + 右侧「…」，无标题、无返回胶囊；48dp 行（状态栏由 WxScreen 提供）。 */
@Composable
private fun ChatEmptyNavBar(onBack: () -> Unit, onMore: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(CHAT_NAV_H)
            .background(WxColor.pageBg),
    ) {
        Box(
            modifier = Modifier
                .align(Alignment.CenterStart)
                .padding(start = CHAT_NAV_SIDE)
                .size(CHAT_NAV_TOUCH)
                .clip(CircleShape)
                .clickable(onClick = onBack),
            contentAlignment = Alignment.CenterStart,
        ) {
            Icon(
                WxIconsV4.Nav.ChevronLeft,
                contentDescription = "返回",
                tint = WxColor.ink,
                modifier = Modifier.size(CHAT_NAV_BACK_ICON),
            )
        }
        Box(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = CHAT_NAV_SIDE)
                .size(CHAT_NAV_TOUCH)
                .clip(CircleShape)
                .clickable(onClick = onMore),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                WxIconsV4.Nav.More,
                contentDescription = "更多",
                tint = WxColor.ink,
                modifier = Modifier.size(CHAT_NAV_RIGHT_ICON),
            )
        }
    }
}

/** 04 群聊导航栏：返回 + 未读胶囊（46×22 #EDEDED 13sp）+ 居中标题 + 免打扰小喇叭 + 右侧「…」。 */
@Composable
private fun ChatGroupNavBar(
    title: String,
    unread: String?,
    muted: Boolean,
    onBack: () -> Unit,
    onTitle: () -> Unit,
    onMore: () -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(CHAT_NAV_H)
            .background(WxColor.pageBg),
    ) {
        Box(
            modifier = Modifier
                .align(Alignment.CenterStart)
                .padding(start = CHAT_NAV_SIDE)
                .size(CHAT_NAV_TOUCH)
                .clip(CircleShape)
                .clickable(onClick = onBack),
            contentAlignment = Alignment.CenterStart,
        ) {
            Icon(
                WxIconsV4.Nav.ChevronLeft,
                contentDescription = "返回",
                tint = WxColor.ink,
                modifier = Modifier.size(CHAT_NAV_BACK_ICON),
            )
        }
        if (unread != null) {
            Box(
                modifier = Modifier
                    .align(Alignment.CenterStart)
                    .padding(start = CHAT_NAV_TOUCH)
                    .size(width = CHAT_CAPSULE_W, height = CHAT_CAPSULE_H)
                    .clip(RoundedCornerShape(CHAT_CAPSULE_H / 2))
                    .background(WxColor.page),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = unread,
                    fontSize = 13.sp,
                    color = WxColor.ink,
                    maxLines = 1,
                )
            }
        }
        Row(
            modifier = Modifier
                .align(Alignment.Center)
                .padding(horizontal = CHAT_NAV_SIDE * 2)
                .clickable(onClick = onTitle),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Text(
                text = title,
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
                color = WxColor.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (muted) {
                Spacer(Modifier.width(6.dp))
                Icon(
                    WxIconsV4.Common.Speaker,
                    contentDescription = "消息免打扰",
                    tint = WxColor.value,
                    modifier = Modifier.size(CHAT_SPEAKER_ICON),
                )
            }
        }
        Box(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = CHAT_NAV_SIDE)
                .size(CHAT_NAV_TOUCH)
                .clip(CircleShape)
                .clickable(onClick = onMore),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                WxIconsV4.Nav.More,
                contentDescription = "更多",
                tint = WxColor.ink,
                modifier = Modifier.size(CHAT_NAV_RIGHT_ICON),
            )
        }
    }
}

/** 居中 118×4dp #C8C8C8 home indicator（底距 10dp），可置于任意 #F8F8F8 底部容器。 */
@Composable
private fun ChatHomeIndicator() {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(CHAT_HOME_SAFE_H),
    ) {
        Box(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .padding(bottom = CHAT_INDICATOR_BOTTOM)
                .width(CHAT_INDICATOR_W)
                .height(CHAT_INDICATOR_H)
                .clip(RoundedCornerShape(CHAT_INDICATOR_H / 2))
                .background(WxColor.memberDash),
        )
    }
}

/** 01/04 底部安全区：20.7dp 高 #F8F8F8 + home indicator。 */
@Composable
private fun ChatHomeSafeArea() {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.chatBar),
    ) {
        ChatHomeIndicator()
    }
}

/** 02 附件面板（流式置于输入栏之下）：319dp、顶 1px #E5E5E5、七宫格按稿面节距。 */
@Composable
private fun ChatAttachPanelV4(onDismiss: () -> Unit, onPick: (String) -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(ATTACH_PANEL_H)
            .background(WxColor.chatBar)
            .clickable { },
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(WxColor.switchOff),
        )
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .padding(start = ATTACH_PAD_START, top = ATTACH_PAD_TOP),
        ) {
            ATTACH_ITEMS_V4.chunked(4).forEach { rowItems ->
                Row(horizontalArrangement = Arrangement.spacedBy(ATTACH_GAP_X)) {
                    rowItems.forEach { (label, icon) ->
                        AttachTileV4(label, icon) { onPick(label) }
                    }
                }
                Spacer(Modifier.height(ATTACH_GAP_Y))
            }
        }
        // 02 稿面：面板底部仍显示 home indicator（叠在 #F8F8F8 面板上）。
        ChatHomeIndicator()
    }
}

@Composable
private fun AttachTileV4(label: String, icon: ImageVector, onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .width(ATTACH_TILE)
            .clickable(onClick = onClick),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier
                .size(ATTACH_TILE)
                .clip(RoundedCornerShape(ATTACH_TILE_R))
                .background(WxColor.white),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                icon,
                contentDescription = label,
                tint = WxColor.ink,
                modifier = Modifier.size(ATTACH_TILE_ICON),
            )
        }
        Spacer(Modifier.height(ATTACH_LABEL_GAP))
        Text(
            text = label,
            fontSize = 13.sp,
            color = WxColor.attachLabel,
            maxLines = 1,
        )
    }
}

/* ------------------------------------------------------------ 聊天消息模型 */

private data class ChatBubble(
    val key: String,
    val fromMe: Boolean,
    val kind: String,
    val text: String,
    val seed: Int,
    val voiceSeconds: Int,
    val cardTitle: String?,
    val withdrawn: Boolean,
    val sender: String?,
    val localStatus: Int = -1, // -1 非本地；0 发送中；1 已入队；2 失败
    val error: String = "",
    val taskId: String = "",
    // 服务端权威字段：长按操作（回复/转发/撤回/收藏）与真实图片渲染依赖它们。
    val msgId: String = "",
    val mediaId: String = "",
    val quoteOf: String = "",
    val sentAtMs: Long = 0L,
    // 语音消息权威字段（history 读回）：时长毫秒 + 40 格波形 0..100。
    val durationMs: Int = 0,
    val waveform: List<Int> = emptyList(),
)

private data class LocalSentBubble(
    val id: Int,
    val key: String,
    val text: String,
    val status: Int,
    val error: String,
    val taskId: String,
)

private fun ChatMessage.toChatBubble(userId: String?): ChatBubble = ChatBubble(
    key = "real-${msgId.ifBlank { seq }}",
    fromMe = userId != null && sender == userId,
    kind = kind,
    text = text,
    seed = seq.toInt(),
    voiceSeconds = 0,
    cardTitle = null,
    withdrawn = withdrawn,
    sender = sender.ifBlank { null },
    msgId = msgId,
    mediaId = mediaId,
    quoteOf = quoteOf,
    sentAtMs = sentAtMs,
    durationMs = durationMs.toInt(),
    waveform = waveform.map { it.toInt() },
)

private fun LocalSentBubble.toChatBubble(): ChatBubble = ChatBubble(
    key = key,
    fromMe = true,
    kind = "text",
    text = text,
    seed = 0,
    voiceSeconds = 0,
    cardTitle = null,
    withdrawn = false,
    sender = null,
    localStatus = status,
    error = error,
    taskId = taskId,
)

@Composable
private fun ChatBubbleRow(
    b: ChatBubble,
    chatTitle: String,
    myName: String,
    repository: CoreRepository?,
    onRetry: (ChatBubble) -> Unit,
    onAction: (String, ChatBubble) -> Unit,
) {
    if (b.kind == "system" || b.kind == "recall") {
        // 系统/撤回居中条为纯文本：token 降级为可读占位，不内联图片。
        val label = if (b.withdrawn) "对方撤回了一条消息" else BuiltInEmoji.sanitizeTokens(b.text).ifBlank { "系统消息" }
        Box(Modifier.fillMaxWidth().padding(vertical = 6.dp, horizontal = 24.dp), contentAlignment = Alignment.Center) {
            Text(
                label,
                style = WxType.caption.copy(fontSize = 11.sp, color = WxColor.ink3),
                textAlign = TextAlign.Center,
            )
        }
        return
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.Top) {
        if (b.fromMe) {
            Column(Modifier.weight(1f), horizontalAlignment = Alignment.End) {
                BubbleMenuBox(b, onAction) { BubbleContent(b, onRetry, repository) }
            }
            Spacer(Modifier.width(9.dp))
            WxAvatar(myName.ifBlank { "我" }, size = 40.dp, radius = 6.dp)
        } else {
            WxAvatar(b.sender ?: chatTitle, size = 40.dp, radius = 6.dp)
            Spacer(Modifier.width(9.dp))
            Column(Modifier.weight(1f), horizontalAlignment = Alignment.Start) {
                if (b.sender != null) {
                    Text(
                        b.sender,
                        style = WxType.caption.copy(fontSize = 12.sp, color = WxColor.ink3),
                        modifier = Modifier.padding(start = 2.dp, bottom = 3.dp),
                    )
                }
                BubbleMenuBox(b, onAction) { BubbleContent(b, onRetry, repository) }
            }
        }
    }
}

/** 气泡长按菜单：回复 / 转发 / 撤回（仅本人且有 msg_id）/ 收藏。 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun BubbleMenuBox(
    b: ChatBubble,
    onAction: (String, ChatBubble) -> Unit,
    content: @Composable () -> Unit,
) {
    var menuOpen by remember { mutableStateOf(false) }
    Box {
        Box(
            Modifier.combinedClickable(
                onClick = {},
                onLongClick = { menuOpen = true },
            ),
        ) {
            content()
        }
        DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
            DropdownMenuItem(
                text = { Text("回复") },
                onClick = { menuOpen = false; onAction("reply", b) },
            )
            DropdownMenuItem(
                text = { Text("转发") },
                onClick = { menuOpen = false; onAction("forward", b) },
            )
            if (b.fromMe && b.msgId.isNotBlank()) {
                DropdownMenuItem(
                    text = { Text("撤回") },
                    onClick = { menuOpen = false; onAction("recall", b) },
                )
            }
            DropdownMenuItem(
                text = { Text("收藏") },
                onClick = { menuOpen = false; onAction("favorite", b) },
            )
        }
    }
}

@Composable
private fun BubbleContent(b: ChatBubble, onRetry: (ChatBubble) -> Unit, repository: CoreRepository?) {
    val bubbleBg = if (b.fromMe) WxColor.bubble else WxColor.card
    when (b.kind) {
        "text" -> TextBubble(b.text, bubbleBg)
        "image" -> ImageBubble(b, repository)
        "voice" -> VoiceMessageBubble(
            mediaId = b.mediaId,
            durationMs = b.durationMs,
            waveform = b.waveform,
            fromMe = b.fromMe,
            repository = repository,
        )
        "file", "card" -> FileBubble(b, bubbleBg)
        "link" -> LinkBubble(b, bubbleBg)
        // 资金消息前向兼容：服务端一旦落库 kind=transfer/redpacket 卡片消息即渲染真实卡；
        // 无 id 时 MoneyChatCard 只展示原文，不前端伪造已发送资金消息。
        "transfer", "redpacket", "red_packet" -> MoneyChatCard(b.kind, b.text, repository)
        else -> TextBubble("暂不支持的消息类型（${b.kind}）", bubbleBg)
    }
    when (b.localStatus) {
        0 -> Text(
            "发送中…",
            style = WxType.caption.copy(fontSize = 11.sp, color = WxColor.ink3),
            modifier = Modifier.padding(top = 3.dp),
        )
        1 -> Text(
            "已加入发送队列",
            style = WxType.caption.copy(fontSize = 11.sp, color = WxColor.ink3),
            modifier = Modifier.padding(top = 3.dp),
        )
        2 -> Text(
            "发送失败：${b.error.ifBlank { "未知错误" }} · 点击重试",
            style = WxType.caption.copy(fontSize = 11.sp, color = WxColor.red),
            modifier = Modifier.padding(top = 3.dp).clickable { onRetry(b) },
        )
    }
}

@Composable
private fun TextBubble(text: String, bg: Color) {
    Box(
        Modifier.widthIn(max = 260.dp).clip(RoundedCornerShape(8.dp)).background(bg)
            .padding(horizontal = 14.dp, vertical = 10.dp),
    ) {
        InlineEmojiText(
            text = text,
            style = WxType.body.copy(fontSize = 15.sp, color = WxColor.ink, lineHeight = 22.sp),
            emojiSize = 24.dp,
        )
    }
}

@Composable
private fun ImageBubble(b: ChatBubble, repository: CoreRepository?) {
    // 本地待发送图片气泡尚无服务端 media_id：显示真实发送态，不用灰块冒充已下载图片。
    if (b.mediaId.isBlank()) {
        Box(
            Modifier
                .size(120.dp)
                .clip(RoundedCornerShape(6.dp))
                .background(WxColor.placeholder),
            contentAlignment = Alignment.Center,
        ) {
            Text("图片发送中…", style = WxType.caption.copy(fontSize = 10.sp, color = WxColor.white))
        }
        return
    }
    var bitmap by remember { mutableStateOf<android.graphics.Bitmap?>(null) }
    var loadError by remember { mutableStateOf<String?>(null) }
    val chat = remember(repository) { repository?.let { ChatRepositoryAdapter(it) } }
    LaunchedEffect(b.mediaId) {
        val chatRepo = chat
        if (chatRepo == null) {
            loadError = "核心未连接"
            return@LaunchedEffect
        }
        try {
            // 真实媒体字节：mediaBlobGet 读 /api/media/{media_id}?thumb=1，不使用灰块占位。
            val bytes = chatRepo.mediaBytes(b.mediaId, thumb = true)
            bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
        } catch (t: Throwable) {
            loadError = t.message ?: t.toString()
        }
    }
    val bmp = bitmap
    if (bmp != null) {
        Image(
            bitmap = bmp.asImageBitmap(),
            contentDescription = "图片 ${b.mediaId}",
            modifier = Modifier
                .widthIn(max = 150.dp)
                .clip(RoundedCornerShape(6.dp)),
        )
    } else {
        Box(
            Modifier
                .size(120.dp)
                .clip(RoundedCornerShape(6.dp))
                .background(WxColor.placeholder),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                loadError ?: "图片加载中…",
                style = WxType.caption.copy(fontSize = 9.sp, color = WxColor.white),
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(6.dp),
            )
        }
    }
}

@Composable
private fun FileBubble(b: ChatBubble, bg: Color) {
    Row(
        Modifier.width(210.dp).clip(RoundedCornerShape(6.dp)).background(bg).padding(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(36.dp).clip(RoundedCornerShape(6.dp)).background(WxColor.tileBlue.copy(alpha = 0.12f)),
            contentAlignment = Alignment.Center,
        ) {
            Text("文件", fontSize = 9.sp, color = WxColor.tileBlue)
        }
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            Text(
                BuiltInEmoji.sanitizeTokens(b.text).ifBlank { "文件消息" },
                style = WxType.bodySm,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text("文件", style = WxType.caption.copy(fontSize = 9.sp))
        }
    }
}

@Composable
private fun LinkBubble(b: ChatBubble, bg: Color) {
    Column(
        Modifier.width(220.dp).clip(RoundedCornerShape(6.dp)).background(bg).padding(10.dp),
    ) {
        Text("链接", style = WxType.caption.copy(fontSize = 9.sp))
        Spacer(Modifier.height(3.dp))
        Text(
            BuiltInEmoji.sanitizeTokens(b.text).ifBlank { "链接消息" },
            style = WxType.bodySm.copy(color = WxColor.link),
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/* ================================================================== 通讯录 */

/**
 * 通讯录（02 通讯录 1:1 还原）。
 * 功能块（新的朋友 / 仅聊天的朋友 / 群聊 / 标签 / 订阅号 / 服务通知）+
 * 真实好友从 CoreRepository 读取；未实现的入口明确 toast，不渲染演示联系人。
 */
@Composable
fun ContactsPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current

    var contacts by remember { mutableStateOf<List<ContactFriendWithProfile>?>(null) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var refreshKey by remember { mutableStateOf(0) }

    LaunchedEffect(repo, refreshKey) {
        val r = repo ?: return@LaunchedEffect
        loadError = null
        // 好友 + 逐个 profile 富化收敛到 data 层投影（A-1）；profile 失败为 null，UI 单独标记。
        runCatching { r.contactFriendsWithProfiles() }
            .onSuccess { contacts = it }
            .onFailure { loadError = it.message ?: it.toString() }
    }

    WxScreen {
        WxHomeTopBar(
            title = "通讯录",
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { nav.push(WxPage.SEARCH) },
                    icon = WxIcons.Nav.Search,
                    contentDescription = "搜索",
                )
                Spacer(Modifier.width(8.dp))
                WxButtons.WxNavIconButton(
                    onClick = { nav.push(WxPage.NEWFRIENDS) },
                    icon = WxIcons.Nav.PlusCircle,
                    contentDescription = "添加朋友",
                )
            },
        )

        when {
            repo == null -> WxEmpty(
                title = "核心未就绪",
                desc = "没有打开本地核心，通讯录不显示任何演示联系人。",
            )
            loadError != null -> Column(
                Modifier.weight(1f).fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                WxEmpty(title = "通讯录加载失败", desc = loadError)
                WxButtons.WxGreenButton(
                    text = "重试",
                    onClick = { refreshKey += 1 },
                    modifier = Modifier.padding(horizontal = 32.dp).fillMaxWidth(),
                )
            }
            contacts == null -> Box(
                Modifier.weight(1f).fillMaxWidth(),
                contentAlignment = Alignment.Center,
            ) {
                CircularProgressIndicator(color = WxColor.green)
            }
            else -> {
                val all = contacts.orEmpty()
                val starred = all.filter { it.friend.starred }
                val regular = all.filterNot { it.friend.starred }
                LazyColumn(Modifier.weight(1f).fillMaxSize()) {
                    item {
                        Column(Modifier.fillMaxWidth().background(WxColor.card)) {
                            ContactFunctionRow("新的朋友", WxIcons.Contacts.NewFriend, WxColor.orange) {
                                nav.push(WxPage.NEWFRIENDS)
                            }
                            WxDivider(insetStart = 54.dp)
                            ContactFunctionRow("仅聊天的朋友", WxIcons.Contacts.ChatOnlyFriend, WxColor.orange) {
                                toast("未实现：服务端没有仅聊天好友投影")
                            }
                            WxDivider(insetStart = 54.dp)
                            ContactFunctionRow("群聊", WxIcons.Contacts.GroupChat, WxColor.green) {
                                toast("未实现：群聊列表尚未接真实数据")
                            }
                            WxDivider(insetStart = 54.dp)
                            ContactFunctionRow("标签", WxIcons.Contacts.Tag, WxColor.blue) {
                                toast("未实现：联系人标签写接口未接")
                            }
                            WxDivider(insetStart = 54.dp)
                            ContactFunctionRow("订阅号", WxIcons.Contacts.Subscription, WxColor.blue) {
                                toast("未实现：公众号域服务端没有路由")
                            }
                            WxDivider(insetStart = 54.dp)
                            ContactFunctionRow("服务通知", WxIcons.Contacts.ServiceNotify, WxColor.blueNotify) {
                                toast("未实现：服务通知没有真实来源")
                            }
                        }
                    }

                    if (all.isEmpty()) {
                        item {
                            WxEmpty(
                                title = "还没有好友",
                                desc = "点右上角 + 输入对方用户 ID 发起好友申请。",
                            )
                        }
                    }

                    if (starred.isNotEmpty()) {
                        item { WxButtons.WxSectionBandV3("星标朋友") }
                        items(starred, key = { "star-${it.friend.friendId}" }) { row ->
                            ContactRow(row = row, onClick = { nav.push(WxPage.PROFILE, row.friend.friendId) })
                        }
                    }

                    if (regular.isNotEmpty()) {
                        item { WxButtons.WxSectionBandV3("全部好友") }
                        items(regular, key = { "contact-${it.friend.friendId}" }) { row ->
                            ContactRow(row = row, onClick = { nav.push(WxPage.PROFILE, row.friend.friendId) })
                        }
                    }
                }
            }
        }

        WxTabBar(
            active = WxPage.CONTACTS,
            onSelect = { nav.switchTab(it) },
            discoverDot = false,
        )
    }
}

@Composable
private fun ContactRow(
    row: ContactFriendWithProfile,
    onClick: () -> Unit,
) {
    val friend = row.friend
    val profile = row.profile
    val displayName = profile?.name?.takeIf { it.isNotBlank() }
        ?: friend.remark.takeIf { it.isNotBlank() }
        ?: friend.friendId
    WxCell(
        label = displayName,
        sublabel = if (profile == null) "资料读取失败 · ${friend.friendId}" else null,
        icon = { WxAvatar(size = WxDimen.avatar, radius = WxDimen.radiusSm) },
        showChevron = false,
        border = false,
        onClick = onClick,
    )
    WxDivider(insetStart = 68.dp)
}

/** 02 功能行：33dp 彩色圆角方块 + 白色字形 + 17sp 文案；PNG 实测无 chevron。 */
@Composable
private fun ContactFunctionRow(
    label: String,
    icon: ImageVector,
    bg: Color,
    onClick: () -> Unit,
) {
    WxCell(
        label = label,
        // 02 功能行方块稿面填充≈36.5dp（清单令牌 33dp，本轮按稿面显式传 36.5dp）；内部白字形按 WxIconSquare 的 0.55 比例。
        icon = { WxIconSquare(icon = icon, bg = bg, size = 36.5.dp) },
        showChevron = false,
        border = false,
        onClick = onClick,
    )
}

/* 02 底部 Tab 统一使用公共 WxComponents.WxTabBar（见 ContactsPage 调用处）。 */

/* ================================================================== 好友资料 */

/**
 * 好友资料（PROFILE）：真实 `GET /api/profile/{id}`。
 *
 * 服务端公开投影只有 user_id/name/avatar；签名仅本人可见。因此这里不显示
 * 性别/地区/手机号/共同群/动态照片等没有服务端字段的内容，避免用 UI 占位
 * 冒充资料。头像加载器尚未接入，头像仍是中性占位块。
 */
@Composable
fun ProfilePage(nav: WxNav, id: String?) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    var profile by remember { mutableStateOf<ContactProfile?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var refreshKey by remember { mutableStateOf(0) }

    LaunchedEffect(repo, id, refreshKey) {
        val r = repo ?: return@LaunchedEffect
        val uid = id?.takeIf { it.isNotBlank() } ?: return@LaunchedEffect
        error = null
        runCatching { r.contactProfile(uid) }
            .onSuccess { profile = it }
            .onFailure { error = it.message ?: it.toString() }
    }

    WxScreen {
        WxHomeTopBar(
            title = "详细资料",
            leading = {
                WxButtons.WxNavIconButton(
                    onClick = { nav.pop() },
                    icon = WxIcons.Nav.Back,
                    contentDescription = "返回",
                )
            },
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { toast("未实现：联系人更多操作") },
                    icon = WxIcons.Nav.More,
                    contentDescription = "更多",
                )
            },
        )

        when {
            repo == null -> WxEmpty(title = "核心未就绪", desc = "没有打开本地核心，不显示演示资料。")
            id.isNullOrBlank() -> WxEmpty(title = "联系人不存在", desc = "没有传入 user_id。")
            error != null -> Column(
                Modifier.weight(1f).fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                WxEmpty(title = "资料加载失败", desc = error)
                WxButtons.WxGreenButton(
                    text = "重试",
                    onClick = { refreshKey += 1 },
                    modifier = Modifier.padding(horizontal = 32.dp).fillMaxWidth(),
                )
            }
            profile == null -> Box(
                Modifier.weight(1f).fillMaxWidth(),
                contentAlignment = Alignment.Center,
            ) {
                CircularProgressIndicator(color = WxColor.green)
            }
            else -> {
                val p = profile!!
                LazyColumn(
                    Modifier.weight(1f).fillMaxWidth(),
                    contentPadding = PaddingValues(top = 8.dp, bottom = 16.dp),
                ) {
                    item {
                        Column(
                            Modifier
                                .padding(horizontal = 8.dp)
                                .clip(RoundedCornerShape(8.dp))
                                .background(WxColor.card)
                                .padding(16.dp),
                        ) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                WxAvatar(p.name, size = 57.dp, radius = 8.dp)
                                Spacer(Modifier.width(14.dp))
                                Column(Modifier.weight(1f)) {
                                    Text(
                                        p.name.takeIf { it.isNotBlank() } ?: p.userId,
                                        style = WxType.bigTitle,
                                    )
                                    Text(
                                        "用户 ID：${p.userId}",
                                        style = WxType.idText,
                                        modifier = Modifier.padding(top = 4.dp),
                                    )
                                    if (p.signature.isNotBlank()) {
                                        Text(
                                            p.signature,
                                            style = WxType.bodySm.copy(color = WxColor.ink2),
                                            modifier = Modifier.padding(top = 6.dp),
                                        )
                                    }
                                }
                            }
                            Spacer(Modifier.height(12.dp))
                            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                WxButtons.WxGreenButton(
                                    text = "发消息",
                                    onClick = {
                                        val conv = repo?.directConvId(p.userId)
                                        if (conv.isNullOrBlank()) {
                                            toast("无法建立会话：核心未就绪")
                                        } else {
                                            nav.push(WxPage.CHAT, conv)
                                        }
                                    },
                                    modifier = Modifier.weight(1f),
                                    height = 44.dp,
                                    radius = 8.dp,
                                )
                                // 转账：把该好友 userId 作为初始收款人带入转账流程（prepare 由服务端校验）。
                                Box(
                                    Modifier
                                        .weight(1f)
                                        .height(44.dp)
                                        .clip(RoundedCornerShape(8.dp))
                                        .border(1.dp, WxColor.switchOn, RoundedCornerShape(8.dp))
                                        .clickable { nav.push(WxPage.TRANSFER, p.userId) },
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text(
                                        "转账",
                                        color = WxColor.switchOn,
                                        fontSize = 16.sp,
                                        fontWeight = FontWeight.Medium,
                                    )
                                }
                            }
                        }
                    }

                    item { Spacer(Modifier.height(8.dp)) }

                    item {
                        Column(
                            Modifier
                                .padding(horizontal = 8.dp)
                                .clip(RoundedCornerShape(8.dp))
                                .background(WxColor.card),
                        ) {
                            WxCell(
                                label = "备注和标签",
                                sublabel = "未实现：备注写接口未接",
                                showChevron = false,
                                onClick = { toast("未实现：备注写接口未接") },
                            )
                            WxCell(
                                label = "朋友权限",
                                sublabel = "未实现：权限接口未接",
                                showChevron = false,
                                onClick = { toast("未实现：权限接口未接") },
                            )
                            WxCell(
                                label = "音视频通话",
                                sublabel = "未实现：通话媒体面未接",
                                showChevron = false,
                                onClick = { toast("未实现：通话媒体面未接") },
                            )
                        }
                    }
                }
            }
        }
    }
}

/* ================================================================== 新的朋友 */

/**
 * 新的朋友（NEWFRIENDS）。
 *
 * 真实数据：`friend.requests.incoming/outgoing` + `friend.request.accept/decline/create`。
 * 服务端没有“按 WxLike 号/手机号搜人”的公开路由，所以添加朋友只接受对方 user_id；
 * 输入登录名不会在前端猜成 id，也不会伪造“已发送”。
 */
@Composable
fun NewFriendsPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()

    var incoming by remember { mutableStateOf<List<ContactFriendRequestDetail>?>(null) }
    var outgoing by remember { mutableStateOf<List<ContactFriendRequestDetail>?>(null) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var refreshKey by remember { mutableStateOf(0) }
    var myId by remember { mutableStateOf("") }
    var query by remember { mutableStateOf("") }

    var showAdd by remember { mutableStateOf(false) }
    var targetId by remember { mutableStateOf("") }
    var requestMessage by remember { mutableStateOf("") }
    var addError by remember { mutableStateOf<String?>(null) }
    var adding by remember { mutableStateOf(false) }
    var actingId by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(repo, refreshKey) {
        val r = repo ?: return@LaunchedEffect
        loadError = null
        // 申请 + 对方 profile 富化收敛到 data 层投影（A-1）；profile 失败为 null，UI 回退 uid。
        runCatching {
            myId = r.session().userId
            val inc = r.contactIncomingRequestsWithProfiles()
            val out = r.contactOutgoingRequestsWithProfiles()
            inc to out
        }.onSuccess { (inc, out) ->
            incoming = inc
            outgoing = out
        }.onFailure { loadError = it.message ?: it.toString() }
    }

    fun refresh() { refreshKey += 1 }

    fun accept(req: ContactFriendRequestDetail) {
        val r = repo ?: return
        if (actingId != null) return
        actingId = req.id
        scope.launch {
            runCatching { r.acceptFriendRequest(req.id) }
                .onSuccess {
                    toast("已添加好友")
                    refresh()
                }
                .onFailure { toast("接受失败：${it.message ?: it}") }
            actingId = null
        }
    }

    fun decline(req: ContactFriendRequestDetail) {
        val r = repo ?: return
        if (actingId != null) return
        actingId = req.id
        scope.launch {
            runCatching { r.declineFriendRequest(req.id) }
                .onSuccess {
                    toast("已拒绝")
                    refresh()
                }
                .onFailure { toast("拒绝失败：${it.message ?: it}") }
            actingId = null
        }
    }

    fun submitRequest() {
        val r = repo ?: return
        val uid = targetId.trim()
        if (uid.isEmpty()) {
            addError = "请输入对方 user_id"
            return
        }
        if (adding) return
        adding = true
        addError = null
        scope.launch {
            runCatching { r.createFriendRequest(uid, requestMessage.trim()) }
                .onSuccess {
                    showAdd = false
                    targetId = ""
                    requestMessage = ""
                    toast("好友申请已发送")
                    refresh()
                }
                .onFailure { addError = "发送失败：${it.message ?: it}" }
            adding = false
        }
    }

    fun matches(req: ContactFriendRequestDetail): Boolean {
        val q = query.trim()
        if (q.isEmpty()) return true
        return req.fromUid.contains(q, true) ||
            req.toUid.contains(q, true) ||
            (req.profile?.name?.contains(q, true) == true)
    }

    WxScreen {
        WxHomeTopBar(
            title = "新的朋友",
            leading = {
                WxButtons.WxNavIconButton(
                    onClick = { nav.pop() },
                    icon = WxIcons.Nav.Back,
                    contentDescription = "返回",
                )
            },
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { showAdd = true },
                    icon = WxIcons.Nav.PlusCircle,
                    contentDescription = "添加朋友",
                )
            },
        )

        when {
            repo == null -> WxEmpty(
                title = "核心未就绪",
                desc = "没有打开本地核心，新的朋友不显示任何演示申请。",
            )
            loadError != null -> Column(
                Modifier.weight(1f).fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                WxEmpty(title = "好友申请加载失败", desc = loadError)
                WxButtons.WxGreenButton(
                    text = "重试",
                    onClick = { refresh() },
                    modifier = Modifier.padding(horizontal = 32.dp).fillMaxWidth(),
                )
            }
            incoming == null || outgoing == null -> Box(
                Modifier.weight(1f).fillMaxWidth(),
                contentAlignment = Alignment.Center,
            ) {
                CircularProgressIndicator(color = WxColor.green)
            }
            else -> {
                val inc = incoming.orEmpty().filter { matches(it) }
                val out = outgoing.orEmpty().filter { matches(it) }
                LazyColumn(
                    Modifier.weight(1f).fillMaxWidth().navigationBarsPadding(),
                    contentPadding = PaddingValues(top = 8.dp, bottom = 16.dp),
                ) {
                    item {
                        WxButtons.WxSearchFieldV3(
                            value = query,
                            onValueChange = { query = it },
                            hint = "搜索姓名 / 用户 ID",
                            height = 32.dp,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                        )
                    }
                    item {
                        Column(
                            Modifier
                                .padding(horizontal = 8.dp)
                                .clip(RoundedCornerShape(8.dp))
                                .background(WxColor.card),
                        ) {
                            WxCell(
                                label = "添加朋友",
                                sublabel = "输入对方 user_id 发起申请",
                                icon = { WxIconSquare(WxIcons.Contacts.NewFriend, WxColor.green, 33.dp) },
                                showChevron = false,
                                onClick = { showAdd = true },
                            )
                        }
                    }

                    item { Spacer(Modifier.height(8.dp)) }
                    item { WxButtons.WxSectionBandV3(text = "收到的申请 · ${inc.size}") }
                    if (inc.isEmpty()) {
                        item {
                            WxEmpty(title = "没有待处理申请", desc = "对方发起申请后会出现在这里。")
                        }
                    } else {
                        items(inc, key = { "in-${it.id}" }) { req ->
                            val name = req.profile?.name?.takeIf { it.isNotBlank() } ?: req.fromUid
                            WxCell(
                                label = name,
                                sublabel = req.message.ifBlank { "请求添加你为好友" },
                                icon = { WxAvatar(name, size = 33.dp, radius = 8.dp) },
                                showChevron = false,
                                trailing = {
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        WxButtons.WxAddButton(
                                            onClick = { decline(req) },
                                            text = "拒绝",
                                            enabled = actingId == null,
                                        )
                                        Spacer(Modifier.width(6.dp))
                                        WxButtons.WxAddButton(
                                            onClick = { accept(req) },
                                            text = if (actingId == req.id) "处理中" else "接受",
                                            enabled = actingId == null,
                                        )
                                    }
                                },
                            )
                        }
                    }

                    item { Spacer(Modifier.height(8.dp)) }
                    item { WxButtons.WxSectionBandV3(text = "我发出的申请 · ${out.size}") }
                    if (out.isEmpty()) {
                        item {
                            WxEmpty(title = "还没有发出申请", desc = "点“添加朋友”输入对方 user_id。")
                        }
                    } else {
                        items(out, key = { "out-${it.id}" }) { req ->
                            val name = req.profile?.name?.takeIf { it.isNotBlank() } ?: req.toUid
                            WxCell(
                                label = name,
                                sublabel = when (req.status) {
                                    "pending" -> "等待对方通过"
                                    "accepted" -> "已通过"
                                    "declined" -> "已拒绝"
                                    else -> req.status
                                },
                                icon = { WxAvatar(name, size = 33.dp, radius = 8.dp) },
                                showChevron = false,
                            )
                        }
                    }

                    item {
                        Text(
                            "当前账号 user_id：$myId",
                            style = WxType.caption,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                        )
                    }
                }
            }
        }

        WxSheet(visible = showAdd, onDismiss = { if (!adding) showAdd = false }) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp)) {
                Text("添加朋友", style = WxType.bigTitle)
                Spacer(Modifier.height(12.dp))
                WxButtons.WxSearchFieldV3(
                    value = targetId,
                    onValueChange = { targetId = it.trim() },
                    hint = "对方 user_id（16 位十六进制）",
                    height = 42.dp,
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(10.dp))
                WxButtons.WxSearchFieldV3(
                    value = requestMessage,
                    onValueChange = { requestMessage = it },
                    hint = "验证消息（可选）",
                    height = 42.dp,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (addError != null) {
                    Text(
                        addError.orEmpty(),
                        style = WxType.caption.copy(color = WxColor.red),
                        modifier = Modifier.padding(top = 8.dp),
                    )
                }
                Spacer(Modifier.height(14.dp))
                WxButtons.WxGreenButton(
                    text = if (adding) "发送中…" else "发送申请",
                    onClick = { submitRequest() },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = !adding,
                )
                Spacer(Modifier.height(8.dp))
                WxCell(label = "取消", showChevron = false, onClick = { if (!adding) showAdd = false })
            }
        }
    }
}
