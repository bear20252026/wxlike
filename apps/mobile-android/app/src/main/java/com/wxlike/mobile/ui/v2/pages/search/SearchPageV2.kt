package com.wxlike.mobile.ui.v2.pages.search

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.navigation.ConversationId
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.navigation.toPageAndArg
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIconBtn
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen

/**
 * 搜索页（WxPage.SEARCH 路由）独立实现（D7：一页一文件 + [SearchViewModel] + [SearchUiState]）。
 *
 * 数据：聊天记录走 CoreRepository.searchMessages；会话/联系人由 VM 拉全量后本地过滤；
 * 最近搜索由 [RecentSearchStore] 真实持久化（去重/展开/清空）。
 * 四态：Loading / Empty（无最近搜索或无结果）/ Failed（可重试）/ Unavailable（公众号文章、语音 AI）。
 * 边界：本文件不 import uniffi.wxlike_ffi.*（D6）；图标仅用 WxIcons 公共入口（D9）；
 * 不散落权限/ActivityResult（D10），语音/AI 无能力时仅给具体缺失原因。
 */
@Composable
fun SearchPageV2(nav: WxNav) {
    val context = LocalContext.current
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val store = remember { RecentSearchStore(context) }
    val vm: SearchViewModel = viewModel(factory = SearchViewModel.Factory(store))
    LaunchedEffect(repo) { vm.repository = repo }

    val uiState by vm.uiState.collectAsState()
    val recent by vm.recent.collectAsState()
    var query by remember { mutableStateOf("") }
    var expanded by remember { mutableStateOf(false) }

    WxScreen(bg = WxColor.page) {
        SearchTopBar(
            query = query,
            onQueryChange = { query = it },
            onBack = { nav.pop() },
            onMic = { toast(VOICE_UNAVAILABLE_REASON) },
            onSubmit = { vm.submit(query) },
        )

        Box(Modifier.weight(1f).fillMaxWidth()) {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 12.dp, end = 12.dp, top = 10.dp, bottom = 88.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (query.isBlank()) {
                    item {
                        RecentSection(
                            recent = recent,
                            expanded = expanded,
                            onToggle = { expanded = !expanded },
                            onClear = {
                                vm.clearRecent()
                                toast("已清空搜索记录")
                            },
                            onPick = { q ->
                                query = q
                                vm.submit(q)
                            },
                        )
                    }
                    item { UnavailableArticleCard() }
                    item { PageSettingsRow(onClick = { toast(SETTINGS_UNAVAILABLE_REASON) }) }
                } else {
                    when (val s = uiState) {
                        SearchUiState.Idle -> item { SearchHintCard() }
                        SearchUiState.Loading -> item { SearchLoadingCard() }
                        is SearchUiState.Failed -> item {
                            SearchFailedCard(message = s.message, onRetry = { vm.retry() })
                        }
                        is SearchUiState.Ready -> {
                            val r = s.results
                            if (r.messages.isEmpty() && r.conversations.isEmpty() && r.friends.isEmpty()) {
                                item { SearchEmptyResultCard(query = s.query) }
                            }
                            if (r.messages.isNotEmpty()) item { ResultSectionTitle("聊天记录", r.messages.size) }
                            items(r.messages, key = { it.msgId }) { row ->
                                ResultRow(
                                    title = row.title,
                                    subtitle = row.subtitle,
                                    onClick = { openChat(nav, row.conv) },
                                )
                            }
                            if (r.conversations.isNotEmpty()) item { ResultSectionTitle("会话", r.conversations.size) }
                            items(r.conversations, key = { it.conv }) { row ->
                                ResultRow(
                                    title = row.title,
                                    subtitle = row.subtitle,
                                    onClick = { openChat(nav, row.conv) },
                                )
                            }
                            if (r.friends.isNotEmpty()) item { ResultSectionTitle("联系人", r.friends.size) }
                            items(r.friends, key = { it.friendId }) { row ->
                                ResultRow(
                                    title = row.title,
                                    subtitle = row.subtitle,
                                    onClick = {
                                        vm.openFriendConversation(
                                            friendId = row.friendId,
                                            onReady = { cid -> openChat(nav, cid) },
                                            onMissing = { toast("无法建立与该联系人的单聊会话") },
                                        )
                                    },
                                )
                            }
                            item { UnavailableArticleCard() }
                        }
                    }
                }
            }

            BottomAskCapsule(
                modifier = Modifier.align(Alignment.BottomCenter),
                onClick = { toast(VOICE_UNAVAILABLE_REASON) },
            )
        }
    }
}

/**
 * 搜索结果进入会话：走 D8 强类型 [WxDestination.OpenChat]（[ConversationId]），
 * 经 [toPageAndArg] 适配到既有 WxPage.CHAT + 单一 convId，不在页面里用裸 String? 混塞多种 id。
 */
private fun openChat(nav: WxNav, conversationId: String) {
    val (page, arg) = WxDestination.OpenChat(ConversationId(conversationId)).toPageAndArg()
    nav.push(page, arg)
}

/* ============================================================ 顶部搜索栏 */

@Composable
private fun SearchTopBar(
    query: String,
    onQueryChange: (String) -> Unit,
    onBack: () -> Unit,
    onMic: () -> Unit,
    onSubmit: () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .background(WxColor.card)
            .padding(horizontal = 8.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        WxIconBtn(
            icon = WxIcons.Nav.Back,
            contentDescription = "返回",
            tint = WxColor.ink,
            size = 24.dp,
            onClick = onBack,
        )
        Row(
            Modifier
                .weight(1f)
                .height(34.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(WxColor.page)
                .padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                WxIcons.Nav.Search,
                contentDescription = null,
                tint = WxColor.ink3,
                modifier = Modifier.size(17.dp),
            )
            Spacer(Modifier.width(6.dp))
            BasicTextField(
                value = query,
                onValueChange = onQueryChange,
                singleLine = true,
                textStyle = TextStyle(fontSize = 15.sp, color = WxColor.ink),
                cursorBrush = SolidColor(WxColor.green),
                modifier = Modifier.weight(1f),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { onSubmit() }),
                decorationBox = { inner ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (query.isEmpty()) {
                            Text(
                                "搜索本地或网络结果",
                                style = WxType.bodySm.copy(color = WxColor.placeholder),
                                maxLines = 1,
                            )
                        }
                        inner()
                    }
                },
            )
        }
        WxIconBtn(
            icon = WxIcons.Voice.Mic,
            contentDescription = "语音输入",
            tint = WxColor.ink,
            size = 22.dp,
            onClick = onMic,
        )
    }
}

/* ============================================================ 最近搜索 */

@Composable
private fun RecentSection(
    recent: List<String>,
    expanded: Boolean,
    onToggle: () -> Unit,
    onClear: () -> Unit,
    onPick: (String) -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text("最近在搜", style = WxType.body, color = WxColor.ink, modifier = Modifier.weight(1f))
            if (recent.size > RecentSearchHistory.COLLAPSED_COUNT) {
                Text(
                    if (expanded) "收起" else "展开",
                    style = WxType.bodySm.copy(color = WxColor.link),
                    modifier = Modifier
                        .clickable(onClick = onToggle)
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                )
            }
            if (recent.isNotEmpty()) {
                WxIconBtn(
                    icon = WxIcons.Nav.Close,
                    contentDescription = "清空搜索记录",
                    tint = WxColor.ink3,
                    size = 18.dp,
                    onClick = onClear,
                )
            }
        }

        if (recent.isEmpty()) {
            Box(
                Modifier
                    .fillMaxWidth()
                    .padding(vertical = 26.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text("暂无搜索记录", style = WxType.caption)
            }
        } else {
            val shown = RecentSearchHistory.visible(recent, expanded)
            Column(Modifier.fillMaxWidth().padding(top = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                shown.chunked(2).forEach { rowItems ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        rowItems.forEach { q -> RecentChip(q, Modifier.weight(1f), onPick) }
                        if (rowItems.size == 1) Spacer(Modifier.weight(1f))
                    }
                }
            }
        }
    }
}

@Composable
private fun RecentChip(query: String, modifier: Modifier = Modifier, onPick: (String) -> Unit) {
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.card)
            .clickable { onPick(query) }
            .padding(horizontal = 10.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            WxIcons.Common.HistoryClock,
            contentDescription = null,
            tint = WxColor.ink3,
            modifier = Modifier.size(15.dp),
        )
        Spacer(Modifier.width(7.dp))
        Text(query, style = WxType.bodySm, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/* ============================================================ 结果行 / 四态 */

@Composable
private fun ResultSectionTitle(title: String, count: Int) {
    Text(
        "$title ($count)",
        style = WxType.bodySm,
        color = WxColor.ink2,
        modifier = Modifier.padding(top = 4.dp),
    )
}

@Composable
private fun ResultRow(title: String, subtitle: String, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(WxColor.card)
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = WxType.body, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (subtitle.isNotBlank()) {
                Text(
                    subtitle,
                    style = WxType.caption,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 2.dp),
                )
            }
        }
        Icon(
            WxIcons.Common.ChevronRight,
            contentDescription = null,
            tint = WxColor.ink3,
            modifier = Modifier.size(18.dp),
        )
    }
}

@Composable
private fun SearchLoadingCard() {
    Box(Modifier.fillMaxWidth().padding(vertical = 40.dp), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(modifier = Modifier.size(28.dp), strokeWidth = 2.5.dp, color = WxColor.green)
    }
}

@Composable
private fun SearchHintCard() {
    Box(Modifier.fillMaxWidth().padding(vertical = 28.dp), contentAlignment = Alignment.Center) {
        Text("输入关键字搜索聊天记录、会话与联系人", style = WxType.caption)
    }
}

@Composable
private fun SearchEmptyResultCard(query: String) {
    Column(
        Modifier.fillMaxWidth().padding(vertical = 30.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("未找到与“$query”相关的结果", style = WxType.bodySm, color = WxColor.ink2)
        Spacer(Modifier.height(6.dp))
        Text("聊天记录由服务端检索，会话/联系人在本机过滤。", style = WxType.caption)
    }
}

@Composable
private fun SearchFailedCard(message: String, onRetry: () -> Unit) {
    Column(
        Modifier.fillMaxWidth().padding(vertical = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("搜索失败", style = WxType.body, color = WxColor.red)
        Spacer(Modifier.height(6.dp))
        Text(message, style = WxType.caption, color = WxColor.ink2)
        Spacer(Modifier.height(12.dp))
        Text(
            "重试",
            style = WxType.bodySm.copy(color = WxColor.link),
            modifier = Modifier
                .clip(RoundedCornerShape(14.dp))
                .clickable(onClick = onRetry)
                .padding(horizontal = 18.dp, vertical = 7.dp),
        )
    }
}

/* ============================================================ 不可用说明 / 设置 / 底部胶囊 */

@Composable
private fun UnavailableArticleCard() {
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(WxColor.card)
            .padding(12.dp),
    ) {
        Text("公众号 / 文章搜索", style = WxType.body, color = WxColor.ink)
        Spacer(Modifier.height(4.dp))
        Text(
            "当前版本未接入公众号与文章搜索（服务端无 article/official 通道），不展示伪造结果。",
            style = WxType.caption,
        )
    }
}

@Composable
private fun PageSettingsRow(onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(WxColor.card)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("页面设置", style = WxType.body, modifier = Modifier.weight(1f))
        Icon(
            WxIcons.Common.ChevronRight,
            contentDescription = null,
            tint = WxColor.ink3,
            modifier = Modifier.size(18.dp),
        )
    }
}

@Composable
private fun BottomAskCapsule(modifier: Modifier = Modifier, onClick: () -> Unit) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 28.dp, vertical = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .height(44.dp)
                .clip(RoundedCornerShape(22.dp))
                .background(WxColor.card)
                .clickable(onClick = onClick),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Icon(WxIcons.Voice.Mic, contentDescription = null, tint = WxColor.ink2, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text("按住说话 问AI", style = WxType.body, color = WxColor.ink)
        }
        Spacer(Modifier.height(4.dp))
        Text("可提问 找人 或发消息", style = WxType.caption)
    }
}

/** 语音转写 / AI 回答链路未接时的具体缺失原因（D10：无能力返回 Unavailable，不做假录音/假回答）。 */
private const val VOICE_UNAVAILABLE_REASON =
    "语音输入与 AI 回答尚未接入：需服务端 voice kind + FFI 转写/AI 链路；当前不做假录音或假回答，可先用文字搜索。"

/** 搜索页设置无独立页面时的诚实说明（不能点了无反应）。 */
private const val SETTINGS_UNAVAILABLE_REASON =
    "搜索页设置尚未接入：暂无独立设置页；最近搜索仅保存在本机 SharedPreferences。"
