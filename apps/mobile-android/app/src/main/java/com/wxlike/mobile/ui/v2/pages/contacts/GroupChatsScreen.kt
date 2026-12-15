package com.wxlike.mobile.ui.v2.pages.contacts

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.model.ContactGroupConversation
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.navigation.ConversationId
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

data class GroupChatsUiState(
    val status: ContactsStatus = ContactsStatus.LOADING,
    val groups: List<ContactGroupConversation> = emptyList(),
    val query: String = "",
    val searchVisible: Boolean = false,
    val errorCode: String? = null,
    val errorMessage: String? = null,
)

class GroupChatsStateHolder(
    private val repo: CoreRepository?,
    private val scope: CoroutineScope,
) : ContactsStateHolder<GroupChatsUiState>(GroupChatsUiState()) {

    fun load() {
        val repository = repo ?: run { update { copy(status = ContactsStatus.UNAVAILABLE) }; return }
        update { copy(status = ContactsStatus.LOADING, errorCode = null, errorMessage = null) }
        scope.launch {
            runCatching { repository.contactGroupConversations() }
                .onSuccess { rows ->
                    update { copy(status = ContactsStatus.READY, groups = filterGroupConversations(rows)) }
                }
                .onFailure { t ->
                    val failure = t as? com.wxlike.mobile.core.CoreFailure
                    update {
                        copy(
                            status = ContactsStatus.FAILED,
                            errorCode = failure?.stableCode() ?: "UNKNOWN",
                            errorMessage = t.message ?: t.javaClass.simpleName,
                        )
                    }
                }
        }
    }

    fun onQueryChange(q: String) = update { copy(query = q) }
    fun toggleSearch() = update { copy(searchVisible = !searchVisible, query = "") }
}

/** 群聊（截图 04）：灰带「群聊」+ 48dp 群头像 + 群名 + 底部真实计数；数据来自 conversations()。 */
@Composable
fun GroupChatsScreen(nav: WxNav) {
    val repo = com.wxlike.mobile.ui.v2.LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(repo) { GroupChatsStateHolder(repo, scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    val filtered = remember(state.groups, state.query) {
        val q = state.query.trim().lowercase()
        if (q.isEmpty()) state.groups else state.groups.filter { it.title.lowercase().contains(q) }
    }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(
            title = "群聊",
            onBack = { nav.pop() },
            actions = {
                WxButtons.WxNavIconButton(onClick = { holder.toggleSearch() }, icon = WxIcons.Nav.Search)
            },
        )
        if (state.searchVisible) {
            ContactsSearchBar(value = state.query, onValueChange = holder::onQueryChange, hint = "搜索群聊")
        }
        ContactsStateBody(
            status = state.status,
            onRetry = holder::load,
            unavailableTitle = "核心未就绪",
            unavailableReason = "群聊列表需要核心连接（CoreRepository.contactGroupConversations → conversations()）。",
            errorCode = state.errorCode,
            errorMessage = state.errorMessage,
        ) {
            if (filtered.isEmpty()) {
                androidx.compose.foundation.layout.Box(Modifier.fillMaxSize()) {
                    com.wxlike.mobile.ui.v2.components.WxEmpty(
                        title = if (state.query.isBlank()) "暂无群聊" else "没有匹配的群聊",
                        desc = "conversations() 未返回 group 会话。",
                    )
                }
            } else {
                LazyColumn(Modifier.fillMaxSize()) {
                    item { ContactsSectionBand("群聊") }
                    items(filtered, key = { it.conv }) { group ->
                        ContactsListRow(
                            avatar = { WxAvatar(name = group.title, size = 48.dp, radius = 8.dp) },
                            name = group.title,
                            onClick = { nav.push(WxDestination.OpenChat(ConversationId(group.conv))) },
                            dividerInset = 76.dp,
                        )
                    }
                    item { ContactsCountFooter("${filtered.size}个群聊") }
                    item { Spacer(Modifier.height(12.dp)) }
                }
            }
        }
    }
}
