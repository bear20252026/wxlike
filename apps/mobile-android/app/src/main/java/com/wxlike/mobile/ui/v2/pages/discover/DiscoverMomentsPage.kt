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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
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

/** 朋友圈动态 UiModel（页面内稳定模型；D6：不直接使用 FFI 类型）。 */
data class MomentUiModel(
    val id: String,
    val authorName: String,
    val authorAvatarUrl: String? = null,
    val text: String,
    val imageUrls: List<String> = emptyList(),
    val epochMs: Long,
    val likeCount: Int = 0,
    val commentCount: Int = 0,
)

data class DiscoverMomentsUiState(
    val feedState: DiscoverUiState = DiscoverUiState.Unavailable(DiscoverPageKey.MOMENTS.missingLayer),
    val items: List<MomentUiModel> = emptyList(),
)

class DiscoverMomentsViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverMomentsUiState())
    val uiState: State<DiscoverMomentsUiState> = _uiState
    // 无 moment.* 通道：items 恒空、feedState 恒 Unavailable；接入后由 data 层映射并更新。
}

/**
 * 朋友圈（视觉基准 02-moments.jpg）。
 * 全幅封面 + 返回/相机；右下大头像 + 昵称；白底信息流（头像/蓝色昵称/正文/九宫格/时间/两点）；
 * 「余下 N 条 >」折叠。无真实 moments 通道时只渲染骨架 + Unavailable，
 * 绝不硬编码莲花封面、脐橙广告、008 等图中内容。
 */
@Composable
fun DiscoverMomentsPage(nav: WxNav) {
    val vm: DiscoverMomentsViewModel = viewModel()
    val state = vm.uiState.value
    val context = LocalContext.current

    Column(modifier = Modifier.fillMaxSize().background(WxColor.page)) {
        MomentsCoverHeader(
            onBack = { nav.pop() },
            onCamera = { discoverToast(context, "发布朋友圈未接入：无 moment 发布/媒体通道") },
        )
        Box(modifier = Modifier.weight(1f).fillMaxWidth().background(WxColor.card)) {
            when (val s = state.feedState) {
                is DiscoverUiState.Ready -> MomentsFeed(items = state.items)
                else -> DiscoverStateBody(
                    state = s,
                    icon = WxIcons.Discover.Moments,
                    title = "朋友圈",
                )
            }
        }
    }
}

@Composable
private fun MomentsCoverHeader(onBack: () -> Unit, onCamera: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(232.dp)
            .background(WxColor.field),
    ) {
        // 封面媒体未接入：诚实灰底 + 说明，不使用原图莲花/熊猫。
        Text(
            "朋友圈封面未接入（无媒体/朋友圈通道）",
            color = WxColor.ink3,
            style = WxType.caption,
            modifier = Modifier.align(Alignment.Center),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .statusBarsPadding()
                .height(48.dp)
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).background(WxColor.ink.copy(alpha = 0.20f)).clickable(onClick = onBack),
                contentAlignment = Alignment.Center,
            ) { Icon(WxIcons.Nav.Back, contentDescription = "返回", tint = WxColor.white, modifier = Modifier.size(22.dp)) }
            Spacer(Modifier.weight(1f))
            Box(
                modifier = Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).background(WxColor.ink.copy(alpha = 0.20f)).clickable(onClick = onCamera),
                contentAlignment = Alignment.Center,
            ) { Icon(WxIcons.Nav.Camera, contentDescription = "相机", tint = WxColor.white, modifier = Modifier.size(22.dp)) }
        }
        // 右下大头像 + 昵称槽位（真实昵称/头像需 data 层 profile UiModel；D6 不在 UI 引 FFI）。
        Row(
            modifier = Modifier.align(Alignment.BottomEnd).padding(end = 16.dp, bottom = 12.dp),
            verticalAlignment = Alignment.Bottom,
        ) {
            Text("我", color = WxColor.white, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(bottom = 8.dp))
            Spacer(Modifier.width(10.dp))
            Box(
                modifier = Modifier.size(64.dp).clip(RoundedCornerShape(8.dp)).background(WxColor.ink4),
                contentAlignment = Alignment.Center,
            ) { Icon(WxIcons.Tab.Me, contentDescription = "我的头像", tint = WxColor.white, modifier = Modifier.size(34.dp)) }
        }
    }
}

@Composable
private fun MomentsFeed(items: List<MomentUiModel>) {
    var expanded by remember { mutableStateOf(false) }
    val remaining = remainingMoments(items.size, expanded)
    val visible = if (expanded) items else items.take(1)
    LazyColumn(modifier = Modifier.fillMaxSize()) {
        items(visible, key = { it.id }) { moment -> MomentCard(moment) }
        if (remaining > 0) {
            item {
                Row(
                    modifier = Modifier.fillMaxWidth().clickable { expanded = true }.padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("余下 $remaining 条 >", color = WxColor.link, style = WxType.bodySm)
                }
            }
        }
    }
}

@Composable
private fun MomentCard(moment: MomentUiModel) {
    Row(modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp)) {
        Box(
            modifier = Modifier.size(44.dp).clip(RoundedCornerShape(6.dp)).background(WxColor.field),
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.Tab.Me, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(24.dp)) }
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(moment.authorName, color = WxColor.link, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.height(4.dp))
            Text(moment.text, color = WxColor.ink, style = WxType.body)
            if (moment.imageUrls.isNotEmpty()) {
                Spacer(Modifier.height(8.dp))
                MomentGrid(moment.imageUrls)
            }
            Spacer(Modifier.height(8.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(formatMomentRelative(moment.epochMs, System.currentTimeMillis()), color = WxColor.ink3, style = WxType.caption)
                Spacer(Modifier.weight(1f))
                Box(
                    modifier = Modifier.size(28.dp).clip(RoundedCornerShape(6.dp)).background(WxColor.field),
                    contentAlignment = Alignment.Center,
                ) { Icon(WxIcons.Moments.Comment, contentDescription = "操作", tint = WxColor.ink2, modifier = Modifier.size(16.dp)) }
            }
        }
    }
}

@Composable
private fun MomentGrid(urls: List<String>) {
    // 九宫格骨架：仅在真实 imageUrls 到达时渲染；当前无媒体通道，不会出现虚构图。
    val shown = urls.take(9)
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        shown.chunked(3).forEach { rowUrls ->
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                rowUrls.forEach { _ ->
                    Box(modifier = Modifier.size(96.dp).clip(RoundedCornerShape(4.dp)).background(WxColor.field))
                }
            }
        }
    }
}
