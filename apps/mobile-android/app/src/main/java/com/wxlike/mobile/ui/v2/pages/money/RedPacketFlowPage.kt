package com.wxlike.mobile.ui.v2.pages.money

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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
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
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.data.money.MoneyRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.money.MoneyAmounts
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacket
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketClaim
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketDetail
import com.wxlike.mobile.ui.v2.domain.money.MoneyRepository
import com.wxlike.mobile.ui.v2.domain.money.RedPacketPolicy

private enum class RpStage { SEND, RESULT }

/**
 * 发红包端到端流程（截图 3）：金额 / 祝福语 / 红包封面 → redpacket.create →
 * 结果卡 → 领取（金额只取 redpacket.claim 服务端返回）→ 已领完/已过期/已领取过三态 + 明细。
 *
 * 注意：服务端当前不存储封面（cover_id 仅透传），自定义封面为 BLOCKED（见封面页）。
 *
 * A-3：本页只依赖 [MoneyRepository] 与 `ui.v2.domain.money.*`，不 import uniffi。
 * 发送方约束：本流程结果页的红包由本设备刚创建（locallyCreatedByMe=true），按
 * [RedPacketPolicy] 客户端硬拦截“发送方领取自己发的红包”，不发起 claim、不伪造成功；
 * 服务端权威拦截另单负责（当前服务端 claim 尚未显式拒绝发送方，见 A-3 报告风险）。
 */
@Composable
fun RedPacketFlowPage(nav: WxNav, convId: String?) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    val money = remember(repo) { repo?.let { MoneyRepositoryAdapter(it) } }

    var stage by remember { mutableStateOf(RpStage.SEND) }
    var amountYuan by remember { mutableStateOf("") }
    var blessing by remember { mutableStateOf("恭喜发财，大吉大利") }
    var creating by remember { mutableStateOf(false) }
    var createError by remember { mutableStateOf<String?>(null) }
    var packet by remember { mutableStateOf<MoneyRedPacket?>(null) }
    var myId by remember { mutableStateOf<String?>(null) }

    var claimBusy by remember { mutableStateOf(false) }
    var claim by remember { mutableStateOf<MoneyRedPacketClaim?>(null) }
    var claimError by remember { mutableStateOf<String?>(null) }
    var detail by remember { mutableStateOf<MoneyRedPacketDetail?>(null) }

    // 取当前登录用户，供发送方判定（失败不阻塞发红包；本地创建标记仍保证发送方拦截）。
    LaunchedEffect(money) {
        val m = money ?: return@LaunchedEffect
        runCatching { m.session() }.onSuccess { myId = it.userId }
    }

    if (repo == null) {
        WxScreen { WxEmpty(title = "核心未就绪", desc = "本地核心未连接，无法发送红包。") }
        return
    }
    if (convId.isNullOrBlank()) {
        WxScreen {
            RpHeader(title = "发红包", onBack = { nav.pop() })
            WxEmpty(title = "请从聊天会话进入", desc = "红包需要绑定会话（conversation_id），请在聊天右上角“+”中选择红包。")
        }
        return
    }
    val moneyRepo = money ?: return

    when (stage) {
        RpStage.SEND -> SendScreen(
            amountYuan = amountYuan,
            blessing = blessing,
            creating = creating,
            error = createError,
            coverName = MoneyCoverSelection.selectedCoverName,
            onBack = { nav.pop() },
            onAmountChange = { amountYuan = filterYuanInput(it) },
            onBlessingChange = { if (it.length <= 60) blessing = it },
            onOpenCovers = { nav.push(WxDestination.RedPacket(openCovers = true)) },
            onSubmit = {
                val cents = MoneyAmounts.yuanInputToCents(amountYuan)
                if (!MoneyAmounts.isPositiveCents(cents)) {
                    createError = "请输入正确的红包金额（大于 0，最多两位小数）"
                    return@SendScreen
                }
                creating = true
                createError = null
                scope.launch {
                    try {
                        val rp = moneyRepo.redPacketCreate(
                            convId = convId,
                            amountCents = cents!!,
                            count = 1L,
                            blessing = blessing.ifBlank { "恭喜发财，大吉大利" },
                            coverId = MoneyCoverSelection.selectedCoverId,
                        )
                        packet = rp
                        stage = RpStage.RESULT
                        toast("红包已发出")
                    } catch (e: Throwable) {
                        createError = MoneyFormat.commerceErrorText(e)
                    } finally {
                        creating = false
                    }
                }
            },
        )

        RpStage.RESULT -> {
            val rp = packet
            if (rp == null) {
                LaunchedEffect(Unit) { stage = RpStage.SEND }
            } else {
                // 本流程的红包由本设备刚发出：发送方视角，客户端硬拦截领取自己的红包。
                val senderBlocked = RedPacketPolicy.claimDecision(
                    packetStatus = rp.status,
                    senderId = myId,
                    currentUserId = myId,
                    existingClaim = claim,
                    locallyCreatedByMe = true,
                ) == RedPacketPolicy.ClaimDecision.SENDER_BLOCKED
                ResultScreen(
                    packet = rp,
                    claim = claim,
                    claimBusy = claimBusy,
                    claimError = claimError,
                    detail = detail,
                    senderBlocked = senderBlocked,
                    onBack = { nav.pop() },
                    onClaim = {
                        // 双保险：即使 UI 按钮被绕过，发送方也不发起 claim。
                        if (senderBlocked || claimBusy || claim != null) return@ResultScreen
                        claimBusy = true
                        claimError = null
                        scope.launch {
                            try {
                                val c = moneyRepo.redPacketClaim(rp.packetId)
                                claim = c
                                toast("已存入零钱")
                            } catch (e: Throwable) {
                                val text = MoneyFormat.commerceErrorText(e)
                                claimError = text
                                // 已领完/已过期/已领取过：用 redpacket.get 取权威状态与明细。
                                runCatching { moneyRepo.redPacketGet(rp.packetId) }
                                    .onSuccess { detail = it }
                            } finally {
                                claimBusy = false
                            }
                        }
                    },
                    onLoadDetail = {
                        scope.launch {
                            runCatching { moneyRepo.redPacketGet(rp.packetId) }
                                .onSuccess { detail = it }
                                .onFailure { claimError = MoneyFormat.commerceErrorText(it) }
                        }
                    },
                )
            }
        }
    }
}

/** 红包金额输入过滤：数字 + 单个小数点 + 两位小数。 */
private fun filterYuanInput(input: String): String {
    val filtered = input.filter { it.isDigit() || it == '.' }
    val firstDot = filtered.indexOf('.')
    val cleaned = if (firstDot >= 0) {
        filtered.substring(0, firstDot + 1) + filtered.substring(firstDot + 1).replace(".", "")
    } else filtered
    val parts = cleaned.split(".")
    return if (parts.size == 2 && parts[1].length > 2) "${parts[0]}.${parts[1].take(2)}" else cleaned
}

/* ------------------------------------------------------------------ 发红包页（截图 3） */

@Composable
private fun SendScreen(
    amountYuan: String,
    blessing: String,
    creating: Boolean,
    error: String?,
    coverName: String,
    onBack: () -> Unit,
    onAmountChange: (String) -> Unit,
    onBlessingChange: (String) -> Unit,
    onOpenCovers: () -> Unit,
    onSubmit: () -> Unit,
) {
    WxScreen(bg = WxColor.pageBg) {
        RpHeader(title = "发红包", onBack = onBack, rightMore = true)
        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState())) {
            // 金额 / 祝福语 / 封面 分组白卡（截图 3；仅视觉圆角与外边距，不改任何业务调用）。
            Column(
                Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 8.dp)
                    .clip(RoundedCornerShape(12.dp)).background(WxColor.white),
            ) {
                // 金额行。
                Row(
                    Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("金额", style = WxType.body.copy(fontSize = 16.sp), modifier = Modifier.width(72.dp))
                    TextField(
                        value = amountYuan,
                        onValueChange = onAmountChange,
                        placeholder = { Text("¥0.00", style = WxType.body.copy(color = WxColor.ink3)) },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                        colors = TextFieldDefaults.colors(
                            focusedContainerColor = Color.Transparent,
                            unfocusedContainerColor = Color.Transparent,
                            focusedIndicatorColor = Color.Transparent,
                            unfocusedIndicatorColor = Color.Transparent,
                        ),
                    )
                }
                Box(Modifier.fillMaxWidth().height(1.dp).background(WxColor.hair).padding(start = 16.dp))
                // 祝福语行。
                Row(
                    Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TextField(
                        value = blessing,
                        onValueChange = onBlessingChange,
                        placeholder = { Text("恭喜发财，大吉大利", style = WxType.body.copy(color = WxColor.ink3)) },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                        colors = TextFieldDefaults.colors(
                            focusedContainerColor = Color.Transparent,
                            unfocusedContainerColor = Color.Transparent,
                            focusedIndicatorColor = Color.Transparent,
                            unfocusedIndicatorColor = Color.Transparent,
                        ),
                    )
                    Text("😊", fontSize = 18.sp)
                }
                Box(Modifier.fillMaxWidth().height(1.dp).background(WxColor.hair).padding(start = 16.dp))
                // 红包封面行。
                Row(
                    Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 16.dp).clickable(onClick = onOpenCovers),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("红包封面", style = WxType.body.copy(fontSize = 16.sp), modifier = Modifier.weight(1f))
                    Text(coverName, style = WxType.caption.copy(color = WxColor.ink2), maxLines = 1)
                    Spacer(Modifier.width(6.dp))
                    Text("›", fontSize = 20.sp, color = WxColor.chevron)
                }
            }

            // 中央大金额。
            val cents = MoneyAmounts.yuanInputToCents(amountYuan)
            val parts = MoneyAmounts.centsToYuanParts(cents)
            Row(
                Modifier.fillMaxWidth().padding(top = 28.dp),
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.Bottom,
            ) {
                Text("¥", fontSize = 26.sp, color = WxColor.ink, fontWeight = FontWeight.Medium)
                Text("${parts.first}.${parts.second}", fontSize = 44.sp, color = WxColor.ink, fontWeight = FontWeight.Medium)
            }

            error?.let { MoneyErrorBanner(it) }

            // 红色“塞钱进红包”按钮（截图 3）。
            Box(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 24.dp, vertical = 20.dp)
                    .height(48.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (!creating) WxColor.red else WxColor.red.copy(alpha = 0.5f))
                    .clickable(enabled = !creating, onClick = onSubmit),
                contentAlignment = Alignment.Center,
            ) {
                if (creating) CircularProgressIndicator(Modifier.size(22.dp), color = Color.White, strokeWidth = 2.dp)
                else Text("塞钱进红包", color = Color.White, fontSize = 17.sp, fontWeight = FontWeight.Medium)
            }

            Text(
                "未领取的红包，将于24小时后发起退款",
                style = WxType.caption.copy(color = WxColor.ink3, fontSize = 12.sp),
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                textAlign = TextAlign.Center,
            )
        }
    }
}

/* ------------------------------------------------------------------ 结果 / 领取 */

@Composable
private fun ResultScreen(
    packet: MoneyRedPacket,
    claim: MoneyRedPacketClaim?,
    claimBusy: Boolean,
    claimError: String?,
    detail: MoneyRedPacketDetail?,
    senderBlocked: Boolean,
    onBack: () -> Unit,
    onClaim: () -> Unit,
    onLoadDetail: () -> Unit,
) {
    WxScreen(bg = WxColor.pageBg) {
        RpHeader(title = "红包", onBack = onBack)
        Column(Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp)) {
            // 红包卡。
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp))
                    .background(Brush.verticalGradient(listOf(Color(0xFFF0564A), Color(0xFFD93A2E))))
                    .padding(20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text("恭喜发财，大吉大利", color = Color.White.copy(alpha = 0.92f), fontSize = 15.sp)
                Spacer(Modifier.height(14.dp))
                Text("¥${MoneyAmounts.centsToYuan(packet.totalCents)}", color = Color.White, fontSize = 38.sp, fontWeight = FontWeight.Bold)
                Text("共 ${packet.count} 个 · ${packet.status}", color = Color.White.copy(alpha = 0.85f), fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp))
                Spacer(Modifier.height(16.dp))
                when {
                    claim != null -> {
                        Column(
                            Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(Color.White.copy(alpha = 0.16f)).padding(14.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text("已存入零钱", color = Color.White, fontSize = 14.sp)
                            Text("¥${MoneyAmounts.centsToYuan(claim.amountCents)}", color = Color.White, fontSize = 28.sp, fontWeight = FontWeight.Bold, modifier = Modifier.padding(top = 4.dp))
                            Text("领取时间 ${claim.claimedAt}", color = Color.White.copy(alpha = 0.8f), fontSize = 11.sp)
                        }
                    }
                    senderBlocked -> {
                        // 发送方不能领取自己发的红包：客户端硬约束，不展示可点领取按钮、不发 claim。
                        Box(
                            Modifier.fillMaxWidth().height(44.dp).clip(RoundedCornerShape(22.dp))
                                .background(Color.White.copy(alpha = 0.16f)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text("这是你发出的红包，等待好友领取", color = Color.White, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                        }
                    }
                    else -> {
                        Box(
                            Modifier.fillMaxWidth().height(44.dp).clip(RoundedCornerShape(22.dp))
                                .background(Color.White).clickable(enabled = !claimBusy, onClick = onClaim),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (claimBusy) CircularProgressIndicator(Modifier.size(20.dp), color = WxColor.red, strokeWidth = 2.dp)
                            else Text("领取红包", color = WxColor.red, fontSize = 16.sp, fontWeight = FontWeight.Medium)
                        }
                    }
                }
            }

            claimError?.let { MoneyErrorBanner(it) }

            // 三态提示（已领完/已过期/已领取过）由服务端错误码 + get 详情裁定。
            Spacer(Modifier.height(12.dp))
            Box(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(WxColor.white)
                    .clickable(onClick = onLoadDetail).padding(14.dp),
            ) { Text("查看领取明细", style = WxType.body.copy(fontSize = 14.sp, color = WxColor.link)) }

            if (detail != null) {
                Spacer(Modifier.height(10.dp))
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(WxColor.white)) {
                    detail.claims.forEach { c ->
                        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(c.userId, style = WxType.caption, modifier = Modifier.weight(1f), maxLines = 1)
                            Text("¥${MoneyAmounts.centsToYuan(c.amountCents)}", style = WxType.body.copy(fontSize = 14.sp))
                        }
                    }
                    if (detail.claims.isEmpty()) {
                        Text("暂无领取记录", style = WxType.caption, modifier = Modifier.padding(14.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun RpHeader(title: String, onBack: () -> Unit, rightMore: Boolean = false) {
    Row(Modifier.fillMaxWidth().background(WxColor.pageBg).padding(horizontal = 8.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).clickable(onClick = onBack), contentAlignment = Alignment.CenterStart) {
            androidx.compose.material3.Icon(WxIconsV4.Nav.ChevronLeft, contentDescription = "返回", tint = WxColor.ink, modifier = Modifier.size(24.dp))
        }
        Text(title, style = WxType.navTitleSmall, modifier = Modifier.weight(1f), textAlign = TextAlign.Center)
        if (rightMore) {
            Box(Modifier.size(36.dp), contentAlignment = Alignment.Center) {
                Text("…", fontSize = 22.sp, color = WxColor.ink)
            }
        } else {
            Spacer(Modifier.width(36.dp))
        }
    }
}
