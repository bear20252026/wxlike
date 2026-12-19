package com.wxlike.mobile.ui.v2.feature.favorites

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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.data.favorites.FavoriteItem
import com.wxlike.mobile.ui.v2.LocalFavoritesGateway
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTopBar

/**
 * “发送收藏”页（Phase 1，D7：一页一文件 + [FavoritesSendViewModel] + [FavoritesUiState]）。
 *
 * 视觉按原图：返回 + “发送收藏” + 搜索；tab（最近使用/文件/链接/语音/小程序）下拉；
 * 白卡列表（标题、来源/发送者、日期、右侧缩略图）；底部发送栏。
 * 四态：加载 / 成功（含空列表）/ 失败（可重试）/ 无数据（空分类或无搜索结果）。
 *
 * 边界：不 import uniffi.wxlike_ffi.*（D6）；图标只走 [WxIcons]（D9）；
 * 数据走 [FavoritesGateway]（D10）。Phase 1 发送器为 null，发送动作明确阻塞、不伪造成功。
 */
@Composable
fun FavoritesSendScreen(nav: WxNav, conversationId: String = "") {
    val toast = LocalWxToast.current
    // 收藏网关由 AppContainer 生产装配（共享 IO 调度器 + 统一 401 续期），经 WxApp
    // CompositionLocal 注入；Composable 内不再直接 new HTTP 网关或读取服务端配置。
    val gateway = LocalFavoritesGateway.current
    val vm: FavoritesSendViewModel = viewModel(
        factory = object : ViewModelProvider.Factory {
            @Suppress("UNCHECKED_CAST")
            override fun <T : ViewModel> create(modelClass: Class<T>): T =
                FavoritesSendViewModel(gateway, sender = null, conversationId = conversationId) as T
        },
    )
    val state by vm.uiState.collectAsState()
    val notice by vm.sendNotice.collectAsState()
    LaunchedEffect(notice) {
        if (!notice.isNullOrBlank()) {
            toast(notice!!)
            vm.consumeSendNotice()
        }
    }

    WxScreen(bg = WxColor.page) {
        WxTopBar(title = "发送收藏", onBack = { nav.pop() })
        FavoritesSearchBar(
            query = (state as? FavoritesUiState.Ready)?.query.orEmpty(),
            onQueryChange = vm::onQueryChange,
            onSubmit = vm::submitSearch,
        )
        TabDropdownRow(
            tab = (state as? FavoritesUiState.Ready)?.tab ?: FavoriteTab.RECENT,
            onSelect = vm::switchTab,
        )

        Box(Modifier.weight(1f).fillMaxWidth()) {
            when (val s = state) {
                is FavoritesUiState.Loading -> LoadingState()
                is FavoritesUiState.Failed -> FailedState(s.message, onRetry = vm::load)
                is FavoritesUiState.Ready -> {
                    if (s.items.isEmpty()) {
                        EmptyState(tab = s.tab, query = s.query)
                    } else {
                        FavoritesList(
                            items = s.items,
                            selectedId = s.selectedId,
                            onSelect = vm::select,
                        )
                    }
                }
            }
        }

        SendBar(
            enabled = (state as? FavoritesUiState.Ready)?.selectedId != null,
            onSend = vm::sendSelected,
        )
    }
}

@Composable
private fun FavoritesSearchBar(query: String, onQueryChange: (String) -> Unit, onSubmit: () -> Unit) {
    Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)) {
        TextField(
            value = query,
            onValueChange = onQueryChange,
            singleLine = true,
            placeholder = { Text("搜索收藏", style = WxType.caption) },
            leadingIcon = { Icon(WxIcons.Nav.Search, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(18.dp)) },
            modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(WxColor.field),
            colors = TextFieldDefaults.colors(
                focusedContainerColor = WxColor.field,
                unfocusedContainerColor = WxColor.field,
                focusedIndicatorColor = Color.Transparent,
                unfocusedIndicatorColor = Color.Transparent,
            ),
            keyboardActions = androidx.compose.foundation.text.KeyboardActions(onSearch = { onSubmit() }),
        )
    }
}

@Composable
private fun TabDropdownRow(tab: FavoriteTab, onSelect: (FavoriteTab) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp)) {
        Row(
            Modifier.clip(RoundedCornerShape(6.dp)).clickable { open = true }.padding(vertical = 6.dp, horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(tab.label, style = WxType.rowTitleSm.copy(fontWeight = FontWeight.Medium))
            Spacer(Modifier.width(4.dp))
            Icon(WxIcons.Nav.ChevronDown, contentDescription = "切换分类", tint = WxColor.ink2, modifier = Modifier.size(16.dp))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            FavoriteTab.entries.forEach { t ->
                DropdownMenuItem(
                    text = { Text(t.label, style = WxType.body) },
                    onClick = { open = false; onSelect(t) },
                    leadingIcon = { Icon(tabIcon(t), contentDescription = null, tint = WxColor.ink2, modifier = Modifier.size(18.dp)) },
                )
            }
        }
    }
}

private fun tabIcon(tab: FavoriteTab) = when (tab) {
    FavoriteTab.RECENT -> WxIcons.Common.HistoryClock
    FavoriteTab.FILE -> WxIcons.Favorites.File
    FavoriteTab.LINK -> WxIcons.Media.Link
    FavoriteTab.VOICE -> WxIcons.Voice.Mic
    FavoriteTab.MINI -> WxIcons.Discover.MiniProgram
}

@Composable
private fun FavoritesList(items: List<FavoriteItem>, selectedId: String?, onSelect: (String) -> Unit) {
    LazyColumn(
        Modifier.fillMaxSize().padding(horizontal = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 12.dp),
    ) {
        items(items, key = { it.id }) { item ->
            FavoriteCard(
                item = item,
                selected = item.id == selectedId,
                onClick = { onSelect(item.id) },
            )
        }
    }
}

@Composable
private fun FavoriteCard(item: FavoriteItem, selected: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp))
            .background(WxColor.white)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(item.title, style = WxType.rowTitleSm.copy(fontWeight = FontWeight.Medium), maxLines = 2, overflow = TextOverflow.Ellipsis)
            Spacer(Modifier.height(6.dp))
            val source = listOf(item.sender.ifBlank { item.source }, FavoritesLogic.formatDate(item.dateMs))
                .filter { it.isNotBlank() }.joinToString(" · ")
            Text(source.ifBlank { item.kind }, style = WxType.caption, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Spacer(Modifier.width(12.dp))
        // 右侧缩略图：无网络图片通道，用类型图标占位（不伪造缩略图）。
        Box(
            Modifier.size(48.dp).clip(RoundedCornerShape(6.dp)).background(WxColor.placeholder),
            contentAlignment = Alignment.Center,
        ) {
            Icon(thumbIcon(item.kind), contentDescription = null, tint = Color.White, modifier = Modifier.size(22.dp))
        }
        Spacer(Modifier.width(8.dp))
        Icon(
            if (selected) WxIcons.Media.CheckCircle else WxIcons.Common.Check,
            contentDescription = if (selected) "已选择" else "未选择",
            tint = if (selected) WxColor.green else WxColor.ink4,
            modifier = Modifier.size(22.dp),
        )
    }
}

private fun thumbIcon(kind: String) = when {
    kind.contains("voice", true) || kind.contains("audio", true) -> WxIcons.Voice.Mic
    kind.contains("link", true) || kind.contains("url", true) -> WxIcons.Media.Link
    kind.contains("mini", true) -> WxIcons.Discover.MiniProgram
    kind.contains("file", true) || kind.contains("doc", true) -> WxIcons.Favorites.File
    else -> WxIcons.Media.Image
}

@Composable
private fun SendBar(enabled: Boolean, onSend: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().background(WxColor.white).padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("已选 1 项", style = WxType.caption, modifier = Modifier.weight(1f))
        Box(
            Modifier.height(40.dp).width(120.dp).clip(RoundedCornerShape(8.dp))
                .background(if (enabled) WxColor.green else WxColor.green.copy(alpha = 0.4f))
                .clickable(enabled = enabled, onClick = onSend),
            contentAlignment = Alignment.Center,
        ) { Text("发送", color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium) }
    }
}

@Composable
private fun LoadingState() {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        CircularProgressIndicator(modifier = Modifier.size(28.dp), color = WxColor.green)
    }
}

@Composable
private fun FailedState(message: String, onRetry: () -> Unit) {
    Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Text("加载失败", style = WxType.rowTitle, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(8.dp))
        Text(message, style = WxType.caption, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        Spacer(Modifier.height(16.dp))
        Box(
            Modifier.clip(RoundedCornerShape(8.dp)).background(WxColor.green).clickable(onClick = onRetry)
                .padding(horizontal = 24.dp, vertical = 10.dp),
        ) { Text("重试", color = Color.White, fontSize = 14.sp) }
    }
}

@Composable
private fun EmptyState(tab: FavoriteTab, query: String) {
    val title = when {
        query.isNotBlank() -> "没有找到相关收藏"
        tab != FavoriteTab.RECENT -> "「${tab.label}」分类暂无收藏"
        else -> "暂无收藏"
    }
    Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Icon(WxIcons.Favorites.Star, contentDescription = null, tint = WxColor.ink4, modifier = Modifier.size(44.dp))
        Spacer(Modifier.height(12.dp))
        Text(title, style = WxType.rowTitleSm)
        Spacer(Modifier.height(6.dp))
        Text("收藏内容由服务端 favorite.list 提供；若刚收藏请下拉或重试。", style = WxType.caption, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
    }
}
