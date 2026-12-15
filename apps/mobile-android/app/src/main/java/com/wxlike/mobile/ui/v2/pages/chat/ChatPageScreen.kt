package com.wxlike.mobile.ui.v2.pages.chat

import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.feature.voice.VoiceRecorderController
import com.wxlike.mobile.ui.feature.voice.VoiceRecorderHost
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.BuiltInEmojiPanel
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxChatInputBar
import com.wxlike.mobile.ui.v2.data.chat.ChatRepositoryAdapter

/**
 * 聊天详情（CHAT）。
 *
 * 数据来源（仅真实通道，不回退演示数据）：
 *  - repo != null：CoreRepository.history(conv,0,30) 拉历史、markRead、sendText 持久 outbox、
 *    图片选择发送、失败重试；会话标题/群属性来自 conversations()。
 *  - repo == null 或 conv == null：只读/空态，不渲染任何伪造消息或群系统流。
 *  - 附件面板中无 FFI/服务端通道的动作（拍摄/名片/文件/音乐等）点击只给具体缺失层原因。
 *
 * B-1 拆分：本文件只保留入口与页面骨架；纯状态/规则在 [ChatLogic.kt]，气泡在 [ChatBubbles.kt]，
 * 覆盖层/附件面板在 [ChatOverlays.kt]，对话框在 [ChatDialogs.kt]，底部条在 [ChatBars.kt]，
 * 动作编排见 [ChatActions.kt]。对外签名与 WxNav 三处调用保持不变。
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

    // 页面唯一 UiState（ChatLogic.kt）；本地乐观气泡列表因需原地增删改，保留为 SnapshotStateList。
    val uiState = remember { mutableStateOf(ChatPageUiState()) }
    var ui by uiState
    val localBubbles = remember { mutableStateListOf<LocalSentBubble>() }
    val voiceRecorder = remember { VoiceRecorderController() }
    val listState = rememberLazyListState()

    val actions = remember(repo, chatRepo, scope, chatId, nav, context, toast) {
        ChatPageActions(repo, chatRepo, scope, chatId, nav, context, toast, uiState, localBubbles)
    }

    // 进入会话：读登录态、真实标题/群属性、上报已读、拉历史。
    LaunchedEffect(repo, chatId, ui.refreshKey) {
        val r = repo ?: return@LaunchedEffect
        val chat = chatRepo ?: return@LaunchedEffect
        val id = chatId ?: return@LaunchedEffect
        ui = ui.copy(loading = true, historyError = null)
        runCatching { r.session() }.onSuccess { ui = ui.copy(userId = it.userId) }
        runCatching { r.me() }.onSuccess { ui = ui.copy(myName = it.name) }
        runCatching { chat.conversations() }.onSuccess { rows ->
            val c = rows.firstOrNull { it.conv == id }
            ui = ui.copy(
                realTitle = c?.title,
                realGroup = computeIsGroup(c?.kind, c?.members ?: 0),
                realMembers = c?.members?.toInt() ?: 0,
                realUnread = c?.unread?.toInt() ?: 0,
            )
        }
        runCatching { chat.markRead(id) }
        runCatching { chat.history(id, 0L, 30L) }
            .onSuccess { page ->
                ui = ui.copy(realMessages = page.messages)
                // 历史权威返回后，清掉仅处于排队中的本地气泡（失败气泡保留以便重试）。
                localBubbles.removeAll { shouldDropQueuedAfterHistory(it.status) }
            }
            .onFailure { ui = ui.copy(historyError = it.message ?: it.toString()) }
        ui = ui.copy(loading = false)
    }

    val bubbles: List<ChatBubble> = mergeChatBubbles(
        ui.realMessages ?: emptyList(),
        localBubbles,
        ui.userId,
        realMapper = { m, uid -> m.toChatBubble(uid) },
        localMapper = { it.toChatBubble() },
    )

    LaunchedEffect(bubbles.size, chatId) {
        if (bubbles.isNotEmpty()) listState.scrollToItem(bubbles.lastIndex)
    }

    val isGroup = ui.realGroup
    val groupTitle = buildGroupTitle(ui.realTitle, chatId, isGroup, ui.realMembers)
    val groupUnread = groupUnreadLabel(isGroup, ui.realUnread)
    val groupMuted = ui.realMuted

    // Paparazzi 快照环境无 ActivityResultRegistryOwner，此时不创建选图器；真机正常创建。
    val imagePicker = if (LocalActivityResultRegistryOwner.current != null) {
        rememberLauncherForActivityResult(
            contract = ActivityResultContracts.PickVisualMedia(),
        ) { uri -> if (uri != null) actions.sendImageUri(uri) }
    } else {
        null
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
                onTitle = { nav.push(WxDestination.GroupInfo) },
                onMore = { nav.push(WxDestination.ChatSettings) },
            )
            chatId == null -> ChatEmptyNavBar(
                onBack = { nav.pop() },
                onMore = { nav.push(WxDestination.ChatSettings) },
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
                                .clickable { ui = ui.copy(showSearch = true) },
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
                ui.historyError != null && ui.realMessages == null -> ChatHistoryErrorPane(
                    message = ui.historyError.orEmpty(),
                    onRetry = { ui = ui.copy(refreshKey = ui.refreshKey + 1) },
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
                                    if (ui.loading) "正在加载历史消息…" else "暂无消息",
                                    style = WxType.caption.copy(color = WxColor.value),
                                )
                            }
                        }
                    }
                    items(bubbles, key = { it.key }) { b ->
                        ChatBubbleRow(
                            b = b,
                            chatTitle = groupTitle,
                            myName = ui.myName,
                            repository = repo,
                            onRetry = { cb -> localBubbles.firstOrNull { it.key == cb.key }?.let { actions.retryLocal(it) } },
                            onAction = { action, cb -> actions.onMessageAction(action, cb) },
                        )
                    }
                }
            }
            // 附件面板展开时，正文区变为透明点击收起层（02 稿面无明显遮罩压暗）。
            if (ui.showAttach) {
                Box(
                    Modifier
                        .fillMaxSize()
                        .clickable { ui = ui.copy(showAttach = false) },
                )
            }
        }

        // 回复条：长按「回复」后显示，发送走 quote_of；取消则清空。
        val quote = ui.replyTo
        if (quote != null) {
            ChatQuoteReplyBar(quote) { ui = ui.copy(replyTo = null) }
        }

        // 图片分片上传真实进度：比例来自服务端分片回执偏移，非本地估算。
        val upDone = ui.uploadProgress
        if (upDone != null && ui.uploadTotal > 0L) {
            ChatUploadProgressBar(upDone, ui.uploadTotal)
        }

        // 表情草稿条：点选多个表情后先留在这里，发送时与文字合并成同一条消息。
        if (ui.draftEmoji.isNotEmpty()) {
            ChatEmojiDraftBar(ui.draftEmoji) { ui = ui.copy(draftEmoji = emptyList()) }
        }

        // 底部输入栏（v4 组件：52dp、#F8F8F8、顶 1px #E5E5E5）
        WxChatInputBar(
            value = ui.input,
            onValueChange = { ui = ui.copy(input = it) },
            readOnlyHint = readOnlyBar,
            onVoice = {
                ui = ui.copy(showAttach = false, showEmoji = false)
                voiceRecorder.open(repo, chatId, readOnlyBar) { toast(it) }
            },
            onEmoji = {
                if (readOnlyBar || repo == null || chatId == null) {
                    toast("当前会话为只读，无法发送表情")
                } else {
                    ui = ui.copy(showAttach = false, showEmoji = !ui.showEmoji)
                }
            },
            onPlus = {
                ui = ui.copy(showEmoji = false, showAttach = !ui.showAttach)
            },
            onSend = { actions.sendText() },
            // 表情草稿非空时输入栏也显示绿色发送钮（纯表情草稿无需先输入文字）。
            canSend = ui.draftEmoji.isNotEmpty(),
            trailingIcon = if (ui.showAttach) WxIconsV4.Chat.Mic else null,
        )

        if (ui.showEmoji) {
            BuiltInEmojiPanel(
                onPick = { resId ->
                    if (ui.draftEmoji.size >= 30) {
                        toast("一条消息最多添加 30 个表情")
                    } else {
                        ui = ui.copy(draftEmoji = ui.draftEmoji + resId)
                    }
                },
                onDismiss = { ui = ui.copy(showEmoji = false) },
            )
        } else if (ui.showAttach) {
            // 02 附件面板：流式置于输入栏之下，保证输入栏始终在面板之上。
            ChatAttachPanelV4(
                onDismiss = { ui = ui.copy(showAttach = false) },
                onPick = { label ->
                    actions.onAttachPick(label) {
                        imagePicker?.launch(
                            PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                        )
                    }
                },
            )
        } else if (readOnlyBar) {
            ChatHomeSafeArea()
        }
    }

    // 转发目标选择（仅单条转发；服务端无合并转发路由，合并转发在报告中记 BLOCKED）。
    ChatForwardDialog(
        target = ui.forwardTarget,
        busy = ui.forwardBusy,
        convs = ui.forwardConvs,
        onDismiss = { ui = ui.copy(forwardTarget = null) },
        onPick = { c -> actions.doForward(c) },
    )

    // 撤回确认：服务端强制作者身份与时间窗，失败由 doRecall 弹真实错误。
    ChatRecallDialog(
        target = ui.recallTarget,
        onConfirm = { actions.doRecall() },
        onDismiss = { ui = ui.copy(recallTarget = null) },
    )

    // 收藏确认：写入服务端 favorites 快照（favorite.message.add）。
    ChatFavoriteDialog(
        target = ui.favoriteTarget,
        onConfirm = { actions.doFavorite() },
        onDismiss = { ui = ui.copy(favoriteTarget = null) },
    )

    // 会话内搜索：服务端全局搜索后按 conv 过滤；无 conv 范围参数。
    ChatSearchDialog(
        visible = ui.showSearch,
        query = ui.searchQuery,
        results = ui.searchResults,
        loading = ui.searchLoading,
        onQueryChange = { ui = ui.copy(searchQuery = it) },
        onSearch = { actions.runSearch() },
        onDismiss = {
            ui = ui.copy(showSearch = false, searchResults = emptyList(), searchQuery = "")
        },
    )

    // 语音录音弹层（独立 feature 文件 + StateHolder）；发送成功（进入持久 outbox）后刷新历史。
    VoiceRecorderHost(
        controller = voiceRecorder,
        conv = chatId,
        repository = repo,
        onSent = { ui = ui.copy(refreshKey = ui.refreshKey + 1) },
    )
}
