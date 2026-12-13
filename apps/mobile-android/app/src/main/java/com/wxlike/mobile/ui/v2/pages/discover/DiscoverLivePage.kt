package com.wxlike.mobile.ui.v2.pages.discover

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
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

data class DiscoverLiveUiState(
    val selectedCategory: Int = 0,
    val liveState: DiscoverUiState = DiscoverUiState.Unavailable(DiscoverPageKey.LIVE.missingLayer),
)

class DiscoverLiveViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverLiveUiState())
    val uiState: State<DiscoverLiveUiState> = _uiState
    fun selectCategory(index: Int) { _uiState.value = _uiState.value.copy(selectedCategory = index) }
}

/**
 * 直播（视觉基准 04-live.jpg）。
 * 黑底；顶部返回 +「直播」+ 搜索 + 个人页；横向分类 推荐/购物/助眠/看剧/颜值/资讯/同城；
 * 双列直播卡（封面 + 主播头像/昵称 + 观看数）。
 * 无 live/rtc 通道 → 分类可本地切换，但列表明确 Unavailable；不复制韦东奕/雷老等任何主播。
 */
@Composable
fun DiscoverLivePage(nav: WxNav) {
    val vm: DiscoverLiveViewModel = viewModel()
    val state = vm.uiState.value

    Column(modifier = Modifier.fillMaxSize().background(WxColor.ink)) {
        LiveTopBar(onBack = { nav.pop() })
        LiveCategoryRow(
            categories = LIVE_CATEGORIES,
            selected = state.selectedCategory,
            onSelect = vm::selectCategory,
        )
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            DiscoverStateBody(
                state = state.liveState,
                icon = WxIcons.Discover.Live,
                title = "直播",
                dark = true,
            )
        }
    }
}

@Composable
private fun LiveTopBar(onBack: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .height(48.dp)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier.size(36.dp).clip(CircleShape).clickable(onClick = onBack),
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.Nav.Back, contentDescription = "返回", tint = WxColor.white, modifier = Modifier.size(23.dp)) }
        Spacer(Modifier.weight(1f))
        Text("直播", color = WxColor.white, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.weight(1f))
        Box(modifier = Modifier.size(36.dp), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Nav.Search, contentDescription = "搜索", tint = WxColor.white, modifier = Modifier.size(23.dp))
        }
        Box(modifier = Modifier.size(36.dp), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Tab.Me, contentDescription = "个人页", tint = WxColor.white, modifier = Modifier.size(23.dp))
        }
    }
}

@Composable
private fun LiveCategoryRow(categories: List<String>, selected: Int, onSelect: (Int) -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 14.dp, vertical = 8.dp),
        horizontalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(22.dp),
    ) {
        categories.forEachIndexed { i, label ->
            val active = i == selected
            Text(
                label,
                color = if (active) WxColor.white else WxColor.ink3,
                fontSize = 15.sp,
                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
                modifier = Modifier.clickable { onSelect(i) }.padding(vertical = 4.dp),
            )
        }
    }
}
