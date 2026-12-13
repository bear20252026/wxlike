package com.wxlike.mobile.ui.v2.pages.discover

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.WxType

data class DiscoverGameUiState(
    val selectedTab: Int = 1, // 默认「圈子」
    val state: DiscoverUiState = DiscoverUiState.Unavailable(DiscoverPageKey.GAME.missingLayer),
)

class DiscoverGameViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverGameUiState())
    val uiState: State<DiscoverGameUiState> = _uiState
    fun selectTab(i: Int) { _uiState.value = _uiState.value.copy(selectedTab = i) }
}

/**
 * 游戏（视觉基准 10-game.jpg）。
 * 返回；tab 朋友/圈子/找游戏 + 搜索/个人页；横滑游戏圈子（图标+名称+活动副文案+「更多圈子」）；
 * 信息流卡（头像/昵称/等级、正文、游戏媒体、赞/评论/分享）；底部更多游戏入口。
 * 无游戏中心接口 → 骨架 + Unavailable，不复制 Liora/止于终老/王者荣耀等任何内容。
 */
@Composable
fun DiscoverGamePage(nav: WxNav) {
    val vm: DiscoverGameViewModel = viewModel()
    val state = vm.uiState.value
    val context = LocalContext.current

    WxScreen(bg = WxColor.page) {
        GameTopBar(
            selected = state.selectedTab,
            onSelect = vm::selectTab,
            onBack = { nav.pop() },
            onSearch = { discoverToast(context, "游戏搜索未接入：无游戏中心接口") },
            onProfile = { discoverToast(context, "游戏个人页未接入") },
        )

        // 横滑游戏圈子骨架（无真实圈子，仅「更多圈子」结构入口 + 灰色占位）
        Row(
            modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).background(WxColor.card)
                .padding(horizontal = 16.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(18.dp),
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.clickable {
                discoverToast(context, "更多圈子未接入：无游戏圈子接口")
            }) {
                Box(Modifier.size(52.dp).clip(RoundedCornerShape(14.dp)).background(WxColor.field), contentAlignment = Alignment.Center) {
                    Icon(WxIcons.DiscoverMore.Grid, contentDescription = "更多圈子", tint = WxColor.ink3, modifier = Modifier.size(26.dp))
                }
                Spacer(Modifier.height(6.dp))
                Text("更多圈子", color = WxColor.ink2, fontSize = 11.sp)
            }
            repeat(3) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(Modifier.size(52.dp).clip(RoundedCornerShape(14.dp)).background(WxColor.field))
                    Spacer(Modifier.height(6.dp))
                    Text("圈子未接入", color = WxColor.ink3, fontSize = 11.sp)
                }
            }
        }

        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            when (state.state) {
                is DiscoverUiState.Loading -> DiscoverStateBody(state.state, WxIcons.Discover.Game, "游戏")
                is DiscoverUiState.Failed -> DiscoverStateBody(state.state, WxIcons.Discover.Game, "游戏")
                is DiscoverUiState.Empty -> DiscoverStateBody(state.state, WxIcons.Discover.Game, "游戏")
                is DiscoverUiState.Unavailable -> DiscoverStateBody(state.state, WxIcons.Discover.Game, "游戏")
                is DiscoverUiState.Ready -> Unit
            }
        }

        // 底部更多游戏入口
        Row(
            modifier = Modifier.fillMaxWidth().background(WxColor.card).padding(horizontal = 16.dp, vertical = 12.dp).clickable {
                discoverToast(context, "更多游戏未接入：无游戏中心目录")
            },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("更多游戏", color = WxColor.ink2, fontSize = 14.sp, modifier = Modifier.weight(1f))
            Icon(WxIcons.Nav.ChevronRight, contentDescription = null, tint = WxColor.chevron, modifier = Modifier.size(18.dp))
        }
    }
}

@Composable
private fun GameTopBar(
    selected: Int,
    onSelect: (Int) -> Unit,
    onBack: () -> Unit,
    onSearch: () -> Unit,
    onProfile: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth().statusBarsPadding().height(48.dp).background(WxColor.card).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(36.dp).clip(CircleShape).clickable(onClick = onBack), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Nav.Back, contentDescription = "返回", tint = WxColor.ink, modifier = Modifier.size(23.dp))
        }
        Spacer(Modifier.weight(1f))
        Row(horizontalArrangement = Arrangement.spacedBy(20.dp), verticalAlignment = Alignment.CenterVertically) {
            GAME_TABS.forEachIndexed { i, label ->
                val active = i == selected
                Column(modifier = Modifier.clickable { onSelect(i) }.padding(vertical = 6.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(label, color = if (active) WxColor.ink else WxColor.ink2, fontSize = 16.sp, fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal)
                    Spacer(Modifier.height(3.dp))
                    Box(Modifier.width(18.dp).height(2.dp).background(if (active) WxColor.green else WxColor.card))
                }
            }
        }
        Spacer(Modifier.weight(1f))
        Box(Modifier.size(36.dp).clip(CircleShape).clickable(onClick = onSearch), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Nav.Search, contentDescription = "搜索", tint = WxColor.ink, modifier = Modifier.size(22.dp))
        }
        Box(Modifier.size(36.dp).clip(CircleShape).clickable(onClick = onProfile), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Tab.Me, contentDescription = "个人页", tint = WxColor.ink, modifier = Modifier.size(22.dp))
        }
    }
}
