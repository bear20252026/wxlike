package com.wxlike.mobile.ui.v2.pages.chat

import android.graphics.BitmapFactory
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.feature.voice.VoiceMessageBubble
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.InlineEmojiText
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.data.chat.ChatRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage
import com.wxlike.mobile.ui.v2.pages.money.MoneyChatCard

/* ------------------------------------------------------------ 聊天消息模型 */

/**
 * 聊天气泡渲染模型（服务端权威消息 + 本地乐观气泡统一投影）。
 * 字段与拆分前聊天合集私有 `ChatBubble` 完全一致；B-1 拆分后供 Screen / ChatLogic 同包使用。
 */
internal data class ChatBubble(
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

/** 本地乐观发送气泡（发送中/已入队/失败），与服务端历史消息合并渲染。 */
internal data class LocalSentBubble(
    val id: Int,
    val key: String,
    val text: String,
    val status: Int,
    val error: String,
    val taskId: String,
)

/** 服务端历史消息 → 气泡模型（字段映射与拆分前聊天合集一致）。 */
internal fun ChatMessage.toChatBubble(userId: String?): ChatBubble = ChatBubble(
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

/** 本地乐观气泡 → 气泡模型（恒为本人、text 类型，携带本地发送态）。 */
internal fun LocalSentBubble.toChatBubble(): ChatBubble = ChatBubble(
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
internal fun ChatBubbleRow(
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
internal fun BubbleMenuBox(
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
internal fun BubbleContent(b: ChatBubble, onRetry: (ChatBubble) -> Unit, repository: CoreRepository?) {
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
internal fun TextBubble(text: String, bg: Color) {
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
internal fun ImageBubble(b: ChatBubble, repository: CoreRepository?) {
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
            // 真实媒体字节：mediaBlobGet 走统一媒体面（先取 v1 access 签名 URL，再
            // GET /api/v1/objects/{media_id} 下载），不使用灰块占位。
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
internal fun FileBubble(b: ChatBubble, bg: Color) {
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
internal fun LinkBubble(b: ChatBubble, bg: Color) {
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
