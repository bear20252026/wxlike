package com.wxlike.mobile.ui.share

import android.graphics.BitmapFactory
import android.net.Uri
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.di.AppContainer
import com.wxlike.mobile.di.CoreState
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.data.chat.ChatRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatOutboxState
import kotlinx.coroutines.launch
import java.io.File
import java.util.UUID

private enum class ImgStatus { UPLOADING, QUEUED, FAILED }

private data class ImageSendState(
    val key: String,
    val file: File,
    val mime: String,
    val displayName: String,
    val status: ImgStatus,
    val progress: Int,
    val taskId: String,
    val error: String,
)

/**
 * 系统分享 → 选择聊天页。独立 Activity 的 Compose 内容；不接入 MainActivity 的 WxNav，
 * 避免污染登录/导航栈。发送一律复用 [CoreRepository.sendText]/[CoreRepository.sendImage]，
 * 不另造上传栈。
 */
@Composable
fun ShareTargetScreen(
    input: ShareIntentInput,
    container: AppContainer,
    onClose: () -> Unit,
    onOpenMain: () -> Unit,
) {
    val context = LocalContext.current
    val coreState by container.coreState.collectAsStateWithLifecycle()
    val repository: CoreRepository? = if (coreState is CoreState.Ready) container.repository else null
    // 分享屏只依赖 chat domain 模型与 FFI-free 适配层；FFI 类型不进入 ui/ 树。
    val chatRepo = remember(repository) { repository?.let { ChatRepositoryAdapter(it) } }
    val parsed = remember(input) { ShareIntentParser.parse(input) }
    val scope = rememberCoroutineScope()

    var convs by remember { mutableStateOf<List<ChatConversation>?>(null) }
    var convError by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(repository) {
        val repo = chatRepo ?: return@LaunchedEffect
        runCatching { repo.conversations() }
            .onSuccess { convs = it }
            .onFailure { convError = it.message ?: it.toString() }
    }

    // 图片进入后先复制到 cache 并校验 MIME/大小（预览与上传都用同一份 cache 文件）。
    var prepared by remember { mutableStateOf<List<ShareImagePreparer.Result>>(emptyList()) }
    var preparing by remember { mutableStateOf(false) }
    LaunchedEffect(parsed) {
        val images = parsed as? ShareParseResult.ImageContent ?: return@LaunchedEffect
        preparing = true
        prepared = images.uris.mapIndexed { i, u ->
            ShareImagePreparer.prepare(context, Uri.parse(u), i)
        }
        preparing = false
    }

    var selected by remember { mutableStateOf<ChatConversation?>(null) }
    // 确认发送后 selected 会清空；重试失败项仍需目标会话，故单独保留 lastConv。
    var lastConv by remember { mutableStateOf<ChatConversation?>(null) }
    var sending by remember { mutableStateOf(false) }
    var sendError by remember { mutableStateOf<String?>(null) }
    var textDone by remember { mutableStateOf<Boolean?>(null) }
    var imageStates by remember { mutableStateOf<List<ImageSendState>>(emptyList()) }
    var showResult by remember { mutableStateOf(false) }

    fun updateImageState(index: Int, block: (ImageSendState) -> ImageSendState) {
        imageStates = imageStates.mapIndexed { i, s -> if (i == index) block(s) else s }
    }

    fun sendText(conv: String) {
        val repo = chatRepo ?: return
        val text = (parsed as? ShareParseResult.TextContent)?.text ?: return
        scope.launch {
            sending = true
            sendError = null
            textDone = null
            try {
                val outcome = repo.sendText(conv, text)
                textDone = outcome.state != ChatOutboxState.FAILED
                if (outcome.state == ChatOutboxState.FAILED) {
                    sendError = outcome.error.ifBlank { "发送失败" }
                }
                showResult = true
            } catch (e: Throwable) {
                textDone = false
                sendError = e.message ?: e.toString()
                showResult = true
            } finally {
                sending = false
            }
        }
    }

    fun sendImages(conv: String, retryOnlyFailed: Boolean) {
        val repo = chatRepo ?: return
        val ok = prepared.filterIsInstance<ShareImagePreparer.Result.Ok>()
        if (ok.isEmpty()) return
        val targets = if (retryOnlyFailed) {
            imageStates.filter { it.status == ImgStatus.FAILED }.map { it.file }
        } else {
            ok.map { it.cacheFile }
        }
        if (targets.isEmpty()) return

        // 首次发送：为每张图生成稳定幂等键；重试复用同一 key，避免服务端重复消息。
        if (!retryOnlyFailed || imageStates.isEmpty()) {
            imageStates = ok.map { img ->
                ImageSendState(
                    key = UUID.randomUUID().toString(),
                    file = img.cacheFile,
                    mime = img.mime,
                    displayName = img.displayName,
                    status = ImgStatus.UPLOADING,
                    progress = 0,
                    taskId = "",
                    error = "",
                )
            }
        }

        scope.launch {
            sending = true
            targets.forEach { file ->
                val idx = imageStates.indexOfFirst { it.file == file }
                if (idx < 0) return@forEach
                val state = imageStates[idx]
                updateImageState(idx) { it.copy(status = ImgStatus.UPLOADING, progress = 0, error = "") }
                try {
                    val outcome = repo.sendImage(
                        conv = conv,
                        uri = Uri.fromFile(file).toString(),
                        text = "",
                        onProgress = { uploaded, total ->
                            val pct = if (total > 0L) (uploaded * 100L / total).toInt() else 0
                            updateImageState(idx) { it.copy(progress = pct.coerceIn(0, 100)) }
                        },
                        mime = state.mime,
                        idempotencyKey = state.key,
                    )
                    if (outcome.state == ChatOutboxState.FAILED) {
                        updateImageState(idx) {
                            it.copy(status = ImgStatus.FAILED, error = outcome.error.ifBlank { "发送失败" }, taskId = outcome.taskId)
                        }
                    } else {
                        updateImageState(idx) {
                            it.copy(status = ImgStatus.QUEUED, progress = 100, taskId = outcome.taskId)
                        }
                    }
                } catch (e: Throwable) {
                    updateImageState(idx) {
                        it.copy(status = ImgStatus.FAILED, error = e.message ?: e.toString())
                    }
                }
            }
            sending = false
            showResult = true
        }
    }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        // 顶栏
        Row(
            Modifier.fillMaxWidth().background(WxColor.white).padding(horizontal = 14.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("分享到 WxLike", style = WxType.body, color = WxColor.ink, modifier = Modifier.weight(1f))
            Text(
                "关闭",
                style = WxType.bodySm,
                color = WxColor.link,
                modifier = Modifier.clickable { onClose() }.padding(6.dp),
            )
        }

        when {
            coreState !is CoreState.Ready || repository == null -> {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        CircularProgressIndicator(modifier = Modifier.size(28.dp))
                        Spacer(Modifier.height(10.dp))
                        Text(
                            if (coreState is CoreState.Failed) "核心打开失败，请打开 WxLike 后重试" else "正在连接 WxLike…",
                            style = WxType.caption,
                            color = WxColor.ink3,
                        )
                        Spacer(Modifier.height(12.dp))
                        Button(onClick = onOpenMain) { Text("打开 WxLike") }
                    }
                }
            }

            parsed is ShareParseResult.Empty -> {
                ShareMessagePane("未读取到可分享的文本或图片内容。", onClose)
            }

            parsed is ShareParseResult.UnsupportedKind -> {
                ShareMessagePane((parsed as ShareParseResult.UnsupportedKind).detail, onClose)
            }

            else -> {
                // 内容预览
                SharePreviewCard(parsed = parsed, prepared = prepared, preparing = preparing)

                // 会话选择
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("选择聊天", style = WxType.bodySm, color = WxColor.ink2, modifier = Modifier.weight(1f))
                    if (convError != null) {
                        Text("加载失败：$convError", style = WxType.caption, color = WxColor.red)
                    }
                }
                when {
                    convs == null -> Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(modifier = Modifier.size(24.dp))
                    }
                    convs!!.isEmpty() -> Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                        Text("暂无可选会话，请先在 WxLike 中建立会话", style = WxType.caption, color = WxColor.ink3)
                    }
                    else -> LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
                        items(convs!!, key = { it.conv }) { c ->
                            ConversationRowItem(c) { selected = c }
                        }
                    }
                }
            }
        }
    }

    // 发送确认
    if (selected != null && !sending) {
        val conv = selected!!
        AlertDialog(
            onDismissRequest = { selected = null },
            title = { Text("发送到「${conv.title.ifBlank { conv.conv }}」？") },
            text = {
                Text(
                    when (parsed) {
                        is ShareParseResult.TextContent -> "将发送文本/链接（URL 原样保留）。"
                        is ShareParseResult.ImageContent -> "将按顺序发送 ${(parsed as ShareParseResult.ImageContent).uris.size} 张图片。"
                        else -> ""
                    },
                    style = WxType.bodySm,
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    val c = selected ?: return@TextButton
                    lastConv = c
                    selected = null
                    when (parsed) {
                        is ShareParseResult.TextContent -> sendText(c.conv)
                        is ShareParseResult.ImageContent -> sendImages(c.conv, retryOnlyFailed = false)
                        else -> Unit
                    }
                }) { Text("发送") }
            },
            dismissButton = { TextButton(onClick = { selected = null }) { Text("取消") } },
        )
    }

    // 发送中进度
    if (sending) {
        AlertDialog(
            onDismissRequest = { },
            title = { Text("正在发送…") },
            text = {
                Column {
                    if (imageStates.isNotEmpty()) {
                        imageStates.forEach { st ->
                            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(vertical = 3.dp)) {
                                Text(
                                    st.displayName,
                                    style = WxType.caption,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f),
                                )
                                Text(
                                    when (st.status) {
                                        ImgStatus.UPLOADING -> "${st.progress}%"
                                        ImgStatus.QUEUED -> "已入队"
                                        ImgStatus.FAILED -> "失败"
                                    },
                                    style = WxType.caption,
                                    color = if (st.status == ImgStatus.FAILED) WxColor.red else WxColor.ink3,
                                )
                            }
                        }
                    } else {
                        CircularProgressIndicator(modifier = Modifier.size(22.dp))
                    }
                }
            },
            confirmButton = { },
        )
    }

    // 结果汇总（含多图部分失败重试）
    if (showResult && !sending) {
        val failed = imageStates.filter { it.status == ImgStatus.FAILED }
        AlertDialog(
            onDismissRequest = { showResult = false },
            title = {
                Text(
                    when {
                        parsed is ShareParseResult.TextContent ->
                            if (textDone == true) "已加入发送队列" else "发送失败"
                        failed.isEmpty() && imageStates.isNotEmpty() -> "全部图片已加入发送队列"
                        imageStates.isNotEmpty() -> "部分图片发送失败"
                        else -> "发送结果"
                    },
                )
            },
            text = {
                Column {
                    if (parsed is ShareParseResult.TextContent) {
                        Text(
                            if (textDone == true) "消息已进入 WxLike 持久发送队列，可在会话中查看。"
                            else (sendError ?: "发送失败"),
                            style = WxType.bodySm,
                        )
                    } else if (imageStates.isNotEmpty()) {
                        Text("成功 ${imageStates.size - failed.size} / 共 ${imageStates.size} 张。", style = WxType.bodySm)
                        if (failed.isNotEmpty()) {
                            Spacer(Modifier.height(6.dp))
                            failed.forEach { st ->
                                Text(
                                    "· ${st.displayName}：${st.error.ifBlank { "失败" }}",
                                    style = WxType.caption,
                                    color = WxColor.red,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
            },
            confirmButton = {
                if (failed.isNotEmpty() && lastConv != null) {
                    TextButton(onClick = {
                        showResult = false
                        sendImages(lastConv!!.conv, retryOnlyFailed = true)
                    }) { Text("重试失败项") }
                } else {
                    TextButton(onClick = onClose) { Text("完成") }
                }
            },
            dismissButton = {
                if (failed.isNotEmpty()) TextButton(onClick = onClose) { Text("关闭") }
            },
        )
    }
}

@Composable
private fun ShareMessagePane(message: String, onClose: () -> Unit) {
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text(message, style = WxType.bodySm, color = WxColor.ink2)
        Spacer(Modifier.height(16.dp))
        Button(onClick = onClose) { Text("关闭") }
    }
}

@Composable
private fun SharePreviewCard(
    parsed: ShareParseResult,
    prepared: List<ShareImagePreparer.Result>,
    preparing: Boolean,
) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp)
            .clip(RoundedCornerShape(10.dp)).background(WxColor.white).padding(12.dp),
    ) {
        Text("内容预览", style = WxType.caption, color = WxColor.ink3)
        Spacer(Modifier.height(8.dp))
        when (parsed) {
            is ShareParseResult.TextContent -> {
                // URL 原样展示为纯文本，不伪造链接预览卡片（服务端暂无链接卡片渲染）。
                Text(parsed.text, style = WxType.bodySm, color = WxColor.ink, maxLines = 8, overflow = TextOverflow.Ellipsis)
            }
            is ShareParseResult.ImageContent -> {
                if (preparing) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        Text("正在复制并校验 ${parsed.uris.size} 张图片…", style = WxType.caption, color = WxColor.ink3)
                    }
                } else {
                    val ok = prepared.filterIsInstance<ShareImagePreparer.Result.Ok>()
                    val invalid = prepared.filterIsInstance<ShareImagePreparer.Result.Invalid>()
                    if (ok.isNotEmpty()) {
                        LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            items(ok, key = { it.cacheFile.absolutePath }) { img ->
                                ShareThumbnail(img.cacheFile)
                            }
                        }
                    }
                    invalid.forEach { inv ->
                        Spacer(Modifier.height(6.dp))
                        Text("· ${inv.reason}", style = WxType.caption, color = WxColor.red)
                    }
                    if (ok.isEmpty() && invalid.isEmpty()) {
                        Text("未读取到图片。", style = WxType.caption, color = WxColor.ink3)
                    }
                }
            }
            else -> Unit
        }
    }
}

@Composable
private fun ShareThumbnail(file: File) {
    var bitmap by remember(file) { mutableStateOf<android.graphics.Bitmap?>(null) }
    LaunchedEffect(file) {
        bitmap = runCatching { decodeSampled(file, 160) }.getOrNull()
    }
    val bmp = bitmap
    if (bmp != null) {
        Image(
            bitmap = bmp.asImageBitmap(),
            contentDescription = file.name,
            contentScale = ContentScale.Crop,
            modifier = Modifier.size(72.dp).clip(RoundedCornerShape(6.dp)),
        )
    } else {
        Box(Modifier.size(72.dp).clip(RoundedCornerShape(6.dp)).background(WxColor.placeholder))
    }
}

private fun decodeSampled(file: File, reqPx: Int): android.graphics.Bitmap? {
    val opts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.absolutePath, opts)
    var sample = 1
    var maxDim = maxOf(opts.outWidth, opts.outHeight)
    while (maxDim / sample > reqPx * 2) sample *= 2
    val decodeOpts = BitmapFactory.Options().apply { inSampleSize = sample }
    return BitmapFactory.decodeFile(file.absolutePath, decodeOpts)
}

@Composable
private fun ConversationRowItem(c: ChatConversation, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable { onClick() }.padding(horizontal = 14.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(42.dp).clip(CircleShape).background(WxColor.tileBlue),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                (c.title.ifBlank { c.conv }).take(1),
                style = WxType.body,
                color = WxColor.white,
            )
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                c.title.ifBlank { c.conv },
                style = WxType.body,
                color = WxColor.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                if (c.kind.contains("group", ignoreCase = true)) "群聊 · ${c.members} 人" else "单聊",
                style = WxType.caption,
                color = WxColor.ink3,
                maxLines = 1,
            )
        }
        if (c.unread > 0) {
            Box(
                Modifier.clip(CircleShape).background(WxColor.red).padding(horizontal = 7.dp, vertical = 2.dp),
            ) {
                Text("${c.unread}", style = WxType.caption, color = WxColor.white, fontSize = 11.sp)
            }
        }
    }
}
