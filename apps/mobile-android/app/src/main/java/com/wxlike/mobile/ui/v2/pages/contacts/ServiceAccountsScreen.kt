package com.wxlike.mobile.ui.v2.pages.contacts

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxTopBar
import kotlinx.coroutines.CoroutineScope

data class ServiceAccountsUiState(
    val status: ContactsStatus = ContactsStatus.UNAVAILABLE,
    val query: String = "",
    val searchVisible: Boolean = false,
    val entries: List<AccountEntry> = emptyList(),
)

/** 服务号 StateHolder（D7）：与公众号共用 official 通道缺失事实，固定 UNAVAILABLE。 */
class ServiceAccountsStateHolder(
    @Suppress("unused") private val repo: CoreRepository?,
    @Suppress("unused") private val scope: CoroutineScope,
) : ContactsStateHolder<ServiceAccountsUiState>(ServiceAccountsUiState()) {
    fun load() = update { copy(status = ContactsStatus.UNAVAILABLE) }
    fun onQueryChange(q: String) = update { copy(query = q) }
    fun toggleSearch() = update { copy(searchVisible = !searchVisible, query = "") }
}

/** 服务号（截图 07，原「服务通知」文案已改）。 */
@Composable
fun ServiceAccountsScreen(nav: WxNav) {
    val repo = com.wxlike.mobile.ui.v2.LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(repo) { ServiceAccountsStateHolder(repo, scope) }
    val state by holder.state.collectAsState()
    val toast = LocalWxToast.current
    LaunchedEffect(Unit) { holder.load() }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(
            title = "服务号",
            onBack = { nav.pop() },
            actions = {
                WxButtons.WxNavIconButton(onClick = { holder.toggleSearch() }, icon = WxIcons.Nav.Search)
                WxButtons.WxNavIconButton(onClick = { toast("更多操作当前版本未接入") }, icon = WxIcons.Nav.More)
            },
        )
        if (state.searchVisible) {
            ContactsSearchBar(value = state.query, onValueChange = holder::onQueryChange, hint = "搜索服务号")
        }
        ContactsStateBody(
            status = state.status,
            onRetry = holder::load,
            unavailableTitle = "暂无服务号",
            unavailableReason = OFFICIAL_UNAVAILABLE_REASON,
        ) {
            AlphabeticAccountsBody(entries = state.entries, onOpen = { })
        }
    }
}
