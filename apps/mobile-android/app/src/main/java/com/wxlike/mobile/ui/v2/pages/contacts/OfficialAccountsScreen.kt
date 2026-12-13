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

data class OfficialAccountsUiState(
    val status: ContactsStatus = ContactsStatus.UNAVAILABLE,
    val query: String = "",
    val searchVisible: Boolean = false,
    val entries: List<AccountEntry> = emptyList(),
)

/** 公众号 StateHolder（D7）：当前无 official FFI 通道，固定 UNAVAILABLE，不伪造 AbroadRadio/DeepSeek。 */
class OfficialAccountsStateHolder(
    @Suppress("unused") private val repo: CoreRepository?,
    @Suppress("unused") private val scope: CoroutineScope,
) : ContactsStateHolder<OfficialAccountsUiState>(OfficialAccountsUiState()) {
    fun load() = update { copy(status = ContactsStatus.UNAVAILABLE) }
    fun onQueryChange(q: String) = update { copy(query = q) }
    fun toggleSearch() = update { copy(searchVisible = !searchVisible, query = "") }
}

/** 公众号（截图 06，原「订阅号」文案已改）。 */
@Composable
fun OfficialAccountsScreen(nav: WxNav) {
    val repo = com.wxlike.mobile.ui.v2.LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(repo) { OfficialAccountsStateHolder(repo, scope) }
    val state by holder.state.collectAsState()
    val toast = LocalWxToast.current
    LaunchedEffect(Unit) { holder.load() }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(
            title = "公众号",
            onBack = { nav.pop() },
            actions = {
                WxButtons.WxNavIconButton(onClick = { holder.toggleSearch() }, icon = WxIcons.Nav.Search)
                WxButtons.WxNavIconButton(onClick = { toast("更多操作当前版本未接入") }, icon = WxIcons.Nav.More)
            },
        )
        if (state.searchVisible) {
            ContactsSearchBar(value = state.query, onValueChange = holder::onQueryChange, hint = "搜索公众号")
        }
        ContactsStateBody(
            status = state.status,
            onRetry = holder::load,
            unavailableTitle = "暂无公众号",
            unavailableReason = OFFICIAL_UNAVAILABLE_REASON,
        ) {
            AlphabeticAccountsBody(entries = state.entries, onOpen = { })
        }
    }
}
