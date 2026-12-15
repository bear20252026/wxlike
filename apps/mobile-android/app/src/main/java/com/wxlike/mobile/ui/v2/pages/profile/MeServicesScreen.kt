package com.wxlike.mobile.ui.v2.pages.profile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStateHolder
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStatus
import kotlinx.coroutines.CoroutineScope

/** 服务页 UiState：服务聚合层无投影，终态 UNAVAILABLE。 */
data class MeServicesUiState(val status: ContactsStatus = ContactsStatus.UNAVAILABLE)

class MeServicesStateHolder(
    @Suppress("unused") private val scope: CoroutineScope,
) : ContactsStateHolder<MeServicesUiState>(MeServicesUiState()) {
    fun load() = update { copy(status = ContactsStatus.UNAVAILABLE) }
}

/**
 * 「服务」二级屏（设计图 A 版第一行）。
 * 真实情况：CoreRepository 无 services()/serviceGrid() 聚合投影，本线不跨引旧钱包页、
 * 不渲染设计图示例九宫格；四态容器复用 ContactsStateBody，终态 UNAVAILABLE 写明缺失层。
 */
@Composable
fun MeServicesScreen(nav: WxNav) {
    val scope = rememberCoroutineScope()
    val holder = remember { MeServicesStateHolder(scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    MeUnavailableScaffold(
        title = "服务",
        reason = ME_SERVICES_REASON,
        status = state.status,
        onBack = { nav.pop() },
        onRetry = holder::load,
    )
}
