package com.wxlike.mobile.ui.v2.pages.discover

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
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.WxType

/**
 * 发现主页改版（视觉基准 01-discover-main.jpg）。
 *
 * 7 组顺序与文案由 [buildDiscoverGroups] 唯一提供：
 * ①朋友圈单独一组；②视频号/直播（直播右侧最近直播槽位，无 live 通道时诚实空态）；
 * ③扫一扫/听一听；④看一看/搜一搜；⑤附近的人；⑥游戏；⑦小程序。
 * 左列全部为 WxIcons 细线彩色描边图标（D9），右 chevron；旧「动态/短视频/推荐/搜索 + 4 组」已拆除。
 */

data class DiscoverMainUiState(
    val groups: List<DiscoverGroup> = buildDiscoverGroups(),
    /** 最近直播摘要/头像/红点是否有真实 live 通道；当前恒 false，不渲染虚构主播。 */
    val liveRecentAvailable: Boolean = false,
    /**
     * 主页统一四态模型（D7 第 4 条）。7 组菜单为本地纯逻辑同步数据（D12 简单读取不加 UseCase），
     * 默认 Ready；Loading/Empty/Failed/Unavailable 由 [DiscoverStateBody] 统一渲染，
     * 未来主页配置改为远端时 VM 可发射其余状态。
     */
    val hubState: DiscoverUiState = DiscoverUiState.Ready(itemCount = groups.size),
)

class DiscoverMainViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverMainUiState())
    val uiState: State<DiscoverMainUiState> = _uiState
}

@Composable
fun DiscoverMainPage(nav: WxNav) {
    val vm: DiscoverMainViewModel = viewModel()
    val state = vm.uiState.value
    val context = LocalContext.current

    Column(modifier = Modifier.fillMaxSize().background(WxColor.card)) {
        DiscoverMainTopBar(
            onSearch = { nav.openDiscover(WxDestination.DiscoverSearchHub) },
            onPlus = { discoverToast(context, "加号菜单未接入：暂无发布/快捷入口数据通道") },
        )
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .background(WxColor.page),
        ) {
            DiscoverStateBody(
                state = state.hubState,
                icon = WxIcons.Discover.Moments,
                title = "发现",
                modifier = Modifier.fillMaxSize(),
                readyContent = {
                    Column(
                        modifier = Modifier
                            .fillMaxSize()
                            .verticalScroll(rememberScrollState()),
                    ) {
                        state.groups.forEachIndexed { groupIndex, group ->
                            if (groupIndex > 0) Spacer(Modifier.height(8.dp))
                            DiscoverGroupCard(
                                group = group,
                                liveRecentAvailable = state.liveRecentAvailable,
                                onEntry = { key ->
                                    val dest = when (key) {
                                        DiscoverEntryKey.MOMENTS -> WxDestination.DiscoverMoments
                                        DiscoverEntryKey.CHANNELS -> WxDestination.DiscoverChannels
                                        DiscoverEntryKey.LIVE -> WxDestination.DiscoverLive
                                        DiscoverEntryKey.SCAN -> WxDestination.DiscoverScan
                                        DiscoverEntryKey.LISTEN -> WxDestination.DiscoverListen
                                        DiscoverEntryKey.LOOK -> WxDestination.DiscoverLook
                                        DiscoverEntryKey.SEARCH_HUB -> WxDestination.DiscoverSearchHub
                                        DiscoverEntryKey.NEARBY -> WxDestination.DiscoverNearby
                                        DiscoverEntryKey.GAME -> WxDestination.DiscoverGame
                                        DiscoverEntryKey.MINI -> WxDestination.DiscoverMini
                                    }
                                    nav.openDiscover(dest)
                                },
                            )
                        }
                        Spacer(Modifier.height(12.dp))
                    }
                },
            )
        }
        WxTabBar(active = com.wxlike.mobile.ui.v2.WxPage.DISCOVER, onSelect = { nav.switchTab(it) })
    }
}

@Composable
private fun DiscoverMainTopBar(onSearch: () -> Unit, onPlus: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .height(48.dp)
            .background(WxColor.card)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Spacer(Modifier.weight(1f))
        Text("发现", color = WxColor.ink, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.weight(1f))
        Box(
            modifier = Modifier.size(36.dp).clip(CircleShape).clickable(onClick = onSearch),
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.Nav.Search, contentDescription = "搜索", tint = WxColor.ink, modifier = Modifier.size(23.dp)) }
        Spacer(Modifier.width(6.dp))
        Box(
            modifier = Modifier.size(36.dp).clip(CircleShape).clickable(onClick = onPlus),
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.Nav.PlusCircle, contentDescription = "加号", tint = WxColor.ink, modifier = Modifier.size(24.dp)) }
    }
}

@Composable
private fun DiscoverGroupCard(
    group: DiscoverGroup,
    liveRecentAvailable: Boolean,
    onEntry: (DiscoverEntryKey) -> Unit,
) {
    Column(modifier = Modifier.fillMaxWidth().background(WxColor.card)) {
        group.entries.forEachIndexed { index, entry ->
            if (index > 0) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 58.dp)
                        .height(0.5.dp)
                        .background(WxColor.hair),
                )
            }
            DiscoverRow(
                entry = entry,
                liveRecentAvailable = liveRecentAvailable,
                onClick = { onEntry(entry.key) },
            )
        }
    }
}

@Composable
private fun DiscoverRow(
    entry: DiscoverEntry,
    liveRecentAvailable: Boolean,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(54.dp)
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        DiscoverMainIcon(entry.iconKey, modifier = Modifier.size(26.dp))
        Spacer(Modifier.width(14.dp))
        Text(
            entry.label,
            color = WxColor.ink,
            fontSize = 17.sp,
            modifier = Modifier.weight(1f),
            maxLines = 1,
        )
        if (entry.trailing == DiscoverTrailingKind.LIVE_RECENT) {
            LiveRecentTrailing(available = liveRecentAvailable)
            Spacer(Modifier.width(8.dp))
        }
        Icon(WxIcons.Nav.ChevronRight, contentDescription = null, tint = WxColor.chevron, modifier = Modifier.size(18.dp))
    }
}

/**
 * 直播行右侧槽位（目标稿：灰色标题摘要 + 最近直播头像 + 红点）。
 * 无 live 数据通道时只渲染诚实空槽：灰字「暂无最近直播」+ 灰色占位头像，不渲染红点/虚构主播。
 */
@Composable
private fun LiveRecentTrailing(available: Boolean) {
    if (available) {
        // 真实 live 通道接入后在此渲染：最近直播标题摘要 + 主播头像 + 红点。
        // 当前无 live/rtc FFI，[available] 恒 false，不会进入此分支。
        Text("最近直播", color = WxColor.ink2, style = WxType.bodySm, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.width(120.dp))
        Spacer(Modifier.width(8.dp))
        Box(modifier = Modifier.size(30.dp).clip(CircleShape).background(WxColor.field), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Tab.Me, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(18.dp))
        }
    } else {
        Text("暂无最近直播", color = WxColor.ink3, style = WxType.caption, maxLines = 1, modifier = Modifier.width(96.dp))
        Spacer(Modifier.width(8.dp))
        Box(modifier = Modifier.size(30.dp).clip(CircleShape).background(WxColor.field), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Tab.Me, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(18.dp))
        }
    }
}
