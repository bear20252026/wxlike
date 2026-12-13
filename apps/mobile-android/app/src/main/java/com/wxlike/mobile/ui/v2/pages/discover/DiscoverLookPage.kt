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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import com.wxlike.mobile.ui.v2.WxType

data class DiscoverLookUiState(
    val state: DiscoverUiState = DiscoverUiState.Unavailable(DiscoverPageKey.LOOK.missingLayer),
    val dismissedArticle: Boolean = false,
)

class DiscoverLookViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverLookUiState())
    val uiState: State<DiscoverLookUiState> = _uiState
    fun dismissArticle() { _uiState.value = _uiState.value.copy(dismissedArticle = true) }
}

/**
 * 看一看（视觉基准 07-look.jpg）。
 * 返回 + 标题 + 搜索 + 个人页；头条标题+来源；灰带「推荐」；「问一问」入口；
 * 文章卡（标题 + N回答 N赞 + 三图/大图 + 关闭 x）。无 feed 通道 → 骨架 + Unavailable，不造假头条/回答数。
 */
@Composable
fun DiscoverLookPage(nav: WxNav) {
    val vm: DiscoverLookViewModel = viewModel()
    val state = vm.uiState.value
    val context = LocalContext.current

    DiscoverLightScaffold(
        title = "看一看",
        onBack = { nav.pop() },
        actions = {
            Icon(WxIcons.Nav.Search, contentDescription = "搜索", tint = WxColor.ink, modifier = Modifier.size(23.dp).padding(horizontal = 6.dp).clickable {
                discoverToast(context, "看一看搜索未接入：无 article/search 通道")
            })
            Icon(WxIcons.Tab.Me, contentDescription = "个人页", tint = WxColor.ink, modifier = Modifier.size(23.dp).padding(horizontal = 6.dp))
        },
    ) {
        Column(modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).background(WxColor.page)) {
            // 头条位：无 feed，诚实占位（不使用图中「大道行/G20/央视新闻」）
            Column(modifier = Modifier.fillMaxWidth().background(WxColor.card).padding(16.dp)) {
                Box(Modifier.fillMaxWidth().height(96.dp).clip(RoundedCornerShape(8.dp)).background(WxColor.field), contentAlignment = Alignment.Center) {
                    Text("头条位：暂无头条（无 article/feed 通道）", color = WxColor.ink3, fontSize = 12.sp)
                }
                Spacer(Modifier.height(8.dp))
                Text("来源未接入", color = WxColor.ink3, style = WxType.caption)
            }

            DiscoverGrayBand(LOOK_RECOMMEND_BAND)

            // 问一问入口
            Row(
                modifier = Modifier.fillMaxWidth().background(WxColor.card).padding(horizontal = 16.dp, vertical = 14.dp).clickable {
                    discoverToast(context, "问一问未接入：无问答/搜索服务")
                },
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.size(26.dp).clip(RoundedCornerShape(7.dp)).background(WxColor.greenSoft), contentAlignment = Alignment.Center) {
                    Icon(WxIcons.DiscoverMore.Help, contentDescription = null, tint = WxColor.greenDeep, modifier = Modifier.size(18.dp))
                }
                Spacer(Modifier.width(10.dp))
                Text(LOOK_ASK_ENTRY, color = WxColor.ink, fontSize = 16.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
                Text("更多", color = WxColor.ink3, style = WxType.bodySm)
                Icon(WxIcons.Nav.ChevronRight, contentDescription = null, tint = WxColor.chevron, modifier = Modifier.size(16.dp))
            }

            // 文章卡骨架（无真实文章；关闭 x 仅本地收起骨架）
            if (!state.dismissedArticle) {
                Column(modifier = Modifier.fillMaxWidth().background(WxColor.card).padding(16.dp)) {
                    Row(verticalAlignment = Alignment.Top) {
                        Column(modifier = Modifier.weight(1f)) {
                            Box(Modifier.fillMaxWidth(0.85f).height(14.dp).clip(RoundedCornerShape(3.dp)).background(WxColor.field))
                            Spacer(Modifier.height(8.dp))
                            Box(Modifier.fillMaxWidth(0.6f).height(12.dp).clip(RoundedCornerShape(3.dp)).background(WxColor.field))
                            Spacer(Modifier.height(8.dp))
                            Text("暂无回答/赞（无 feed 通道）", color = WxColor.ink3, style = WxType.caption)
                        }
                        Icon(WxIcons.Nav.Close, contentDescription = "关闭", tint = WxColor.ink3, modifier = Modifier.size(20.dp).clickable { vm.dismissArticle() })
                    }
                    Spacer(Modifier.height(12.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        repeat(3) { Box(Modifier.weight(1f).height(84.dp).clip(RoundedCornerShape(6.dp)).background(WxColor.field)) }
                    }
                }
            }

            when (state.state) {
                is DiscoverUiState.Loading -> Box(Modifier.fillMaxWidth().height(80.dp), contentAlignment = Alignment.Center) { Text("加载中…", color = WxColor.ink3, style = WxType.bodySm) }
                is DiscoverUiState.Failed -> DiscoverStateBody(state.state, WxIcons.Discover.Recommend, "看一看")
                is DiscoverUiState.Empty -> DiscoverStateBody(state.state, WxIcons.Discover.Recommend, "看一看")
                is DiscoverUiState.Unavailable -> DiscoverUnavailablePanel(WxIcons.Discover.Recommend, "看一看", state.state.missingLayer)
                is DiscoverUiState.Ready -> Unit
            }
        }
    }
}
