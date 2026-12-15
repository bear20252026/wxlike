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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxIcons

data class DiscoverChannelsUiState(
    val selectedTab: Int = 2, // 默认「推荐」
    val feedState: DiscoverUiState = DiscoverUiState.Unavailable(DiscoverPageKey.CHANNELS.missingLayer),
)

class DiscoverChannelsViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverChannelsUiState())
    val uiState: State<DiscoverChannelsUiState> = _uiState
    fun selectTab(index: Int) { _uiState.value = _uiState.value.copy(selectedTab = index) }
}

private val CHANNEL_TABS = listOf("关注", "朋友", "推荐")

/**
 * 视频号（视觉基准 03-channels.jpg）。
 * 沉浸黑底全屏；顶部返回 + 小窗 + 关注/朋友/推荐下划线 tab + 搜索 + 个人页；
 * 右侧评论/分享、底部账号与点赞/转发/收藏/评论数。
 * 无 channels/feed/播放管线 → 中央明确 Unavailable；不造假视频与 3.9万 等计数。
 */
@Composable
fun DiscoverChannelsPage(nav: WxNav) {
    val vm: DiscoverChannelsViewModel = viewModel()
    val state = vm.uiState.value

    Column(modifier = Modifier.fillMaxSize().background(WxColor.ink)) {
        ChannelsTopBar(
            selectedTab = state.selectedTab,
            onSelectTab = vm::selectTab,
            onBack = { nav.pop() },
            onSearch = { /* 视频号搜索无通道：保持阻塞，不做假结果 */ },
            onProfile = { /* 个人页无视频号账号通道 */ },
        )
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            DiscoverStateBody(
                state = state.feedState,
                icon = WxIcons.Discover.ShortVideo,
                title = "视频号",
                dark = true,
            )
        }
        ChannelsBottomBar()
    }
}

@Composable
private fun ChannelsTopBar(
    selectedTab: Int,
    onSelectTab: (Int) -> Unit,
    onBack: () -> Unit,
    onSearch: () -> Unit,
    onProfile: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .height(48.dp)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(WxIcons.Nav.Back, "返回", onBack, tint = WxColor.white)
        IconButton(WxIcons.DiscoverMore.Pip, "小窗", onBack, tint = WxColor.white)
        Spacer(Modifier.weight(1f))
        Row(horizontalArrangement = Arrangement.spacedBy(22.dp), verticalAlignment = Alignment.CenterVertically) {
            CHANNEL_TABS.forEachIndexed { i, label ->
                val selected = i == selectedTab
                Column(
                    modifier = Modifier.clickable { onSelectTab(i) }.padding(vertical = 6.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        label,
                        color = if (selected) WxColor.white else WxColor.ink3,
                        fontSize = 16.sp,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                    )
                    Spacer(Modifier.height(3.dp))
                    Box(
                        modifier = Modifier
                            .width(18.dp)
                            .height(2.dp)
                            .background(if (selected) WxColor.white else Color.Transparent),
                    )
                }
            }
        }
        Spacer(Modifier.weight(1f))
        IconButton(WxIcons.Nav.Search, "搜索", onSearch, tint = WxColor.white)
        IconButton(WxIcons.Tab.Me, "个人页", onProfile, tint = WxColor.white)
    }
}

@Composable
private fun ChannelsBottomBar() {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.ink)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier.size(34.dp).clip(CircleShape).background(WxColor.ink4),
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.Tab.Me, contentDescription = null, tint = WxColor.white, modifier = Modifier.size(20.dp)) }
        Spacer(Modifier.width(10.dp))
        Text("视频号未接入", color = WxColor.ink3, fontSize = 13.sp, modifier = Modifier.weight(1f))
        // 操作位保留图标骨架，但无真实计数、禁用点击（不伪造 3.9万/1.1万/2.3万/1285）。
        val actions = listOf(
            WxIcons.DiscoverMore.ThumbUp to "点赞",
            WxIcons.DiscoverMore.Share to "转发",
            WxIcons.Favorites.Heart to "收藏",
            WxIcons.Moments.Comment to "评论",
        )
        actions.forEach { (icon, desc) ->
            Icon(icon, contentDescription = desc, tint = WxColor.ink3, modifier = Modifier.size(24.dp))
            Spacer(Modifier.width(18.dp))
        }
    }
}

@Composable
private fun IconButton(icon: androidx.compose.ui.graphics.vector.ImageVector, desc: String, onClick: () -> Unit, tint: Color) {
    Box(
        modifier = Modifier.size(36.dp).clip(CircleShape).clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { Icon(icon, contentDescription = desc, tint = tint, modifier = Modifier.size(23.dp)) }
}
