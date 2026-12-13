package com.wxlike.mobile.ui.chat

import android.graphics.BitmapFactory
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContactPage
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.LocationOn
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Videocam
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.data.chat.ChatRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage
import com.wxlike.mobile.ui.v2.domain.chat.ChatOutboxState
import com.wxlike.mobile.ui.v2.pages.money.MoneyChatCard
import com.wxlike.mobile.ui.components.ConnectionStatusBar
import kotlinx.coroutines.launch

/** 仅本会话内存的发送中/失败气泡（不是第二套队列；真相在 Rust outbox）。 */
private data class PendingBubble(
    val taskId: String,
    val text: String,
    val mediaId: String,
    val state: ChatOutboxState,
    val error: String,
)

/** 附件面板磁贴：enabled=false 表示服务端发送链路尚未支持，点击只给诚实原因。 */
private data class AttachTile(
    val label: String,
    val icon: androidx.compose.ui.graphics.vector.ImageVector,
    val enabled: Boolean,
    val blockedReason: String?,
)

/** 与服务端 SendBody 对齐的禁用原因（服务端当前仅 text/image，见 media-msg-report）。 */
private fun blockedReason(kind: String): String = when (kind) {
    "file" -> "文件消息暂不可发：服务端 msg.send 仅支持 text/image，文件落库待扩展"
    "voice" -> "语音消息暂不可发：服务端尚无 voice/duration_ms 落库，录音已禁用"
    "video" -> "视频消息暂不可发：服务端尚无 video/duration_ms 落库，视频已禁用"
    "location" -> "位置消息暂不可发：服务端尚无 location 枚举与经纬度字段"
    "card" -> "名片消息暂不可发：服务端尚无 card 枚举与 userId 字段"
    else -> "kind=$kind 暂不支持"
}

@OptIn(ExperimentalMaterial3Api::class, androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun ChatScreen(
    repository: CoreRepository,
    conv: String,
    title: String,
    onBack: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var messages by remember { mutableStateOf<List<ChatMessage>>(emptyList()) }
    var bubbles by remember { mutableStateOf<List<PendingBubble>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var loadingMore by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var nextBeforeSeq by remember { mutableStateOf(-1L) }
    var input by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var sendError by remember { mutableStateOf<String?>(null) }

    // 附件面板 / 上传真实进度 / 回复引用
    var showAttachPanel by remember { mutableStateOf(false) }
    var uploadProgress by remember { mutableStateOf<Float?>(null) }
    var replyTo by remember { mutableStateOf<ChatMessage?>(null) }

    // 消息操作：转发目标选择 / 撤回确认 / 会话内搜索
    var forwardTarget by remember { mutableStateOf<ChatMessage?>(null) }
    var convs by remember { mutableStateOf<List<ChatConversation>>(emptyList()) }
    var forwardBusy by remember { mutableStateOf(false) }
    var recallTarget by remember { mutableStateOf<ChatMessage?>(null) }
    var searchOpen by remember { mutableStateOf(false) }
    var searchQuery by remember { mutableStateOf("") }
    var searchResults by remember { mutableStateOf<List<ChatMessage>>(emptyList()) }
    var searchLoading by remember { mutableStateOf(false) }

    val listState = rememberLazyListState()

    // 聊天线走 domain 接口（A-1）；repository 仍传给 ConnectionStatusBar / MoneyChatCard。
    val chat = remember(repository) { ChatRepositoryAdapter(repository) }

    fun toast(msg: String) {
        Toast.makeText(context, msg, Toast.LENGTH_SHORT).show()
    }

    fun loadLatest() {
        scope.launch {
            loading = true
            error = null
            try {
                val page = chat.history(conv, beforeSeq = 0L, limit = 30L)
                messages = page.messages
                nextBeforeSeq = page.nextBeforeSeq
            } catch (e: CoreFailure) {
                error = e.message ?: e.toString()
            } finally {
                loading = false
            }
        }
    }

    fun loadOlder() {
        if (loadingMore || nextBeforeSeq <= 0L) return
        scope.launch {
            loadingMore = true
            try {
                val page = chat.history(conv, nextBeforeSeq, 30L)
                messages = page.messages + messages
                nextBeforeSeq = page.nextBeforeSeq
            } catch (_: CoreFailure) {
                // 翻页失败不打断当前会话，用户可再次滚动触发。
            } finally {
                loadingMore = false
            }
        }
    }

    LaunchedEffect(conv) { loadLatest() }

    // 反向列表：滚动到顶部（最旧消息）时加载更早一页。
    val nearTop by remember {
        derivedStateOf {
            messages.isNotEmpty() && listState.firstVisibleItemIndex >= messages.size - 3
        }
    }
    LaunchedEffect(nearTop) { if (nearTop) loadOlder() }

    val imagePicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickVisualMedia(),
    ) { uri ->
        if (uri != null) {
            scope.launch {
                sending = true
                sendError = null
                uploadProgress = 0f
                try {
                    // 真实分片上传：进度来自服务端分片回执偏移；成功后 sendImage 入 outbox。
                    val outcome = chat.sendImage(conv, uri.toString(), text = "", onProgress = { u, t ->
                        uploadProgress = if (t > 0L) (u.toFloat() / t) else 0f
                    })
                    if (outcome.state != ChatOutboxState.SENT) {
                        bubbles = bubbles + PendingBubble(
                            outcome.taskId, "", outcome.msgId.ifEmpty { "image" }, outcome.state, outcome.error,
                        )
                    }
                    loadLatest()
                } catch (e: CoreFailure) {
                    sendError = e.message ?: e.toString()
                    toast("图片发送失败：${e.message ?: e}")
                } finally {
                    sending = false
                    uploadProgress = null
                }
            }
        }
    }

    fun sendText() {
        val text = input.trim()
        if (text.isEmpty() || sending) return
        val quote = replyTo
        scope.launch {
            sending = true
            sendError = null
            try {
                // 回复走 sendTextReply（quote_of）；普通文本走 sendText。
                val outcome = if (quote != null) {
                    chat.sendTextReply(conv, text, quote.msgId)
                } else {
                    chat.sendText(conv, text)
                }
                // 只有非失败（SENT 或已持久化排队 PENDING）才清输入；FAILED 保留草稿。
                if (outcome.state != ChatOutboxState.FAILED) {
                    input = ""
                    replyTo = null
                }
                if (outcome.state != ChatOutboxState.SENT) {
                    bubbles = bubbles + PendingBubble(
                        outcome.taskId, text, "", outcome.state, outcome.error,
                    )
                }
                loadLatest()
            } catch (e: CoreFailure) {
                sendError = e.message ?: e.toString()
            } finally {
                sending = false
            }
        }
    }

    fun openForward(msg: ChatMessage) {
        forwardTarget = msg
        forwardBusy = true
        scope.launch {
            try {
                convs = chat.conversations()
            } catch (e: CoreFailure) {
                toast("加载会话失败：${e.message ?: e}")
            } finally {
                forwardBusy = false
            }
        }
    }

    fun doForward(targetConv: ChatConversation) {
        val msg = forwardTarget ?: return
        scope.launch {
            forwardBusy = true
            try {
                chat.forwardMessage(conv, targetConv.conv, msg.msgId)
                toast("已转发到「${targetConv.title.ifEmpty { targetConv.conv }}」")
                forwardTarget = null
                loadLatest()
            } catch (e: CoreFailure) {
                toast("转发失败：${e.message ?: e}")
            } finally {
                forwardBusy = false
            }
        }
    }

    fun doRecall() {
        val msg = recallTarget ?: return
        scope.launch {
            try {
                chat.recallMessage(conv, msg.msgId)
                toast("已撤回")
                recallTarget = null
                loadLatest()
            } catch (e: CoreFailure) {
                toast("撤回失败：${e.message ?: e}")
            }
        }
    }

    fun doFavorite(msg: ChatMessage) {
        scope.launch {
            try {
                chat.favoriteMessage(
                    sourceConv = msg.conv.ifEmpty { conv },
                    sourceMsgId = msg.msgId,
                    kind = msg.kind,
                    text = msg.text,
                    mediaId = msg.mediaId,
                    sender = msg.sender,
                    sentAtMs = msg.sentAtMs,
                    snapshotLabel = msg.text.take(40),
                )
                toast("已收藏")
            } catch (e: CoreFailure) {
                toast("收藏失败：${e.message ?: e}")
            }
        }
    }

    fun runSearch() {
        val q = searchQuery.trim()
        if (q.isEmpty() || searchLoading) return
        scope.launch {
            searchLoading = true
            try {
                // 服务端全局搜索；会话内过滤在客户端按 conv 做（服务端不接受 conv 范围参数）。
                val all = chat.searchMessages(q, 50L)
                searchResults = all.filter { it.conv == conv }
            } catch (e: CoreFailure) {
                toast("搜索失败：${e.message ?: e}")
            } finally {
                searchLoading = false
            }
        }
    }

    val attachTiles = listOf(
        AttachTile("图片", Icons.Default.Image, true, null),
        AttachTile("文件", Icons.Default.Folder, false, blockedReason("file")),
        AttachTile("语音", Icons.Default.Mic, false, blockedReason("voice")),
        AttachTile("视频", Icons.Default.Videocam, false, blockedReason("video")),
        AttachTile("位置", Icons.Default.LocationOn, false, blockedReason("location")),
        AttachTile("名片", Icons.Default.ContactPage, false, blockedReason("card")),
    )

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title.ifEmpty { conv }) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "返回")
                    }
                },
                actions = {
                    IconButton(onClick = {
                        searchOpen = true
                        searchQuery = ""
                        searchResults = emptyList()
                    }) { Icon(Icons.Default.Search, contentDescription = "会话内搜索") }
                },
            )
        },
        bottomBar = {
            Column {
                ConnectionStatusBar(repository)
                // 附件面板：图片真实可用；其余磁贴禁用并说明缺失层（不造假发送）。
                if (showAttachPanel) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState())
                            .padding(horizontal = 12.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        attachTiles.forEach { tile ->
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                modifier = Modifier
                                    .clip(RoundedCornerShape(12.dp))
                                    .combinedClickable(
                                        enabled = true,
                                        onClick = {
                                            if (tile.enabled && tile.label == "图片") {
                                                imagePicker.launch(
                                                    PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                                                )
                                            } else if (!tile.enabled) {
                                                toast(tile.blockedReason ?: "暂不支持")
                                            }
                                        },
                                    )
                                    .padding(6.dp),
                            ) {
                                Icon(
                                    tile.icon,
                                    contentDescription = tile.label,
                                    tint = if (tile.enabled) MaterialTheme.colorScheme.primary
                                    else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.4f),
                                )
                                Text(
                                    tile.label,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = if (tile.enabled) MaterialTheme.colorScheme.onSurface
                                    else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f),
                                )
                            }
                        }
                    }
                }
                // 回复引用条
                replyTo?.let { quote ->
                    Row(
                        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceVariant)
                            .padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text("回复 ${quote.sender}", style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.primary)
                            Text(
                                if (quote.kind == "image") "[图片]" else quote.text.ifEmpty { "[消息]" },
                                style = MaterialTheme.typography.bodySmall,
                                maxLines = 1,
                            )
                        }
                        IconButton(onClick = { replyTo = null }) {
                            Icon(Icons.Default.Close, contentDescription = "取消回复")
                        }
                    }
                }
                // 真实上传进度（服务端分片偏移）
                uploadProgress?.let { p ->
                    LinearProgressIndicator(
                        progress = { p },
                        modifier = Modifier.fillMaxWidth().height(3.dp),
                    )
                }
                Row(
                    Modifier.fillMaxWidth().padding(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    IconButton(onClick = { showAttachPanel = !showAttachPanel }) {
                        Icon(Icons.Default.Add, contentDescription = "更多附件")
                    }
                    IconButton(onClick = {
                        imagePicker.launch(
                            PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                        )
                    }) { Icon(Icons.Default.Image, contentDescription = "选择图片") }
                    OutlinedTextField(
                        value = input,
                        onValueChange = { input = it },
                        modifier = Modifier.weight(1f),
                        placeholder = { Text(if (replyTo != null) "回复…" else "输入消息…") },
                        singleLine = true,
                    )
                    IconButton(onClick = { sendText() }, enabled = !sending) {
                        if (sending) CircularProgressIndicator(Modifier.size(20.dp))
                        else Icon(Icons.AutoMirrored.Filled.Send, contentDescription = "发送")
                    }
                }
                sendError?.let {
                    Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp))
                }
            }
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            when {
                loading && messages.isEmpty() -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator()
                }
                error != null && messages.isEmpty() -> Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text("历史加载失败：$error")
                        IconButton(onClick = { loadLatest() }) { Text("重试") }
                    }
                }
                else -> LazyColumn(
                    state = listState,
                    reverseLayout = true,
                    modifier = Modifier.fillMaxSize().padding(horizontal = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    items(bubbles, key = { "b-${it.taskId}" }) { bubble ->
                        PendingBubbleRow(bubble) {
                            scope.launch {
                                try {
                                    chat.retryOutbox(bubble.taskId)
                                    bubbles = bubbles.filterNot { it.taskId == bubble.taskId }
                                    loadLatest()
                                } catch (e: CoreFailure) {
                                    sendError = e.message
                                }
                            }
                        }
                    }
                    items(messages, key = { it.msgId.ifEmpty { "seq-${it.seq}" } }) { msg ->
                        MessageBubble(
                            msg = msg,
                            repository = repository,
                            onAction = { action, m ->
                                when (action) {
                                    "reply" -> replyTo = m
                                    "forward" -> openForward(m)
                                    "recall" -> recallTarget = m
                                    "favorite" -> doFavorite(m)
                                }
                            },
                        )
                    }
                    if (loadingMore) {
                        item { Box(Modifier.fillMaxWidth().padding(8.dp), contentAlignment = Alignment.Center) {
                            CircularProgressIndicator(Modifier.size(20.dp))
                        } }
                    }
                }
            }
        }
    }

    // 转发目标会话选择
    if (forwardTarget != null) {
        AlertDialog(
            onDismissRequest = { forwardTarget = null },
            title = { Text("转发到会话") },
            text = {
                if (forwardBusy) {
                    Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator()
                    }
                } else {
                    LazyColumn(Modifier.height(360.dp)) {
                        items(convs, key = { it.conv }) { c ->
                            TextButton(onClick = { doForward(c) }, modifier = Modifier.fillMaxWidth()) {
                                Text(c.title.ifEmpty { c.conv })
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

    // 撤回确认
    recallTarget?.let { m ->
        AlertDialog(
            onDismissRequest = { recallTarget = null },
            title = { Text("撤回这条消息？") },
            text = { Text("撤回后双方都将看到「该消息已撤回」。仅能撤回本人发送且在服务端时间窗内的消息。") },
            confirmButton = {
                TextButton(onClick = { doRecall() }) { Text("撤回") }
            },
            dismissButton = {
                TextButton(onClick = { recallTarget = null }) { Text("取消") }
            },
        )
    }

    // 会话内搜索（服务端全局搜索 + 客户端按当前 conv 过滤）
    if (searchOpen) {
        AlertDialog(
            onDismissRequest = { searchOpen = false },
            title = { Text("会话内搜索") },
            text = {
                Column {
                    OutlinedTextField(
                        value = searchQuery,
                        onValueChange = { searchQuery = it },
                        modifier = Modifier.fillMaxWidth(),
                        placeholder = { Text("搜索本会话消息") },
                        singleLine = true,
                    )
                    Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.End) {
                        TextButton(onClick = { runSearch() }, enabled = !searchLoading) { Text("搜索") }
                    }
                    if (searchLoading) {
                        Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
                            CircularProgressIndicator(Modifier.size(20.dp))
                        }
                    } else {
                        LazyColumn(Modifier.height(320.dp)) {
                            items(searchResults, key = { it.msgId.ifEmpty { "s-${it.seq}" } }) { m ->
                                Column(Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
                                    Text(m.sender, style = MaterialTheme.typography.labelSmall)
                                    Text(
                                        if (m.kind == "image") "[图片]" else m.text.ifEmpty { "[${m.kind}]" },
                                        style = MaterialTheme.typography.bodyMedium,
                                    )
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { searchOpen = false }) { Text("关闭") }
            },
        )
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
private fun MessageBubble(
    msg: ChatMessage,
    repository: CoreRepository,
    onAction: (String, ChatMessage) -> Unit,
) {
    var menuOpen by remember { mutableStateOf(false) }
    val alignment = if (msg.mine) Alignment.CenterEnd else Alignment.CenterStart
    Row(Modifier.fillMaxWidth(), horizontalArrangement = if (msg.mine) Arrangement.End else Arrangement.Start) {
        Column(
            Modifier
                .padding(vertical = 2.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(
                    if (msg.mine) MaterialTheme.colorScheme.primaryContainer
                    else MaterialTheme.colorScheme.surfaceVariant,
                )
                .combinedClickable(onClick = {}, onLongClick = { menuOpen = true })
                .padding(10.dp),
        ) {
            if (msg.kind == "image" && msg.mediaId.isNotEmpty()) {
                ImageMessage(msg.mediaId, repository)
            } else if (msg.kind == "transfer" || msg.kind == "redpacket" || msg.kind == "red_packet") {
                // 旧聊天链路（非活动 v2 导航）同样前向兼容渲染资金卡；无 id 时只展示原文。
                MoneyChatCard(msg.kind, msg.text, repository)
            } else {
                Text(
                    if (msg.withdrawn) "（已撤回）" else msg.text,
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            Text(
                if (msg.mine) "我" else msg.sender,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                DropdownMenuItem(
                    text = { Text("回复") },
                    onClick = { menuOpen = false; onAction("reply", msg) },
                )
                DropdownMenuItem(
                    text = { Text("转发") },
                    onClick = { menuOpen = false; onAction("forward", msg) },
                )
                if (msg.mine && !msg.withdrawn && msg.msgId.isNotEmpty()) {
                    DropdownMenuItem(
                        text = { Text("撤回") },
                        onClick = { menuOpen = false; onAction("recall", msg) },
                    )
                }
                DropdownMenuItem(
                    text = { Text("收藏") },
                    onClick = { menuOpen = false; onAction("favorite", msg) },
                )
            }
        }
    }
}

@Composable
private fun ImageMessage(mediaId: String, repository: CoreRepository) {
    var bitmap by remember { mutableStateOf<android.graphics.Bitmap?>(null) }
    var loadError by remember { mutableStateOf<String?>(null) }
    val chat = remember(repository) { ChatRepositoryAdapter(repository) }
    LaunchedEffect(mediaId) {
        try {
            // 真实媒体字节：mediaBlobGet 读 /api/media/{id}?thumb=1，不使用灰块占位。
            val bytes = chat.mediaBytes(mediaId, thumb = true)
            bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
        } catch (e: CoreFailure) {
            loadError = e.message
        } catch (t: Throwable) {
            loadError = t.message
        }
    }
    val bmp = bitmap
    if (bmp != null) {
        Image(
            bitmap = bmp.asImageBitmap(),
            contentDescription = "图片 $mediaId",
            modifier = Modifier.size(200.dp).clip(RoundedCornerShape(8.dp)),
        )
    } else {
        Box(Modifier.size(160.dp), contentAlignment = Alignment.Center) {
            Text(
                loadError ?: "图片加载中…",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun PendingBubbleRow(bubble: PendingBubble, onRetry: () -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
        Column(
            Modifier
                .clip(RoundedCornerShape(12.dp))
                .background(MaterialTheme.colorScheme.errorContainer)
                .padding(10.dp),
        ) {
            Text(bubble.text.ifEmpty { "[图片 ${bubble.mediaId}]" }, style = MaterialTheme.typography.bodyMedium)
            Text(
                when (bubble.state) {
                    ChatOutboxState.PENDING -> "待发送（core outbox 重试中）"
                    ChatOutboxState.FAILED -> "发送失败：${bubble.error}"
                    ChatOutboxState.SENT -> "已发送"
                },
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.error,
            )
            if (bubble.state == ChatOutboxState.FAILED) {
                IconButton(onClick = onRetry) { Text("重试") }
            }
        }
    }
}
