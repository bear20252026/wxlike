package com.wxlike.mobile.ui.v2.pages.contacts

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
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
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxTopBar
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

data class ContactsTagsUiState(
    val status: ContactsStatus = ContactsStatus.LOADING,
    val friends: List<ContactFriend> = emptyList(),
    val query: String = "",
)

class ContactsTagsStateHolder(
    private val repo: CoreRepository?,
    private val scope: CoroutineScope,
) : ContactsStateHolder<ContactsTagsUiState>(ContactsTagsUiState()) {

    fun load() {
        val repository = repo ?: run { update { copy(status = ContactsStatus.UNAVAILABLE) }; return }
        update { copy(status = ContactsStatus.LOADING) }
        scope.launch {
            runCatching { repository.contactFriends() }
                .onSuccess { update { copy(status = ContactsStatus.READY, friends = it) } }
                .onFailure { update { copy(status = ContactsStatus.FAILED) } }
        }
    }

    fun onQueryChange(q: String) = update { copy(query = q) }
}

/**
 * 通讯录标签（截图 05）。
 * 真实数据：friends() 自带的只读 tags 投影（FfiFriend.tags），由 [buildTagSummary] 计算未标签数与标签组；
 * 标签新建/编辑写接口缺失（无 tag.* FFI），底部按钮点击只说明缺失层，不伪造 q/36 等截图示例。
 */
@Composable
fun ContactsTagsScreen(nav: WxNav) {
    val repo = com.wxlike.mobile.ui.v2.LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(repo) { ContactsTagsStateHolder(repo, scope) }
    val state by holder.state.collectAsState()
    val toast = LocalWxToast.current
    LaunchedEffect(Unit) { holder.load() }

    val visibleFriends = remember(state.friends, state.query) {
        filterFriends(state.friends, state.query)
    }
    val summary = remember(visibleFriends) { buildTagSummary(visibleFriends) }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(title = "通讯录标签", onBack = { nav.pop() })
        ContactsSearchBar(value = state.query, onValueChange = holder::onQueryChange, hint = "搜索")

        ContactsStateBody(
            status = state.status,
            onRetry = holder::load,
            unavailableTitle = "核心未就绪",
            unavailableReason = "标签数据来自 friends() 只读投影，需要核心连接（CoreRepository.contactFriends）。",
        ) {
            LazyColumn(Modifier.fillMaxSize()) {
                if (visibleFriends.isEmpty()) {
                    item {
                        WxEmpty(
                            title = if (state.query.isBlank()) "暂无标签" else "没有匹配的标签",
                            desc = if (state.query.isBlank()) "核心连接后将读取好友 tags 投影；标签新建/编辑当前无写接口。" else "换个关键词试试。",
                        )
                    }
                } else {
                item {
                    Spacer(Modifier.height(8.dp))
                    UntaggedCard(
                        count = summary.untaggedCount,
                        names = summarizeNames(summary.untaggedNames, summary.untaggedCount),
                    )
                }
                summary.groups.forEach { group ->
                    item(key = "tag-${group.tag}") {
                        Spacer(Modifier.height(8.dp))
                        TagGroupCard(
                            tag = group.tag,
                            count = group.count,
                            names = summarizeNames(group.names, group.count),
                        )
                    }
                }
                }
                item {
                    Spacer(Modifier.height(12.dp))
                    Text(
                        text = TAG_WRITE_UNAVAILABLE_REASON,
                        style = WxType.caption,
                        color = WxColor.ink3,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
            }
        }

        ContactsBottomBar {
            Text(
                "新建",
                style = WxType.rowTitle,
                color = WxColor.link,
                modifier = Modifier.clickable { toast(TAG_WRITE_UNAVAILABLE_REASON) }.padding(8.dp),
            )
            Text(
                "编辑",
                style = WxType.rowTitle,
                color = WxColor.link,
                modifier = Modifier.clickable { toast(TAG_WRITE_UNAVAILABLE_REASON) }.padding(8.dp),
            )
        }
    }
}

@Composable
private fun UntaggedCard(count: Int, names: String) {
    ContactsWhiteCard {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("未设置标签的朋友", style = WxType.rowTitle)
                Text(" ($count)", style = WxType.rowSub, color = WxColor.ink2)
            }
            if (names.isNotBlank()) {
                Spacer(Modifier.height(6.dp))
                Text(names, style = WxType.rowSub, color = WxColor.ink2)
            }
        }
    }
}

@Composable
private fun TagGroupCard(tag: String, count: Int, names: String) {
    ContactsWhiteCard {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(tag, style = WxType.rowTitle)
                Text(" ($count)", style = WxType.rowSub, color = WxColor.ink2)
            }
            if (names.isNotBlank()) {
                Spacer(Modifier.height(6.dp))
                Text(names, style = WxType.rowSub, color = WxColor.ink2)
            }
        }
    }
}
