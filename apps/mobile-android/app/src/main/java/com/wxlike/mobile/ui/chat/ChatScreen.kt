package com.wxlike.mobile.ui.chat

import android.graphics.BitmapFactory
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Image
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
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
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.components.ConnectionStatusBar
import kotlinx.coroutines.launch
import uniffi.wxlike_ffi.ChatMessage
import uniffi.wxlike_ffi.OutboxState

/** 仅本会话内存的发送中/失败气泡（不是第二套队列；真相在 Rust outbox）。 */
private data class PendingBubble(
    val taskId: String,
    val text: String,
    val mediaId: String,
    val state: OutboxState,
    val error: String,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ChatScreen(
    repository: CoreRepository,
    conv: String,
    title: String,
    onBack: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var messages by remember { mutableStateOf<List<ChatMessage>>(emptyList()) }
    var bubbles by remember { mutableStateOf<List<PendingBubble>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var loadingMore by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var nextBeforeSeq by remember { mutableStateOf(-1L) }
    var input by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var sendError by remember { mutableStateOf<String?>(null) }

    val listState = rememberLazyListState()

    fun loadLatest() {
        scope.launch {
            loading = true
            error = null
            try {
                val page = repository.history(conv, beforeSeq = 0L, limit = 30L)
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
                val page = repository.history(conv, nextBeforeSeq, 30L)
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
                try {
                    val outcome = repository.sendImage(conv, uri)
                    if (outcome.state != OutboxState.SENT) {
                        bubbles = bubbles + PendingBubble(
                            outcome.taskId, "", outcome.msgId.ifEmpty { "image" }, outcome.state, outcome.error,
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
    }

    fun sendText() {
        val text = input.trim()
        if (text.isEmpty() || sending) return
        scope.launch {
            sending = true
            sendError = null
            try {
                val outcome = repository.sendText(conv, text)
                input = ""
                if (outcome.state != OutboxState.SENT) {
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

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title.ifEmpty { conv }) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "返回")
                    }
                },
            )
        },
        bottomBar = {
            Column {
                ConnectionStatusBar(repository)
                Row(
                    Modifier.fillMaxWidth().padding(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    IconButton(onClick = {
                        imagePicker.launch(
                            PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly),
                        )
                    }) { Icon(Icons.Default.Image, contentDescription = "选择图片") }
                    OutlinedTextField(
                        value = input,
                        onValueChange = { input = it },
                        modifier = Modifier.weight(1f),
                        placeholder = { Text("输入消息…") },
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
                                    repository.retryOutbox(bubble.taskId)
                                    bubbles = bubbles.filterNot { it.taskId == bubble.taskId }
                                    loadLatest()
                                } catch (e: CoreFailure) {
                                    sendError = e.message
                                }
                            }
                        }
                    }
                    items(messages, key = { it.msgId.ifEmpty { "seq-${it.seq}" } }) { msg ->
                        MessageBubble(msg, repository)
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
}

@Composable
private fun MessageBubble(msg: ChatMessage, repository: CoreRepository) {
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
                .padding(10.dp),
        ) {
            if (msg.kind == "image" && msg.mediaId.isNotEmpty()) {
                ImageMessage(msg.mediaId, repository)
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
        }
    }
}

@Composable
private fun ImageMessage(mediaId: String, repository: CoreRepository) {
    var bitmap by remember { mutableStateOf<android.graphics.Bitmap?>(null) }
    var loadError by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(mediaId) {
        try {
            val blob = repository.mediaBlob(mediaId, thumb = true)
            bitmap = BitmapFactory.decodeByteArray(blob.bytes, 0, blob.bytes.size)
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
                    OutboxState.PENDING -> "待发送（core outbox 重试中）"
                    OutboxState.FAILED -> "发送失败：${bubble.error}"
                    OutboxState.SENT -> "已发送"
                },
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.error,
            )
            if (bubble.state == OutboxState.FAILED) {
                IconButton(onClick = onRetry) { Text("重试") }
            }
        }
    }
}
