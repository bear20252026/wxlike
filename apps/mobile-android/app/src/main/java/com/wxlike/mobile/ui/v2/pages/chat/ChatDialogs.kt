package com.wxlike.mobile.ui.v2.pages.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage

/** 转发目标选择（仅单条转发；服务端无合并转发路由，合并转发在报告中记 BLOCKED）。 */
@Composable
internal fun ChatForwardDialog(
    target: ChatBubble?,
    busy: Boolean,
    convs: List<ChatConversation>,
    onDismiss: () -> Unit,
    onPick: (ChatConversation) -> Unit,
) {
    if (target == null) return
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text("转发到") },
        text = {
            if (busy) {
                Box(Modifier.fillMaxWidth().padding(20.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(modifier = Modifier.size(24.dp))
                }
            } else if (convs.isEmpty()) {
                Text("暂无可选会话")
            } else {
                Column(
                    Modifier.height(280.dp).verticalScroll(rememberScrollState()),
                ) {
                    convs.forEach { c ->
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable { onPick(c) }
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
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

/** 撤回确认：服务端强制作者身份与时间窗，失败由 doRecall 弹真实错误。 */
@Composable
internal fun ChatRecallDialog(
    target: ChatBubble?,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    if (target == null) return
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("撤回消息") },
        text = { Text("确定撤回这条消息吗？撤回后对方将看到撤回提示。") },
        confirmButton = {
            TextButton(onClick = onConfirm) { Text("撤回") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

/** 收藏确认：写入服务端 favorites 快照（favorite.message.add）。 */
@Composable
internal fun ChatFavoriteDialog(
    target: ChatBubble?,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    if (target == null) return
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("收藏消息") },
        text = { Text("将该消息快照收藏到「我的收藏」？") },
        confirmButton = {
            TextButton(onClick = onConfirm) { Text("收藏") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
    )
}

/** 会话内搜索：服务端全局搜索后按 conv 过滤；无 conv 范围参数。 */
@Composable
internal fun ChatSearchDialog(
    visible: Boolean,
    query: String,
    results: List<ChatMessage>,
    loading: Boolean,
    onQueryChange: (String) -> Unit,
    onSearch: () -> Unit,
    onDismiss: () -> Unit,
) {
    if (!visible) return
    val context = LocalContext.current
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("搜索本会话消息") },
        text = {
            Column {
                OutlinedTextField(
                    value = query,
                    onValueChange = onQueryChange,
                    label = { Text("关键词") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Spacer(Modifier.height(8.dp))
                if (loading) {
                    Box(Modifier.fillMaxWidth().padding(12.dp), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(modifier = Modifier.size(22.dp))
                    }
                } else if (results.isEmpty()) {
                    Text("输入关键词后点击搜索；仅展示当前会话内结果。", style = WxType.caption)
                } else {
                    Column(
                        Modifier.height(240.dp).verticalScroll(rememberScrollState()),
                    ) {
                        results.forEach { m ->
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
            TextButton(onClick = onSearch) { Text("搜索") }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("关闭")
            }
        },
    )
}
