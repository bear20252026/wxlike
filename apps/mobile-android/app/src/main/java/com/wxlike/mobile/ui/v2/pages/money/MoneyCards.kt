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
import androidx.compose.runtime.LaunchedEffect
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
import com.wxlike.mobile.ui.v2.data.money.MoneyRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.money.MoneyAmounts
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketClaim
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransferStatus
import com.wxlike.mobile.ui.v2.domain.money.RedPacketPolicy
import org.json.JSONObject

/**
 * 聊天资金消息卡（客户端只消费，不伪造消息）。
 *
 * 现状（见报告）：commerce 在 transfer.create / redpacket.create 时**尚未向会话写入
 * kind=transfer/redpacket 的卡片消息**，因此正常历史里暂时不会出现这些卡。这里做
 * forward-compatible 渲染：一旦服务端落库这类消息（text 内可带 transfer_id/packet_id/
 * amount_cents/status/memo 的 JSON），聊天流即渲染卡片；无 id 时只展示服务端原文，
 * 绝不前端本地伪造一条已发送消息。
 *
 * A-3：本文件不 import uniffi；内部经 [MoneyRepositoryAdapter] 走 domain 接口。
 * 公开签名仍接收 [CoreRepository]（ChatScreen / chat/ChatPageScreen 调用方不变），CoreRepository 本身
 * 不是 FFI 类型；FFI 依赖只存在于 data 层。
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
    val money = remember(repository) { repository?.let { MoneyRepositoryAdapter(it) } }
    val transferId = remember(text) { parseJsonField(text, "transfer_id") }
    val amountCents = remember(text) { parseJsonField(text, "amount_cents")?.toLongOrNull() }
    val memo = remember(text) { parseJsonField(text, "memo") }
    var detail by remember { mutableStateOf<MoneyTransfer?>(null) }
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
                Text("¥${MoneyAmounts.centsToYuan(amountCents)}", style = WxType.body.copy(fontSize = 16.sp, fontWeight = FontWeight.Medium))
            }
        }

        if (transferId != null && money != null) {
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                CardAction("查询状态", Modifier.weight(1f), busy) {
                    if (busy) return@CardAction
                    busy = true; error = null
                    scope.launch {
                        runCatching { money.transferGet(transferId) }
                            .onSuccess { detail = it }
                            .onFailure { error = MoneyFormat.commerceErrorText(it) }
                        busy = false
                    }
                }
                if (MoneyTransferStatus.isPending(detail?.status)) {
                    CardAction("确认收款", Modifier.weight(1f), busy, filled = true) {
                        if (busy) return@CardAction
                        busy = true; error = null
                        scope.launch {
                            runCatching { money.transferAccept(transferId) }
                                .onSuccess { detail = it }
                                .onFailure { error = MoneyFormat.commerceErrorText(it) }
                            busy = false
                        }
                    }
                    CardAction("拒绝", Modifier.weight(1f), busy) {
                        if (busy) return@CardAction
                        busy = true; error = null
                        scope.launch {
                            runCatching { money.transferReject(transferId) }
                                .onSuccess { detail = it }
                                .onFailure { error = MoneyFormat.commerceErrorText(it) }
                            busy = false
                        }
                    }
                }
            }
            detail?.let {
                Text("状态：${it.status} · ¥${MoneyAmounts.centsToYuan(it.amountCents)}", style = WxType.caption, modifier = Modifier.padding(top = 8.dp))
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
    val money = remember(repository) { repository?.let { MoneyRepositoryAdapter(it) } }
    val packetId = remember(text) { parseJsonField(text, "packet_id") }
    val blessing = remember(text) { parseJsonField(text, "memo") ?: parseJsonField(text, "blessing") }
    // best-effort 发送方：服务端落库的卡片 JSON 若带 sender_id/sender 则用于客户端拦截；
    // FFI FfiRedPacket 不暴露 sender_id，缺失时不臆断、不拦截接收方（服务端 claim 权威裁定）。
    val senderId = remember(text) { parseJsonField(text, "sender_id") ?: parseJsonField(text, "sender") }
    var myId by remember { mutableStateOf<String?>(null) }
    var claim by remember { mutableStateOf<MoneyRedPacketClaim?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    LaunchedEffect(money) {
        val m = money ?: return@LaunchedEffect
        runCatching { m.session() }.onSuccess { myId = it.userId }
    }
    val senderBlocked = RedPacketPolicy.isSenderClaimBlocked(senderId, myId)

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
                    Text("¥${MoneyAmounts.centsToYuan(claim!!.amountCents)}", color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Bold)
                } else if (senderBlocked) {
                    Text("这是你发出的红包", color = Color.White.copy(alpha = 0.9f), fontSize = 12.sp)
                } else {
                    Text("领取红包", color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                }
            }
            when {
                claim != null -> Unit
                senderBlocked -> {
                    // 发送方不能领取自己发的红包：客户端硬拦截，不发 claim、不伪造成功。
                    Box(
                        Modifier.clip(RoundedCornerShape(16.dp)).background(Color.White.copy(alpha = 0.25f))
                            .padding(horizontal = 14.dp, vertical = 7.dp),
                    ) {
                        Text("不可领取", color = Color.White, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    }
                }
                packetId != null && money != null -> {
                    Box(
                        Modifier.clip(RoundedCornerShape(16.dp)).background(Color.White)
                            .clickable(enabled = !busy) {
                                if (busy) return@clickable
                                busy = true; error = null
                                scope.launch {
                                    runCatching { money.redPacketClaim(packetId) }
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
