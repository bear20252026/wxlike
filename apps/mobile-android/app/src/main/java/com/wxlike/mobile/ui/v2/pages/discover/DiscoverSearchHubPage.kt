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
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.WxType

data class DiscoverSearchHubUiState(
    val state: DiscoverUiState = DiscoverUiState.Unavailable(DiscoverPageKey.SEARCH_HUB.missingLayer),
)

class DiscoverSearchHubViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverSearchHubUiState())
    val uiState: State<DiscoverSearchHubUiState> = _uiState
}

/**
 * 搜一搜（视觉基准 08-search-hub.jpg）。
 * 返回 + 更多；居中红色「搜一搜」标识；白色搜索框 + 相机；绿色「问一问」+ 加号/个人页；
 * 灰底热问卡列表；底部「前往问一问 >」。无搜索/热榜接口 → 空态，不伪造 707 讨论/1.3万赞。
 */
@Composable
fun DiscoverSearchHubPage(nav: WxNav) {
    val vm: DiscoverSearchHubViewModel = viewModel()
    val state = vm.uiState.value.state
    val context = LocalContext.current

    Column(modifier = Modifier.fillMaxSize().background(WxColor.page)) {
        // 顶部：返回 + 更多（无标题）
        Row(
            modifier = Modifier.fillMaxWidth().statusBarsPadding().height(48.dp).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(36.dp).clip(CircleShape).clickable { nav.pop() }, contentAlignment = Alignment.Center) {
                Icon(WxIcons.Nav.Back, contentDescription = "返回", tint = WxColor.ink, modifier = Modifier.size(23.dp))
            }
            Spacer(Modifier.weight(1f))
            Box(Modifier.size(36.dp).clip(CircleShape).clickable {
                discoverToast(context, "更多菜单未接入")
            }, contentAlignment = Alignment.Center) {
                Icon(WxIcons.Nav.More, contentDescription = "更多", tint = WxColor.ink, modifier = Modifier.size(22.dp))
            }
        }

        Column(modifier = Modifier.weight(1f).verticalScroll(rememberScrollState())) {
            // 居中红色标识 + 标题
            Column(modifier = Modifier.fillMaxWidth().padding(top = 28.dp, bottom = 20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Icon(WxIcons.Discover.Search, contentDescription = null, tint = WxColor.red, modifier = Modifier.size(42.dp))
                Spacer(Modifier.height(8.dp))
                Text("搜一搜", color = WxColor.ink, fontSize = 22.sp, fontWeight = FontWeight.Bold)
            }

            // 白色搜索框 + 相机
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp).clip(RoundedCornerShape(10.dp)).background(WxColor.card)
                    .clickable { discoverToast(context, "搜索未接入：无 search/hot 接口") }
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(WxIcons.Nav.Search, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(19.dp))
                Spacer(Modifier.width(10.dp))
                Text("搜索", color = WxColor.ink3, fontSize = 15.sp, modifier = Modifier.weight(1f))
                Icon(WxIcons.Nav.Camera, contentDescription = "拍照搜索", tint = WxColor.ink2, modifier = Modifier.size(21.dp))
            }

            // 问一问入口行
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp).clip(RoundedCornerShape(10.dp)).background(WxColor.card)
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(WxIcons.DiscoverMore.Help, contentDescription = null, tint = WxColor.greenDeep, modifier = Modifier.size(22.dp))
                Spacer(Modifier.width(10.dp))
                Text(SEARCH_HUB_ASK_ENTRY, color = WxColor.ink, fontSize = 16.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
                Icon(WxIcons.Nav.PlusCircle, contentDescription = "加号", tint = WxColor.ink2, modifier = Modifier.size(22.dp))
                Spacer(Modifier.width(14.dp))
                Icon(WxIcons.Tab.Me, contentDescription = "个人页", tint = WxColor.ink2, modifier = Modifier.size(22.dp))
            }

            // 热问卡
            Column(modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp).clip(RoundedCornerShape(10.dp)).background(WxColor.card)) {
                Text("热问", color = WxColor.ink, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(14.dp))
                when (state) {
                    is DiscoverUiState.Loading -> Box(Modifier.fillMaxWidth().height(70.dp), contentAlignment = Alignment.Center) { Text("加载中…", color = WxColor.ink3, style = WxType.bodySm) }
                    is DiscoverUiState.Failed -> DiscoverStateBody(state, WxIcons.Discover.Search, "搜一搜")
                    is DiscoverUiState.Empty -> DiscoverStateBody(state, WxIcons.Discover.Search, "搜一搜")
                    is DiscoverUiState.Unavailable -> Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) {
                        Text("暂无热问（无搜索/热榜接口）", color = WxColor.ink3, style = WxType.bodySm)
                        Spacer(Modifier.height(6.dp))
                        Text(state.missingLayer, color = WxColor.ink3, style = WxType.caption.copy(lineHeight = 16.sp))
                    }
                    is DiscoverUiState.Ready -> Unit
                }
            }

            Spacer(Modifier.height(18.dp))
            Text(
                SEARCH_HUB_GO_ASK + " >",
                color = WxColor.blueGray,
                fontSize = 14.sp,
                modifier = Modifier.fillMaxWidth().clickable {
                    discoverToast(context, "问一问未接入：无问答服务")
                }.padding(vertical = 10.dp),
                textAlign = androidx.compose.ui.text.style.TextAlign.Center,
            )
            Spacer(Modifier.height(24.dp))
        }
    }
}
