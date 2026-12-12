package com.wxlike.mobile.ui.v2.pages

import android.net.Uri
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxBrand
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxHomeTopBar
import com.wxlike.mobile.ui.v2.components.WxPhoto
import com.wxlike.mobile.ui.v2.components.WxBrandIcons
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIconSquare
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxChatInputBar
import com.wxlike.mobile.ui.v2.components.WxSheet
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.components.WxTextField
import com.wxlike.mobile.ui.v2.data.WxMe
import com.wxlike.mobile.ui.v2.data.WxMessage
import com.wxlike.mobile.ui.v2.data.wxMessages
import com.wxlike.mobile.ui.v2.data.wxPerson
import com.wxlike.mobile.ui.v2.data.wxChats
import com.wxlike.mobile.ui.v2.data.wxChatTools
import uniffi.wxlike_ffi.ChatMessage
import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiFriendRequest
import uniffi.wxlike_ffi.FfiProfile
import uniffi.wxlike_ffi.OutboxState
import kotlinx.coroutines.launch

// A 组：聊天详情 / 通讯录 / 好友资料 / 新的朋友（负责人：子代理 A）

/* ================================================================== 聊天详情 */

/**
 * 聊天详情（CHAT，v4 四态承载：01 聊天空态 / 02 聊天附件面板 / 04 群聊详情；03 群聊信息见 GroupInfoPage）。
 *
 * 数据来源（真实能力不回退假数据）：
 *  - repo != null：CoreRepository.history(conv,0,30) 拉历史、markRead、sendText 持久 outbox、
 *    图片选择发送、失败重试；会话标题/群属性来自 conversations()。
 *  - repo == null：截图/演示态。arg == null 为「新会话」空态（01）；__group__ 为仅截图台使用的
 *    群聊演示态（04，固定系统消息流）；__attach__ 为仅截图台使用的附件面板展开态（02）。
 *    两个魔法 arg 仅截图台传入，正常导航（真实 arg 或 null）均不命中，不影响真实行为。
 */
@Composable
fun ChatPage(nav: WxNav, conv: String?) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()

    // —— 仅截图台使用的调试开关（shoot-all.sh 传入）；正常导航不会出现这两个值。 ——
    val debugAttach = conv == DEBUG_ARG_ATTACH
    val debugGroup = conv == DEBUG_ARG_GROUP
    val debugMode = debugAttach || debugGroup
    val chatId: String? = conv?.takeIf { it.isNotBlank() && !debugMode }

    var userId by remember { mutableStateOf<String?>(null) }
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
    var sending by remember { mutableStateOf(false) }
    var sendError by remember { mutableStateOf<String?>(null) }
    val localBubbles = remember { mutableStateListOf<LocalSentBubble>() }
    var localSeq by remember { mutableStateOf(0) }

    var showAttach by remember { mutableStateOf(debugAttach) }
    val listState = rememberLazyListState()

    // 进入会话：读登录态、真实标题/群属性、上报已读、拉历史。
    LaunchedEffect(repo, chatId, refreshKey) {
        val r: CoreRepository = repo ?: return@LaunchedEffect
        val id = chatId ?: return@LaunchedEffect
        loading = true
        historyError = null
        runCatching { r.session() }.onSuccess { userId = it.userId }
        runCatching { r.conversations() }.onSuccess { page ->
            val c = page.conversations.firstOrNull { it.conv == id }
            realTitle = c?.title
            realGroup = c?.kind?.contains("group", ignoreCase = true) == true || (c?.members ?: 0) > 2
            realMembers = c?.members?.toInt() ?: 0
            realUnread = c?.unread?.toInt() ?: 0
        }
        runCatching { r.markRead(id) }
        runCatching { r.history(id, 0L, 30L) }
            .onSuccess { page ->
                realMessages = page.messages
                // 历史权威返回后，清掉仅处于排队中的本地气泡（失败气泡保留以便重试）。
                localBubbles.removeAll { it.status == 1 }
            }
            .onFailure { historyError = it.message ?: it.toString() }
        loading = false
    }

    val demoChat = remember(chatId) { chatId?.let { id -> wxChats.firstOrNull { it.id == id } } }
    val demoMessages = remember(chatId) { if (chatId != null) wxMessages[chatId].orEmpty() else emptyList() }
    val bubbles: List<ChatBubble> = buildList {
        if (repo != null && chatId != null) {
            realMessages?.forEach { add(it.toChatBubble(userId)) }
        } else if (chatId != null) {
            demoMessages.forEach { add(it.toChatBubble()) }
        }
        localBubbles.forEach { add(it.toChatBubble()) }
    }

    LaunchedEffect(bubbles.size, chatId) {
        if (bubbles.isNotEmpty()) listState.scrollToItem(bubbles.lastIndex)
    }

    val isGroup = debugGroup || realGroup || (repo == null && demoChat?.isGroup == true)
    val groupTitle: String = when {
        debugGroup -> GROUP_DEMO_TITLE
        isGroup -> {
            val base = realTitle?.takeIf { it.isNotBlank() && it != chatId }
                ?: demoChat?.name
                ?: chatId.orEmpty()
            val members = if (realMembers > 0) realMembers else (demoChat?.members ?: 0)
            if (members > 0) "$base($members)" else base
        }
        else -> realTitle?.takeIf { it.isNotBlank() && it != chatId }
            ?: if (repo != null) chatId.orEmpty() else wxPerson(chatId).name
    }
    val groupUnread: String? = when {
        debugGroup -> GROUP_DEMO_UNREAD
        isGroup -> {
            val n = if (realUnread > 0) realUnread else (demoChat?.unread ?: 0)
            if (n > 0) n.toString() else null
        }
        else -> null
    }
    val groupMuted = debugGroup || realMuted || (repo == null && demoChat?.muted == true)

    fun sendText() {
        val id = chatId ?: return
        val text = input.trim()
        val r = repo ?: run { toast("未连接本地核心，无法发送"); return }
        if (text.isEmpty() || sending) return
        sending = true
        sendError = null
        val newId = localSeq++
        val bubble = LocalSentBubble(
            id = newId,
            key = "local-$newId",
            text = text,
            status = 0,
            error = "",
            taskId = "",
        )
        localBubbles.add(bubble)
        scope.launch {
            try {
                val outcome = r.sendText(id, text)
                val idx = localBubbles.indexOfFirst { it.id == bubble.id }
                if (outcome.state == OutboxState.FAILED) {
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
        val r = repo ?: return
        val id = chatId ?: return
        scope.launch {
            try {
                if (b.taskId.isNotBlank()) r.retryOutbox(b.taskId) else r.sendText(id, b.text)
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
        val r = repo ?: run { toast("未连接本地核心，无法发送图片"); return }
        scope.launch {
            sending = true
            sendError = null
            try {
                val outcome = r.sendImage(id, uri)
                val newId = localSeq++
                if (outcome.state == OutboxState.FAILED) {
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

    // Paparazzi 快照环境无 ActivityResultRegistryOwner，此时不创建选图器；真机正常创建。
    val imagePicker = if (LocalActivityResultRegistryOwner.current != null) {
        rememberLauncherForActivityResult(
            contract = ActivityResultContracts.PickVisualMedia(),
        ) { uri -> if (uri != null) sendImageUri(uri) }
    } else {
        null
    }

    // 01 空态 / 04 群聊：只读提示态；02 附件面板：稿面输入框为空（可编辑态，右侧麦克风由组件缺失，见汇报）。
    val readOnlyBar = debugGroup || (repo == null && !debugAttach)

    WxScreen(bg = WxColor.pageBg) {
        when {
            debugGroup || (isGroup && chatId != null) -> ChatGroupNavBar(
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
                    Icon(
                        WxIconsV4.Nav.More,
                        contentDescription = "更多",
                        tint = WxColor.ink,
                        modifier = Modifier.size(CHAT_NAV_RIGHT_ICON),
                    )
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
                debugGroup -> GroupSystemStream()
                chatId == null -> Unit // 01 空态：#EFEFEF 全屏空白，无任何占位字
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
                                    if (repo != null && loading) "正在加载历史消息…" else "暂无消息",
                                    style = WxType.caption.copy(color = WxColor.value),
                                )
                            }
                        }
                    }
                    items(bubbles, key = { it.key }) { b ->
                        ChatBubbleRow(
                            b = b,
                            chatTitle = groupTitle,
                            onRetry = { cb -> localBubbles.firstOrNull { it.key == cb.key }?.let { retryLocal(it) } },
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

        // 底部输入栏（v4 组件：52dp、#F8F8F8、顶 1px #E5E5E5）
        WxChatInputBar(
            value = input,
            onValueChange = { input = it },
            readOnlyHint = readOnlyBar,
            onVoice = { toast("语音输入暂未接入（DE-2）") },
            onEmoji = { toast("表情面板演示") },
            onPlus = { showAttach = !showAttach },
            onSend = { sendText() },
            trailingIcon = if (showAttach) WxIconsV4.Chat.Mic else null,
        )

        if (showAttach) {
            // 02 附件面板：流式置于输入栏之下，保证输入栏始终在面板之上。
            ChatAttachPanelV4(
                onDismiss = { showAttach = false },
                onPick = { toast("演示模式") },
            )
        } else if (readOnlyBar) {
            ChatHomeSafeArea()
        }
    }
}

/* ---------------- v4 聊天页私有控件（组件库未覆盖的稿面布局；颜色一律走 WxColor 令牌） ---------------- */

private const val DEBUG_ARG_ATTACH = "__attach__" // 仅截图台：02 附件面板默认展开
private const val DEBUG_ARG_GROUP = "__group__"   // 仅截图台：04 群聊详情演示态
private const val GROUP_DEMO_TITLE = "PPT夜校培训班(376)"
private const val GROUP_DEMO_UNREAD = "865"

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
private val ATTACH_PANEL_H = 319.dp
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
            Row(horizontalArrangement = Arrangement.spacedBy(ATTACH_GAP_X)) {
                ATTACH_ITEMS_V4.take(4).forEach { (label, icon) ->
                    AttachTileV4(label, icon) { onPick(label) }
                }
            }
            Spacer(Modifier.height(ATTACH_GAP_Y))
            Row(horizontalArrangement = Arrangement.spacedBy(ATTACH_GAP_X)) {
                ATTACH_ITEMS_V4.drop(4).forEach { (label, icon) ->
                    AttachTileV4(label, icon) { onPick(label) }
                }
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

/* ---------------- 04 群聊系统消息流（无气泡；时间戳 12sp #B2B2B2，系统文案 15sp，人名/引号内 #576B95） ---------------- */

private val GROUP_STREAM_TOP = 18.dp
private val GROUP_STREAM_BOTTOM = 20.dp
private val GROUP_TS_V = 10.dp
private val GROUP_MSG_H = 40.dp
private val GROUP_MSG_V = 13.3.dp
private val GROUP_PRIVACY_H = 40.dp
private val GROUP_PRIVACY_V = 10.dp

private data class GroupSysLine(
    val time: String? = null,
    val text: AnnotatedString? = null,
    val privacy: Boolean = false,
)

@Composable
private fun GroupSystemStream() {
    val lines = remember { buildGroupSysLines() }
    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(WxColor.pageBg),
        contentPadding = PaddingValues(top = GROUP_STREAM_TOP, bottom = GROUP_STREAM_BOTTOM),
    ) {
        items(lines, key = { it.hashCode() }) { line ->
            when {
                line.time != null -> Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = GROUP_TS_V),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = line.time,
                        fontSize = 12.sp,
                        color = WxColor.ink3,
                        textAlign = TextAlign.Center,
                    )
                }
                line.privacy -> Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GROUP_PRIVACY_H, vertical = GROUP_PRIVACY_V),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = line.text!!,
                        fontSize = 13.sp,
                        color = WxColor.value,
                        textAlign = TextAlign.Center,
                        lineHeight = 19.5.sp,
                    )
                }
                else -> Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GROUP_MSG_H, vertical = GROUP_MSG_V),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = line.text!!,
                        fontSize = 15.sp,
                        color = WxColor.value,
                        textAlign = TextAlign.Center,
                        lineHeight = 21.sp,
                    )
                }
            }
        }
    }
}

private fun buildGroupSysLines(): List<GroupSysLine> = listOf(
    GroupSysLine(time = "12月1日 17:54"),
    GroupSysLine(text = groupInviteText("半岛茶", "🐟")),
    GroupSysLine(time = "12月1日 18:16"),
    GroupSysLine(text = groupInviteText("半岛茶", "他山攻错")),
    GroupSysLine(time = "昨天 15:01"),
    GroupSysLine(text = groupInviteText("半岛茶", "MOA")),
    GroupSysLine(time = "昨天 15:15"),
    GroupSysLine(text = groupInviteText("半岛茶", "冬令时")),
    GroupSysLine(
        privacy = true,
        text = buildAnnotatedString {
            append("\"冬令时\"与群里其他人都不是朋友关系，请注意隐私安全")
        },
    ),
    GroupSysLine(time = "昨天 15:33"),
    GroupSysLine(text = groupInviteText("半岛茶", "达不溜")),
    GroupSysLine(time = "昨天 15:43"),
    GroupSysLine(text = groupInviteText("半岛茶", "Sauran")),
    GroupSysLine(time = "昨天 20:57"),
    GroupSysLine(text = groupInviteText("半岛茶", "墨染画卷2008")),
)

/** 「"邀请人"邀请"被邀请人"加入了群聊」：邀请人/被邀请人蓝色 #576B95，其余灰色。 */
private fun groupInviteText(inviter: String, invitee: String): AnnotatedString = buildAnnotatedString {
    append("\"")
    withStyle(SpanStyle(color = WxColor.link)) { append(inviter) }
    append("\"邀请\"")
    withStyle(SpanStyle(color = WxColor.link)) { append(invitee) }
    append("\"加入了群聊")
}

/* 聊天工具面板图标映射：库内无专属语音/视频/位置/红包矢量，暂用最接近的 WxIcons，形状问题统一上报。 */
private fun chatToolIcon(label: String): Pair<ImageVector, Color> = when (label) {
    "相册" -> WxIcons.Nav.Camera to WxColor.tileBlue
    "拍摄" -> WxIcons.Nav.Camera to WxColor.tileGreen
    "视频通话" -> WxIcons.Discover.Live to WxColor.tileGreen
    "位置" -> WxIcons.Discover.Nearby to WxColor.tileBlue
    "红包" -> WxIcons.Wallet.Gift to WxColor.tileRed
    "转账" -> WxIcons.Wallet.CreditCard to WxColor.tileOrange
    "语音输入" -> WxIcons.Discover.Listen to WxColor.tileTeal
    "收藏" -> WxIcons.Me.Favorites to WxColor.tileOrange
    else -> WxIcons.Nav.Plus to WxColor.tileGray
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
    val demo: Boolean = false,
    val localStatus: Int = -1, // -1 非本地；0 发送中；1 已入队；2 失败
    val error: String = "",
    val taskId: String = "",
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
)

private fun WxMessage.toChatBubble(): ChatBubble = ChatBubble(
    key = "demo-$id",
    fromMe = fromMe,
    kind = kind.name.lowercase(),
    text = text,
    seed = photoSeed,
    voiceSeconds = voiceSeconds,
    cardTitle = cardTitle,
    withdrawn = false,
    sender = sender,
    demo = true,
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
private fun ChatBubbleRow(b: ChatBubble, chatTitle: String, onRetry: (ChatBubble) -> Unit) {
    if (b.kind == "system" || b.kind == "recall") {
        val label = if (b.withdrawn) "对方撤回了一条消息" else b.text.ifBlank { "系统消息" }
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
                BubbleContent(b, onRetry)
            }
            Spacer(Modifier.width(9.dp))
            WxAvatar(WxMe.name, size = 40.dp, radius = 6.dp)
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
                BubbleContent(b, onRetry)
            }
        }
    }
}

@Composable
private fun BubbleContent(b: ChatBubble, onRetry: (ChatBubble) -> Unit) {
    val bubbleBg = if (b.fromMe) WxColor.bubble else WxColor.card
    when (b.kind) {
        "text" -> TextBubble(b.text, bubbleBg)
        "image" -> ImageBubble(b)
        "voice" -> VoiceBubble(b, bubbleBg)
        "transfer" -> TransferBubble(b)
        "redpacket" -> RedPacketBubble(b)
        "file", "card" -> FileBubble(b, bubbleBg)
        "link" -> LinkBubble(b, bubbleBg)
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
        Text(text, style = WxType.body.copy(fontSize = 15.sp, color = WxColor.ink))
    }
}

@Composable
private fun ImageBubble(b: ChatBubble) {
    Column(Modifier.widthIn(max = 150.dp)) {
        WxPhoto(seed = b.seed, modifier = Modifier.size(120.dp), corner = 6.dp)
        Text(
            if (b.demo) "图片消息 · 演示占位" else "图片消息（media_id 未渲染，契约缺 DE）",
            style = WxType.caption.copy(fontSize = 9.sp),
            modifier = Modifier.padding(top = 3.dp),
        )
    }
}

@Composable
private fun VoiceBubble(b: ChatBubble, bg: Color) {
    Row(
        Modifier.widthIn(min = 96.dp, max = 180.dp).clip(RoundedCornerShape(6.dp)).background(bg)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("语音", style = WxType.bodySm)
        Spacer(Modifier.weight(1f))
        Text("${b.voiceSeconds.coerceAtLeast(1)}\"", style = WxType.bodySm.copy(fontWeight = FontWeight.Medium))
    }
}

@Composable
private fun TransferBubble(b: ChatBubble) {
    Column(
        Modifier.width(190.dp).clip(RoundedCornerShape(8.dp))
            .background(WxColor.orange.copy(alpha = 0.14f)).padding(12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("转账", style = WxType.caption)
            Spacer(Modifier.weight(1f))
            Text(b.cardTitle ?: "¥0.00", style = WxType.rowTitleSm.copy(fontWeight = FontWeight.SemiBold))
        }
        Spacer(Modifier.height(6.dp))
        Text("WxLike 支付", style = WxType.caption.copy(fontSize = 9.sp))
    }
}

@Composable
private fun RedPacketBubble(b: ChatBubble) {
    Column(
        Modifier.width(190.dp).clip(RoundedCornerShape(8.dp)).background(WxColor.red).padding(12.dp),
    ) {
        Text("红包", color = WxColor.white.copy(alpha = 0.85f), fontSize = 10.sp)
        Spacer(Modifier.height(4.dp))
        Text(
            b.cardTitle ?: "恭喜发财，大吉大利",
            color = WxColor.white,
            fontSize = 14.sp,
            fontWeight = FontWeight.SemiBold,
        )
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
                b.text.ifBlank { "文件消息" },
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
            b.text.ifBlank { "链接消息" },
            style = WxType.bodySm.copy(color = WxColor.link),
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun ChatEmojiPanel(onPick: (String) -> Unit) {
    val emojis = listOf(
        "😀", "😄", "😂", "😍", "🤔", "👍", "🙏", "🎉",
        "❤️", "🔥", "😊", "😴", "😭", "😎", "👏", "🌹",
    )
    Column(Modifier.fillMaxWidth().background(WxColor.card).padding(horizontal = 10.dp, vertical = 8.dp)) {
        emojis.chunked(8).forEach { row ->
            Row(Modifier.fillMaxWidth().padding(vertical = 2.dp)) {
                row.forEach { e ->
                    Box(
                        Modifier.weight(1f).clickable { onPick(e) }.padding(vertical = 4.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(e, fontSize = 20.sp)
                    }
                }
            }
        }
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

    var contacts by remember { mutableStateOf<List<Pair<FfiFriend, FfiProfile?>>?>(null) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var refreshKey by remember { mutableStateOf(0) }

    LaunchedEffect(repo, refreshKey) {
        val r = repo ?: return@LaunchedEffect
        loadError = null
        runCatching {
            r.friends().map { friend ->
                val profile = try {
                    r.profile(friend.friendId)
                } catch (_: Throwable) {
                    // 资料读失败不伪造姓名；至少保留 friend_id 与备注，单独标记。
                    null
                }
                friend to profile
            }
        }.onSuccess { contacts = it }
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
                val starred = all.filter { it.first.starred }
                val regular = all.filterNot { it.first.starred }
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
                        items(starred, key = { "star-${it.first.friendId}" }) { row ->
                            ContactRow(row = row, onClick = { nav.push(WxPage.PROFILE, row.first.friendId) })
                        }
                    }

                    if (regular.isNotEmpty()) {
                        item { WxButtons.WxSectionBandV3("全部好友") }
                        items(regular, key = { "contact-${it.first.friendId}" }) { row ->
                            ContactRow(row = row, onClick = { nav.push(WxPage.PROFILE, row.first.friendId) })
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
    row: Pair<FfiFriend, FfiProfile?>,
    onClick: () -> Unit,
) {
    val (friend, profile) = row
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
    var profile by remember { mutableStateOf<FfiProfile?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var refreshKey by remember { mutableStateOf(0) }

    LaunchedEffect(repo, id, refreshKey) {
        val r = repo ?: return@LaunchedEffect
        val uid = id?.takeIf { it.isNotBlank() } ?: return@LaunchedEffect
        error = null
        runCatching { r.profile(uid) }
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
                                modifier = Modifier.fillMaxWidth(),
                                height = 44.dp,
                                radius = 8.dp,
                            )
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

    var incoming by remember { mutableStateOf<List<Pair<FfiFriendRequest, FfiProfile?>>?>(null) }
    var outgoing by remember { mutableStateOf<List<Pair<FfiFriendRequest, FfiProfile?>>?>(null) }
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

    suspend fun loadProfile(uid: String): FfiProfile? = try {
        repo?.profile(uid)
    } catch (_: Throwable) {
        null
    }

    LaunchedEffect(repo, refreshKey) {
        val r = repo ?: return@LaunchedEffect
        loadError = null
        runCatching {
            myId = r.session().userId
            val inc = r.friendRequestsIncoming().map { it to loadProfile(it.fromUid) }
            val out = r.friendRequestsOutgoing().map { it to loadProfile(it.toUid) }
            inc to out
        }.onSuccess { (inc, out) ->
            incoming = inc
            outgoing = out
        }.onFailure { loadError = it.message ?: it.toString() }
    }

    fun refresh() { refreshKey += 1 }

    fun accept(req: FfiFriendRequest) {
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

    fun decline(req: FfiFriendRequest) {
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

    fun matches(req: FfiFriendRequest, profile: FfiProfile?): Boolean {
        val q = query.trim()
        if (q.isEmpty()) return true
        return req.fromUid.contains(q, true) ||
            req.toUid.contains(q, true) ||
            (profile?.name?.contains(q, true) == true)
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
                val inc = incoming.orEmpty().filter { matches(it.first, it.second) }
                val out = outgoing.orEmpty().filter { matches(it.first, it.second) }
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
                        items(inc, key = { "in-${it.first.id}" }) { row ->
                            val (req, profile) = row
                            val name = profile?.name?.takeIf { it.isNotBlank() } ?: req.fromUid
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
                        items(out, key = { "out-${it.first.id}" }) { row ->
                            val (req, profile) = row
                            val name = profile?.name?.takeIf { it.isNotBlank() } ?: req.toUid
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
