package com.wxlike.mobile.ui.v2.pages.money

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import kotlinx.coroutines.launch
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import org.json.JSONObject
import uniffi.wxlike_ffi.FfiRedPacketClaim
import uniffi.wxlike_ffi.FfiTransfer

/**
 * 聊天资金消息卡（客户端只消费，不伪造消息）。
 *
 * 现状（见报告）：commerce 在 transfer.create / redpacket.create 时**尚未向会话写入
 * kind=transfer/redpacket 的卡片消息**，因此正常历史里暂时不会出现这些卡。这里做
 * forward-compatible 渲染：一旦服务端落库这类消息（text 内可带 transfer_id/packet_id/
 * amount_cents/status/memo 的 JSON），聊天流即渲染卡片；无 id 时只展示服务端原文，
 * 绝不前端本地伪造一条已发送消息。
 */
@Composable
fun MoneyChatCard(kind: String, text: String, repository: CoreRepository?) {
    when (kind) {
        "transfer" -> TransferChatCard(text, repository)
        "redpacket", "red_packet" -> RedPacketChatCard(text, repository)
        else -> Text(text, style = WxType.body)
    }
}

private fun parseJsonField(text: String, key: String): String? = runCatching {
    val trimmed = text.trim()
    if (!trimmed.startsWith("{")) return@runCatching null
    JSONObject(trimmed).optString(key).takeIf { it.isNotBlank() }
}.getOrNull()

/* ------------------------------------------------------------------ 转账卡 */

@Composable
private fun TransferChatCard(text: String, repository: CoreRepository?) {
    val transferId = remember(text) { parseJsonField(text, "transfer_id") }
    val amountCents = remember(text) { parseJsonField(text, "amount_cents") }
    val memo = remember(text) { parseJsonField(text, "memo") }
    var detail by remember { mutableStateOf<FfiTransfer?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    Column(
        Modifier.width(248.dp).clip(RoundedCornerShape(10.dp)).background(WxColor.white).padding(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.size(38.dp).clip(RoundedCornerShape(8.dp)).background(WxColor.switchOn),
                contentAlignment = Alignment.Center,
            ) { Text("¥", color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Bold) }
            Spacer(Modifier.width(10.dp))
            Column(Modifier.weight(1f)) {
                Text("转账", style = WxType.body.copy(fontSize = 15.sp, fontWeight = FontWeight.Medium))
                Text(
                    memo?.takeIf { it.isNotBlank() } ?: "转账消息",
                    style = WxType.caption.copy(color = WxColor.ink2),
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
            if (amountCents != null) {
                Text("¥${MoneyFormat.centsToYuan(amountCents)}", style = WxType.body.copy(fontSize = 16.sp, fontWeight = FontWeight.Medium))
            }
        }

        if (transferId != null && repository != null) {
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                CardAction("查询状态", Modifier.weight(1f), busy) {
                    if (busy) return@CardAction
                    busy = true; error = null
                    scope.launch {
                        runCatching { repository.transferGet(transferId) }
                            .onSuccess { detail = it }
                            .onFailure { error = MoneyFormat.commerceErrorText(it) }
                        busy = false
                    }
                }
                if (detail?.status == "pending") {
                    CardAction("确认收款", Modifier.weight(1f), busy, filled = true) {
                        if (busy) return@CardAction
                        busy = true; error = null
                        scope.launch {
                            runCatching { repository.transferAccept(transferId) }
                                .onSuccess { detail = it }
                                .onFailure { error = MoneyFormat.commerceErrorText(it) }
                            busy = false
                        }
                    }
                    CardAction("拒绝", Modifier.weight(1f), busy) {
                        if (busy) return@CardAction
                        busy = true; error = null
                        scope.launch {
                            runCatching { repository.transferReject(transferId) }
                                .onSuccess { detail = it }
                                .onFailure { error = MoneyFormat.commerceErrorText(it) }
                            busy = false
                        }
                    }
                }
            }
            detail?.let {
                Text("状态：${it.status} · ¥${MoneyFormat.centsToYuan(it.amountCents)}", style = WxType.caption, modifier = Modifier.padding(top = 8.dp))
            }
        } else {
            Text(
                "资金卡片消息格式待服务端落库（transfer_id）；当前仅展示消息原文。",
                style = WxType.caption.copy(color = WxColor.ink3, fontSize = 11.sp),
                modifier = Modifier.padding(top = 8.dp),
            )
        }
        error?.let { Text(error!!, style = WxType.caption.copy(color = WxColor.red, fontSize = 12.sp), modifier = Modifier.padding(top = 6.dp)) }
    }
}

/* ------------------------------------------------------------------ 红包卡 */

@Composable
private fun RedPacketChatCard(text: String, repository: CoreRepository?) {
    val packetId = remember(text) { parseJsonField(text, "packet_id") }
    val blessing = remember(text) { parseJsonField(text, "memo") ?: parseJsonField(text, "blessing") }
    var claim by remember { mutableStateOf<FfiRedPacketClaim?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    Column(
        Modifier.width(248.dp).clip(RoundedCornerShape(10.dp))
            .background(Brush.verticalGradient(listOf(Color(0xFFF0564A), Color(0xFFD93A2E))))
            .padding(14.dp),
    ) {
        Text(blessing ?: "恭喜发财，大吉大利", color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Spacer(Modifier.height(10.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.size(34.dp).clip(RoundedCornerShape(8.dp)).background(Color.White.copy(alpha = 0.18f)),
                contentAlignment = Alignment.Center,
            ) { Text("🧧", fontSize = 18.sp) }
            Spacer(Modifier.width(10.dp))
            Column(Modifier.weight(1f)) {
                if (claim != null) {
                    Text("已存入零钱", color = Color.White.copy(alpha = 0.9f), fontSize = 12.sp)
                    Text("¥${MoneyFormat.centsToYuan(claim!!.amountCents)}", color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Bold)
                } else {
                    Text("领取红包", color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                }
            }
            if (packetId != null && repository != null && claim == null) {
                Box(
                    Modifier.clip(RoundedCornerShape(16.dp)).background(Color.White)
                        .clickable(enabled = !busy) {
                            if (busy) return@clickable
                            busy = true; error = null
                            scope.launch {
                                runCatching { repository.redPacketClaim(packetId) }
                                    .onSuccess { claim = it }
                                    .onFailure { error = MoneyFormat.commerceErrorText(it) }
                                busy = false
                            }
                        }
                        .padding(horizontal = 14.dp, vertical = 7.dp),
                ) {
                    if (busy) CircularProgressIndicator(Modifier.size(14.dp), color = WxColor.red, strokeWidth = 2.dp)
                    else Text("开", color = WxColor.red, fontSize = 14.sp, fontWeight = FontWeight.Bold)
                }
            }
        }
        if (packetId == null) {
            Text(
                "红包卡片消息格式待服务端落库（packet_id）；当前仅展示消息原文。",
                color = Color.White.copy(alpha = 0.85f), fontSize = 11.sp, modifier = Modifier.padding(top = 8.dp),
            )
        }
        error?.let { Text(error!!, color = Color.White, fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp)) }
    }
}

@Composable
private fun CardAction(label: String, modifier: Modifier, busy: Boolean, filled: Boolean = false, onClick: () -> Unit) {
    Box(
        modifier = modifier.height(34.dp).clip(RoundedCornerShape(8.dp))
            .background(if (filled) WxColor.switchOn else WxColor.field)
            .clickable(enabled = !busy, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        if (busy) CircularProgressIndicator(Modifier.size(16.dp), color = if (filled) Color.White else WxColor.ink2, strokeWidth = 2.dp)
        else Text(label, fontSize = 13.sp, color = if (filled) Color.White else WxColor.ink, fontWeight = FontWeight.Medium)
    }
}
