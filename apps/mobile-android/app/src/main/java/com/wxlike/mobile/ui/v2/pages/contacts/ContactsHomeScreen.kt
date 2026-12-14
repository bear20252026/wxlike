package com.wxlike.mobile.ui.v2.pages.contacts

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.model.ContactFriend
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.components.WxSheet
import com.wxlike.mobile.ui.v2.navigation.ContactId
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.navigation.toTabDestinationOrNull
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** 通讯录主页 UiState（D7：一页一 UiState）。 */
data class ContactsHomeUiState(
    val status: ContactsStatus = ContactsStatus.LOADING,
    val friends: List<ContactFriend> = emptyList(),
    val query: String = "",
    val searchVisible: Boolean = false,
    val addSheetVisible: Boolean = false,
    val addUid: String = "",
    val addMessage: String = "",
    val addResult: String? = null,
    val errorCode: String? = null,
    val errorMessage: String? = null,
)

/** 通讯录主页 StateHolder（D7：列表 + 搜索 + 索引在同一 holder）。 */
class ContactsHomeStateHolder(
    private val repo: CoreRepository?,
    private val scope: CoroutineScope,
) : ContactsStateHolder<ContactsHomeUiState>(ContactsHomeUiState()) {

    fun load() {
        val repository = repo
        if (repository == null) {
            update { copy(status = ContactsStatus.UNAVAILABLE) }
            return
        }
        update { copy(status = ContactsStatus.LOADING, errorCode = null, errorMessage = null) }
        scope.launch {
            runCatching { repository.contactFriends() }
                .onSuccess { friends ->
                    update { copy(status = ContactsStatus.READY, friends = friends) }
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
    fun showAddSheet(show: Boolean) = update { copy(addSheetVisible = show, addResult = null) }
    fun onAddUidChange(v: String) = update { copy(addUid = v) }
    fun onAddMessageChange(v: String) = update { copy(addMessage = v) }

    fun sendAddRequest() {
        val repository = repo ?: return
        val uid = current.addUid.trim()
        if (uid.isBlank()) {
            update { copy(addResult = "请输入对方 user_id") }
            return
        }
        scope.launch {
            runCatching {
                repository.createFriendRequest(uid, current.addMessage.trim())
                Unit
            }
                .onSuccess { update { copy(addResult = "申请已发送") } }
                .onFailure { update { copy(addResult = "发送失败：${it.message ?: "核心错误"}") } }
        }
    }
}

private sealed interface HomeRow {
    data object Menu : HomeRow
    data class Band(val text: String) : HomeRow
    data object Enterprise : HomeRow
    data class Friend(val f: ContactFriend) : HomeRow
}

private fun buildHomeRows(friends: List<ContactFriend>, query: String): List<HomeRow> {
    val q = query.trim()
    if (q.isNotEmpty()) {
        return filterFriends(friends, q).map { HomeRow.Friend(it) }
    }
    val rows = mutableListOf<HomeRow>()
    rows.add(HomeRow.Menu)
    rows.add(HomeRow.Band("我的企业及企业联系人"))
    rows.add(HomeRow.Enterprise)
    val starred = friends.filter { it.starred }
    if (starred.isNotEmpty()) {
        rows.add(HomeRow.Band("星标朋友"))
        starred.forEach { rows.add(HomeRow.Friend(it)) }
    }
    groupByInitial(friends) { it.displayName }.forEach { group ->
        rows.add(HomeRow.Band(group.initial))
        group.items.forEach { rows.add(HomeRow.Friend(it)) }
    }
    return rows
}

/** 通讯录主页（截图 01）：功能入口重画图标 + 真实好友 A-Z 分组 + 右侧索引 + 底部 Tab。 */
@Composable
fun ContactsHomeScreen(nav: WxNav) {
    val repo = com.wxlike.mobile.ui.v2.LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(repo) { ContactsHomeStateHolder(repo, scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    val listState = rememberLazyListState()
    val rows = remember(state.friends, state.query) { buildHomeRows(state.friends, state.query) }
    val indexLetters = remember(state.friends, state.query) {
        if (state.query.isBlank()) groupByInitial(state.friends) { it.displayName }.map { it.initial } else emptyList()
    }
    val letterIndex = remember(rows) {
        rows.mapIndexedNotNull { i, row ->
            if (row is HomeRow.Band && row.text.length == 1 && row.text[0] in 'A'..'Z') row.text to i else null
        }.toMap()
    }
    val hasFriend = rows.any { it is HomeRow.Friend }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(
            title = "通讯录",
            onBack = null,
            actions = {
                WxButtons.WxNavIconButton(onClick = { holder.toggleSearch() }, icon = WxIcons.Nav.Search)
                WxButtons.WxNavIconButton(onClick = { holder.showAddSheet(true) }, icon = WxIcons.Nav.Plus)
            },
        )
        if (state.searchVisible) {
            ContactsSearchBar(value = state.query, onValueChange = holder::onQueryChange, hint = "搜索")
        }
        Box(Modifier.weight(1f)) {
            ContactsStateBody(
                status = state.status,
                onRetry = holder::load,
                unavailableTitle = "核心未就绪",
                unavailableReason = "通讯录数据需要核心连接（CoreRepository），当前仓库为空，无法加载好友。",
                errorCode = state.errorCode,
                errorMessage = state.errorMessage,
            ) {
                LazyColumn(state = listState, modifier = Modifier.fillMaxSize()) {
                    itemsIndexed(rows) { _, row ->
                        when (row) {
                            HomeRow.Menu -> ContactsFunctionMenu(nav)
                            HomeRow.Enterprise -> ContactsEnterpriseRow(nav)
                            is HomeRow.Band -> ContactsSectionBand(row.text)
                            is HomeRow.Friend -> ContactsFriendRow(row.f, nav)
                        }
                    }
                    if (!hasFriend) {
                        item {
                            WxEmpty(
                                title = if (state.query.isBlank()) "暂无联系人" else "没有匹配的联系人",
                                desc = if (state.query.isBlank()) "核心连接就绪后在此显示好友；也可点右上角 + 发起好友申请。" else "换个关键词试试。",
                            )
                        }
                    }
                    item { Spacer(Modifier.height(12.dp)) }
                }
            }
            if (indexLetters.isNotEmpty()) {
                ContactsAlphabetIndex(
                    letters = indexLetters,
                    onSelect = { letter ->
                        letterIndex[letter]?.let { idx ->
                            scope.launch { listState.scrollToItem(idx) }
                        }
                    },
                    modifier = Modifier.align(Alignment.CenterEnd),
                )
            }
        }
        WxTabBar(active = WxPage.CONTACTS, onSelect = { page -> page.toTabDestinationOrNull()?.let { nav.push(it) } })
    }

    WxSheet(visible = state.addSheetVisible, onDismiss = { holder.showAddSheet(false) }) {
        Column(Modifier.fillMaxWidth().padding(16.dp)) {
            Text("添加朋友", style = WxType.navTitle)
            Spacer(Modifier.height(12.dp))
            OutlinedTextField(
                value = state.addUid,
                onValueChange = holder::onAddUidChange,
                label = { Text("对方 user_id") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(8.dp))
            OutlinedTextField(
                value = state.addMessage,
                onValueChange = holder::onAddMessageChange,
                label = { Text("验证消息（可选）") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(12.dp))
            WxButtons.WxGreenButton(
                text = "发送申请",
                onClick = holder::sendAddRequest,
                modifier = Modifier.fillMaxWidth(),
            )
            if (state.addResult != null) {
                Spacer(Modifier.height(8.dp))
                Text(state.addResult!!, style = WxType.rowSub, color = WxColor.ink2)
            }
        }
    }
}

/** 主页第一张白卡：6 个功能入口（图标为实心重画）。 */
@Composable
private fun ContactsFunctionMenu(nav: WxNav) {
    Column(Modifier.fillMaxWidth().background(WxColor.card)) {
        ContactsFunctionRow(WxIcons.Contacts.NewFriend, WxColor.orange, "新的朋友") {
            nav.push(WxDestination.NewFriends)
        }
        ContactsFunctionRow(WxIcons.Contacts.ChatOnlyFriend, WxColor.orange, "仅聊天的朋友") {
            nav.push(WxDestination.OnlyChat)
        }
        ContactsFunctionRow(WxIcons.Contacts.GroupChat, WxColor.switchOn, "群聊") {
            nav.push(WxDestination.GroupChats)
        }
        ContactsFunctionRow(WxIcons.Contacts.Tag, WxColor.blue, "标签") {
            nav.push(WxDestination.ContactsTags)
        }
        ContactsFunctionRow(WxIcons.Contacts.Subscription, WxColor.blue, "公众号") {
            nav.push(WxDestination.OfficialAccounts)
        }
        ContactsFunctionRow(WxIcons.Contacts.ServiceNotify, WxColor.blueNotify, "服务号", showDivider = false) {
            nav.push(WxDestination.ServiceAccounts)
        }
    }
}

/** 「我的企业及企业联系人」分组下的企业联系人入口。 */
@Composable
private fun ContactsEnterpriseRow(nav: WxNav) {
    ContactsFunctionRow(
        icon = WxIcons.Contacts.Enterprise,
        bg = WxColor.blue,
        label = "企业联系人",
        onClick = { nav.push(WxDestination.EnterpriseContacts) },
        showDivider = false,
    )
}

@Composable
private fun ContactsFriendRow(friend: ContactFriend, nav: WxNav) {
    ContactsListRow(
        avatar = { WxAvatar(name = friend.displayName, size = 40.dp) },
        name = friend.displayName,
        sub = friend.signature.ifBlank { null },
        onClick = { nav.push(WxDestination.FriendProfile(ContactId(friend.friendId))) },
        dividerInset = 68.dp,
    )
}
