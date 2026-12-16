package com.wxlike.mobile.ui.v2.pages.settings

import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.WxlikeApp
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.data.outbox.OutboxRepositoryAdapter
import com.wxlike.mobile.ui.v2.data.session.SessionRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.session.connectionStatusLabel
import com.wxlike.mobile.ui.v2.pages.IntegrationStatusSheet
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStateHolder
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch

/** 设置页 StateHolder：收拢 [SettingsUiState]；协程编排保留在 Composable 效果/局部函数中。 */
private class SettingsPageStateHolder(
    initial: SettingsUiState,
) : ContactsStateHolder<SettingsUiState>(initial) {
    fun mutate(block: SettingsUiState.() -> SettingsUiState) = update(block)
}

/**
 * 设置（PARTIAL）：
 * - REAL：退出登录（session.logout()，成功才跳转，失败透出真实错误）、服务器地址只读展示、
 *   连接态只读展示、发件箱状态读取与手动补发（OutboxRepository status/flush）。
 * - 其余二级页均为 BLOCKED（见 IntegrationMatrix 与各页 WxBlockedScreen）。
 * 搜索框为诚实占位：设置项检索无 FFI/服务端通道，点击只说明原因，不产生假结果。
 *
 * B-2 拆分：FFI 类型（OutboxSummary/LiveState）经 outbox/session 两层 domain 下沉，UI 不 import uniffi。
 */
@Composable
fun SettingsPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val baseUrl = remember {
        (context.applicationContext as? WxlikeApp)?.container?.config?.baseUrl.orEmpty()
    }
    val outbox = remember(repo) { repo?.let { OutboxRepositoryAdapter(it) } }
    val session = remember(repo) { repo?.let { SessionRepositoryAdapter(it) } }
    val holder = remember { SettingsPageStateHolder(SettingsUiState(baseUrl = baseUrl)) }
    val state by holder.state.collectAsState()
    val connection by (session?.connectionState ?: flowOf(null)).collectAsState(initial = null)

    LaunchedEffect(outbox, state.outboxRefresh) {
        val r = outbox ?: return@LaunchedEffect
        holder.mutate { copy(outboxBusy = true, outboxError = null) }
        runCatching { r.status() }
            .onSuccess { o -> holder.mutate { copy(outbox = o) } }
            .onFailure { holder.mutate { copy(outboxError = it.message ?: it.toString()) } }
        holder.mutate { copy(outboxBusy = false) }
    }

    fun flushOutbox() {
        val r = outbox ?: run {
            holder.mutate { copy(outboxError = "核心未就绪，无法补发") }
            return
        }
        scope.launch {
            holder.mutate { copy(outboxBusy = true, outboxError = null, flushMsg = null) }
            runCatching { r.flush() }
                .onSuccess { report ->
                    holder.mutate {
                        copy(
                            flushMsg = flushOutboxMessage(report.sent, report.retrying, report.failed),
                            outboxRefresh = outboxRefresh + 1,
                        )
                    }
                }
                .onFailure { holder.mutate { copy(outboxError = it.message ?: it.toString()) } }
            holder.mutate { copy(outboxBusy = false) }
        }
    }

    fun doLogout() {
        // 0.6.0 Task 5：退出登录必须同时清 Keystore 密文、内存副本、WxlikeClient 内存 token
        // 与类型化核心凭据（container.logoutSession 统一收口），不能只清其中一层。
        val container = (context.applicationContext as? WxlikeApp)?.container
        if (container == null) {
            holder.mutate { copy(logoutError = "核心容器未就绪，无法登出") }
            return
        }
        scope.launch {
            holder.mutate { copy(loggingOut = true, logoutError = null) }
            runCatching { container.logoutSession() }
                .onSuccess { nav.reset(WxPage.LOGIN) }
                .onFailure { holder.mutate { copy(logoutError = it.message ?: it.toString()) } }
            holder.mutate { copy(loggingOut = false) }
        }
    }

    WxScreen {
        WxTopBar("设置", onBack = { nav.pop() })
        LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
            item {
                WxButtons.WxSearchFieldV3(
                    value = state.search,
                    onValueChange = { holder.mutate { copy(search = it) } },
                    hint = "搜索",
                    height = 32.dp,
                    centered = true,
                    onClick = { toast(SETTINGS_SEARCH_UNAVAILABLE_TOAST) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
            item { WxButtons.WxSectionBandV3("账号") }
            item { SettingsAccountCard(nav) }
            item { WxButtons.WxSectionBandV3("通用") }
            item { SettingsGeneralCard(nav) }
            item { WxButtons.WxSectionBandV3("功能") }
            item {
                SettingsFunctionCard(
                    nav = nav,
                    onPluginClick = { toast(SETTINGS_PLUGIN_UNAVAILABLE_TOAST) },
                    onMatrixClick = { holder.mutate { copy(showMatrix = true) } },
                )
            }
            item { WxButtons.WxSectionBandV3("连接与同步") }
            item {
                SettingsConnectionCard(
                    baseUrl = state.baseUrl,
                    connectionLabel = connectionStatusLabel(connection, repo != null),
                    outboxSublabel = outboxSublabel(state.outbox, state.outboxBusy, state.outboxError),
                    flushSublabel = flushCellSublabel(state.flushMsg),
                    logoutError = state.logoutError,
                    loggingOut = state.loggingOut,
                    onRefreshOutbox = { holder.mutate { copy(outboxRefresh = outboxRefresh + 1) } },
                    onFlush = { flushOutbox() },
                    onLogout = { doLogout() },
                )
            }
            item { Spacer(Modifier.height(16.dp)) }
        }
    }

    if (state.showMatrix) {
        IntegrationStatusSheet(onDismiss = { holder.mutate { copy(showMatrix = false) } })
    }
}
