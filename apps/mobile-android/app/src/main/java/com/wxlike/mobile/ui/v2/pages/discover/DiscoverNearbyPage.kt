package com.wxlike.mobile.ui.v2.pages.discover

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.pages.discover.platform.DiscoverLocationStatus
import com.wxlike.mobile.ui.v2.pages.discover.platform.rememberDiscoverPlatform

data class DiscoverNearbyUiState(
    val hasNearbyApi: Boolean = false, // 无 discovery.location/POI/nearby.* 通道
)

class DiscoverNearbyViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverNearbyUiState())
    val uiState: State<DiscoverNearbyUiState> = _uiState
}

/**
 * 附近的人（视觉基准 09-nearby.jpg）。
 * 浅灰底、返回 + 标题 + 更多；灰色定位图标 + 目标稿原句
 * 「无法获取你的位置信息。请尝试返回后重新进入本功能。」
 * 真实 ACCESS_FINE/COARSE_LOCATION 权限与系统定位开关检测（D10）；
 * 定位成功但无 nearby 数据通道时落 Unavailable，绝不伪造附近用户。
 */
@Composable
fun DiscoverNearbyPage(nav: WxNav) {
    val vm: DiscoverNearbyViewModel = viewModel()
    val ui = vm.uiState.value
    val context = LocalContext.current
    val platform = rememberDiscoverPlatform()
    val locStatus by platform.location.status.collectAsState()

    androidx.compose.runtime.LaunchedEffect(Unit) {
        platform.location.refresh()
        if (locStatus == DiscoverLocationStatus.NOT_REQUESTED) platform.location.requestPermission()
    }

    DiscoverLightScaffold(
        title = "附近的人",
        onBack = { nav.pop() },
        actions = {
            Box(
                modifier = Modifier.size(36.dp).clip(CircleShape).clickable {
                    discoverToast(context, "「更多」菜单未接入")
                },
                contentAlignment = Alignment.Center,
            ) { Icon(WxIcons.Nav.More, contentDescription = "更多", tint = WxColor.ink, modifier = Modifier.size(22.dp)) }
        },
    ) {
        val state = mapNearbyStatus(locStatus, ui.hasNearbyApi)
        when (state) {
            is DiscoverUiState.Loading -> DiscoverStateBody(
                state = state, icon = WxIcons.Common.Location, title = "附近的人",
            )
            is DiscoverUiState.Unavailable -> DiscoverStateBody(
                state = state, icon = WxIcons.Common.Location, title = "附近的人",
            )
            is DiscoverUiState.Failed -> NearbyLocationError(
                onRetry = {
                    platform.location.refresh()
                    platform.location.requestPermission()
                },
            )
            else -> DiscoverStateBody(
                state = state, icon = WxIcons.Common.Location, title = "附近的人",
            )
        }
    }
}

/** platform 状态 → 发现线四态（复用纯逻辑状态机语义）。 */
private fun mapNearbyStatus(status: DiscoverLocationStatus, hasNearbyApi: Boolean): DiscoverUiState = when (status) {
    DiscoverLocationStatus.REQUESTING, DiscoverLocationStatus.NOT_REQUESTED -> DiscoverUiState.Loading
    DiscoverLocationStatus.GRANTED ->
        if (hasNearbyApi) DiscoverUiState.Empty
        else DiscoverUiState.Unavailable(DiscoverPageKey.NEARBY.missingLayer)
    DiscoverLocationStatus.DENIED,
    DiscoverLocationStatus.DENIED_PERMANENTLY,
    DiscoverLocationStatus.LOCATION_DISABLED,
    -> DiscoverUiState.Failed(NEARBY_LOCATION_ERROR_TEXT)
}

@Composable
private fun NearbyLocationError(onRetry: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(horizontal = 40.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Icon(WxIcons.Common.Location, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(96.dp))
        Spacer(Modifier.height(24.dp))
        Text(
            NEARBY_LOCATION_ERROR_TEXT,
            color = WxColor.ink2,
            style = WxType.body.copy(lineHeight = 22.sp),
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(20.dp))
        Box(
            modifier = Modifier
                .clip(RoundedCornerShape(20.dp))
                .background(WxColor.green)
                .clickable(onClick = onRetry)
                .padding(horizontal = 22.dp, vertical = 9.dp),
        ) { Text("重新尝试", color = WxColor.white, fontSize = 14.sp, fontWeight = androidx.compose.ui.text.font.FontWeight.Medium) }
    }
}
