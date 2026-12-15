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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import kotlinx.coroutines.launch
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.data.money.MoneyRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.money.MoneyAmounts
import com.wxlike.mobile.ui.v2.domain.money.MoneyRepository
import com.wxlike.mobile.ui.v2.domain.money.MoneyStatementEntry
import com.wxlike.mobile.ui.v2.domain.money.MoneyWalletBalance

/**
 * 钱包基础页：真实余额 + 流水分页 + 充值/提现 BLOCKED 标注。
 * 不提供假余额；余额/流水全部来自 commerce balance.get / statement.page。
 *
 * A-3：本页只依赖 [MoneyRepository] 与 `ui.v2.domain.money.*`，不 import uniffi；
 * 金额在 domain 层统一为整数分 [Long]，展示经 [MoneyAmounts] 整数换算，无浮点。
 */
@Composable
fun WalletPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    val money = remember(repo) { repo?.let { MoneyRepositoryAdapter(it) } }

    var balance by remember { mutableStateOf<MoneyWalletBalance?>(null) }
    var balanceError by remember { mutableStateOf<String?>(null) }
    var entries by remember { mutableStateOf<List<MoneyStatementEntry>>(emptyList()) }
    var nextCursor by remember { mutableStateOf("") }
    var hasMore by remember { mutableStateOf(false) }
    var loadingMore by remember { mutableStateOf(false) }
    var initialLoading by remember { mutableStateOf(true) }
    var statementError by remember { mutableStateOf<String?>(null) }

    fun loadInitial() {
        val m = money ?: return
        initialLoading = true
        balanceError = null
        statementError = null
        scope.launch {
            runCatching { m.walletBalance() }
                .onSuccess { balance = it }
                .onFailure { balanceError = MoneyFormat.commerceErrorText(it) }
            runCatching { m.walletStatement("", 20L) }
                .onSuccess { page ->
                    entries = page.items
                    nextCursor = page.nextCursor
                    hasMore = page.hasMore
                }
                .onFailure { statementError = MoneyFormat.commerceErrorText(it) }
            initialLoading = false
        }
    }

    LaunchedEffect(repo) { loadInitial() }

    fun loadMore() {
        val m = money ?: return
        if (loadingMore || !hasMore || nextCursor.isBlank()) return
        loadingMore = true
        scope.launch {
            runCatching { m.walletStatement(nextCursor, 20L) }
                .onSuccess { page ->
                    entries = entries + page.items
                    nextCursor = page.nextCursor
                    hasMore = page.hasMore
                }
                .onFailure { statementError = MoneyFormat.commerceErrorText(it) }
            loadingMore = false
        }
    }

    WxScreen(bg = WxColor.pageBg) {
        WalletHeader(title = "钱包", onBack = { nav.pop() })

        if (repo == null) {
            WxEmpty(title = "核心未就绪", desc = "本地核心未连接，无法读取钱包。")
            return@WxScreen
        }

        // 余额卡（真实服务端账本）。
        Column(
            Modifier.fillMaxWidth().padding(12.dp).clip(RoundedCornerShape(14.dp))
                .background(Brush.verticalGradient(listOf(Color(0xFF2B2B33), Color(0xFF1C1C22))))
                .padding(20.dp),
        ) {
            Text("可用余额（元）", style = WxType.caption.copy(color = Color.White.copy(alpha = 0.7f)))
            // balance 是 by remember 委托属性，无法 smart cast；先拷到局部 val 再判空使用。
            val balanceValue = balance
            if (balanceValue != null) {
                Text(
                    MoneyAmounts.centsToYuan(balanceValue.availableCents),
                    color = Color.White, fontSize = 38.sp, fontWeight = FontWeight.Bold,
                    modifier = Modifier.padding(top = 6.dp),
                )
                Text(
                    "总额 ¥${MoneyAmounts.centsToYuan(balanceValue.totalCents)} · 冻结 ¥${MoneyAmounts.centsToYuan(balanceValue.lockedCents)} · ${balanceValue.currency}",
                    color = Color.White.copy(alpha = 0.7f), fontSize = 12.sp, modifier = Modifier.padding(top = 6.dp),
                )
            } else if (balanceError != null) {
                Text(balanceError!!, color = Color(0xFFFFB4AB), fontSize = 13.sp, modifier = Modifier.padding(top = 8.dp))
            } else {
                CircularProgressIndicator(Modifier.padding(top = 12.dp).size(22.dp), color = Color.White, strokeWidth = 2.dp)
            }
            Spacer(Modifier.height(14.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                WalletActionButton("充值", Modifier.weight(1f)) {
                    toast("充值未接入：外部支付渠道未接入（BLOCKED），当前仅展示服务端账本余额。")
                }
                WalletActionButton("提现", Modifier.weight(1f)) {
                    toast("提现未接入：外部支付渠道未接入（BLOCKED），无法发起提现。")
                }
            }
        }

        MoneyBlockedNotice(
            title = "外部支付渠道未接入",
            reason = "充值/提现/银行卡支付均未接入外部支付清算平面（BLOCKED）。本页余额与流水来自服务端 commerce 账本（balance.get / statement.page），不提供任何演示余额。",
        )

        Text("账单明细", style = WxType.section, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 6.dp))

        if (initialLoading) {
            Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(Modifier.size(24.dp), color = WxColor.green)
            }
        } else if (entries.isEmpty() && statementError == null) {
            WxEmpty(title = "暂无流水", desc = "账户还没有资金变动记录。")
        } else {
            LazyColumn(
                Modifier.weight(1f).fillMaxWidth(),
                state = rememberLazyListState(),
            ) {
                items(entries, key = { it.entryId.ifBlank { it.journalId } }) { e ->
                    StatementRow(e)
                }
                item {
                    if (loadingMore) {
                        Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
                            CircularProgressIndicator(Modifier.size(20.dp), color = WxColor.green)
                        }
                    } else if (hasMore) {
                        Box(
                            Modifier.fillMaxWidth().clickable { loadMore() }.padding(16.dp),
                            contentAlignment = Alignment.Center,
                        ) { Text("加载更多", style = WxType.caption.copy(color = WxColor.link)) }
                    }
                }
            }
        }
        statementError?.let { MoneyErrorBanner(it) }
    }
}

@Composable
private fun WalletActionButton(label: String, modifier: Modifier, onClick: () -> Unit) {
    Box(
        modifier = modifier.height(40.dp).clip(RoundedCornerShape(8.dp))
            .background(Color.White.copy(alpha = 0.14f)).clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = Color.White, fontSize = 15.sp) }
}

@Composable
private fun StatementRow(e: MoneyStatementEntry) {
    // domain 层金额已是带符号 Long 分，直接判正负（旧实现对 FFI 字符串 toLongOrNull 的兜底语义保留为 >=0）。
    val positive = e.amountCents >= 0L
    Row(
        Modifier.fillMaxWidth().background(WxColor.white).padding(horizontal = 16.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(e.memo.ifBlank { "资金变动" }, style = WxType.body.copy(fontSize = 15.sp), maxLines = 1)
            Text("${e.createdAt} · ${e.entryId}", style = WxType.caption.copy(fontSize = 11.sp), maxLines = 1)
        }
        Text(
            (if (positive) "+" else "-") + "¥${MoneyAmounts.centsToYuan(e.amountCents)}",
            style = WxType.body.copy(fontSize = 15.sp, color = if (positive) WxColor.switchOn else WxColor.ink),
        )
    }
    Box(Modifier.fillMaxWidth().height(1.dp).background(WxColor.hair).padding(start = 16.dp))
}

@Composable
private fun WalletHeader(title: String, onBack: () -> Unit) {
    Row(Modifier.fillMaxWidth().background(WxColor.pageBg).padding(horizontal = 8.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).clickable(onClick = onBack), contentAlignment = Alignment.CenterStart) {
            androidx.compose.material3.Icon(WxIconsV4.Nav.ChevronLeft, contentDescription = "返回", tint = WxColor.ink, modifier = Modifier.size(24.dp))
        }
        Text(title, style = WxType.navTitleSmall, modifier = Modifier.weight(1f), textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        Spacer(Modifier.width(36.dp))
    }
}
