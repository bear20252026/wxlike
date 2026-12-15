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
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.WxType

data class DiscoverMiniUiState(
    val state: DiscoverUiState = DiscoverUiState.Unavailable(DiscoverPageKey.MINI.missingLayer),
)

class DiscoverMiniViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverMiniUiState())
    val uiState: State<DiscoverMiniUiState> = _uiState
}

/**
 * 小程序（视觉基准 11-mini.jpg）。
 * 返回 + 标题 + 个人页；搜索「搜索小程序」；「最近使用」4 图标、「我的常用」4 图标 +「我的小程序」；
 * 灰字「发现小程序」；分类卡「政务民生/交通出行」= 图标 + 名称 + 描述。
 * 无小程序运行时/目录 → 空槽 + Unavailable；不硬编码拼多多/社保/政务平台等任何名称与图标。
 */
@Composable
fun DiscoverMiniPage(nav: WxNav) {
    val vm: DiscoverMiniViewModel = viewModel()
    val state = vm.uiState.value.state
    val context = LocalContext.current

    DiscoverLightScaffold(
        title = "小程序",
        onBack = { nav.pop() },
        actions = {
            Box(Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).clickable {
                discoverToast(context, "小程序个人页未接入")
            }, contentAlignment = Alignment.Center) {
                Icon(WxIcons.Tab.Me, contentDescription = "个人页", tint = WxColor.ink, modifier = Modifier.size(23.dp))
            }
        },
    ) {
        Column(modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).background(WxColor.page)) {
            WxButtons.WxSearchFieldV3(
                value = "", onValueChange = {},
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
                hint = MINI_SEARCH_HINT, centered = true,
                onClick = { discoverToast(context, "小程序搜索未接入：无目录/运行时") },
            )

            // 最近使用
            MiniUsageCard(
                title = MINI_RECENT_TITLE,
                trailing = null,
                onCardClick = { discoverToast(context, "最近使用未接入：无小程序运行时记录") },
            )

            // 我的常用 + 我的小程序
            MiniUsageCard(
                title = MINI_COMMON_TITLE,
                trailing = "我的小程序",
                onTrailing = { discoverToast(context, "我的小程序未接入：无小程序运行时") },
                onCardClick = { discoverToast(context, "我的常用未接入：无小程序运行时") },
            )

            DiscoverGrayBand(MINI_DISCOVER_BAND)

            // 分类壳：仅固定分类名（结构标签），具体小程序条目无目录接口，不硬编码。
            MINI_CATEGORY_SHELLS.forEach { category ->
                MiniCategoryCard(
                    name = category,
                    desc = "小程序目录未接入，暂无可展示条目",
                    onClick = { discoverToast(context, "「$category」目录未接入：无 miniapp.* 接口") },
                )
            }

            when (state) {
                is DiscoverUiState.Loading -> Box(Modifier.fillMaxWidth().height(70.dp), contentAlignment = Alignment.Center) { Text("加载中…", color = WxColor.ink3, style = WxType.bodySm) }
                is DiscoverUiState.Failed -> DiscoverStateBody(state, WxIcons.Discover.MiniProgram, "小程序")
                is DiscoverUiState.Empty -> DiscoverStateBody(state, WxIcons.Discover.MiniProgram, "小程序")
                is DiscoverUiState.Unavailable -> DiscoverUnavailablePanel(WxIcons.Discover.MiniProgram, "小程序", state.missingLayer)
                is DiscoverUiState.Ready -> Unit
            }
            Spacer(Modifier.height(16.dp))
        }
    }
}

@Composable
private fun MiniUsageCard(title: String, trailing: String?, onTrailing: (() -> Unit)? = null, onCardClick: () -> Unit) {
    Column(modifier = Modifier.fillMaxWidth().background(WxColor.card).padding(horizontal = 16.dp, vertical = 14.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(title, color = WxColor.ink, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
            if (trailing != null) {
                Text(trailing, color = WxColor.ink2, fontSize = 13.sp, modifier = Modifier.clickable { onTrailing?.invoke() })
                Icon(WxIcons.Nav.ChevronRight, contentDescription = null, tint = WxColor.chevron, modifier = Modifier.size(16.dp))
            } else {
                Icon(WxIcons.Nav.ChevronRight, contentDescription = null, tint = WxColor.chevron, modifier = Modifier.size(16.dp))
            }
        }
        Spacer(Modifier.height(14.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(18.dp), modifier = Modifier.clickable(onClick = onCardClick)) {
            repeat(4) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(Modifier.size(46.dp).clip(RoundedCornerShape(12.dp)).background(WxColor.field), contentAlignment = Alignment.Center) {
                        Icon(WxIcons.Discover.MiniProgram, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(24.dp))
                    }
                    Spacer(Modifier.height(6.dp))
                    Text("暂无", color = WxColor.ink3, fontSize = 11.sp)
                }
            }
        }
    }
}

@Composable
private fun MiniCategoryCard(name: String, desc: String, onClick: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().background(WxColor.card).padding(horizontal = 16.dp, vertical = 14.dp).clickable(onClick = onClick),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)).background(WxColor.field), contentAlignment = Alignment.Center) {
            Icon(WxIcons.Discover.MiniProgram, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(22.dp))
        }
        Spacer(Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(name, color = WxColor.ink, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            Spacer(Modifier.height(3.dp))
            Text(desc, color = WxColor.ink3, fontSize = 12.sp)
        }
        Icon(WxIcons.Nav.ChevronRight, contentDescription = null, tint = WxColor.chevron, modifier = Modifier.size(18.dp))
    }
}
