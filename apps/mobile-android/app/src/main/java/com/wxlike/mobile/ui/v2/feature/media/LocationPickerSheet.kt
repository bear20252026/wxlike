package com.wxlike.mobile.ui.v2.feature.media

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxSheet
import com.wxlike.mobile.ui.v2.pages.discover.platform.DiscoverLocationStatus
import com.wxlike.mobile.ui.v2.pages.discover.platform.rememberDiscoverPlatform

/**
 * 位置选择底部 sheet（Phase 1，D7 一文件）。
 *
 * 选项：发送位置 / 共享实时位置 / 取消 + 遮罩（[WxSheet] 自带）。
 * 定位权限复用 `discover/platform` 的 [com.wxlike.mobile.ui.v2.pages.discover.platform.DiscoverLocationApi]
 * （D10，页面不散落 checkSelfPermission/ActivityResult）。
 *
 * 诚实阻塞：服务端没有 location 消息类型，“发送位置”在权限就绪后仍展示
 * [LocationBlocker.sendLocationBlockReason]（msg.send location kind + 落库同步 + 气泡渲染），
 * **绝不伪造已发送**；“共享实时位置”同样阻塞。取消关闭 sheet。
 */
@Composable
fun LocationPickerSheet(visible: Boolean, onDismiss: () -> Unit) {
    if (!visible) return
    val platform = rememberDiscoverPlatform()
    val status by platform.location.status.collectAsState()
    var blockedReason by remember { mutableStateOf<String?>(null) }
    var pendingSend by remember { mutableStateOf(false) }

    // 权限请求结果回来后：授权→展示“服务端无 location 类型”阻塞；拒绝→权限说明。
    LaunchedEffect(status) {
        if (!pendingSend) return@LaunchedEffect
        when (status) {
            DiscoverLocationStatus.GRANTED -> {
                blockedReason = LocationBlocker.sendLocationBlockReason()
                pendingSend = false
            }
            DiscoverLocationStatus.DENIED,
            DiscoverLocationStatus.DENIED_PERMANENTLY,
            DiscoverLocationStatus.LOCATION_DISABLED -> {
                blockedReason = LocationBlocker.permissionDeniedReason()
                pendingSend = false
            }
            else -> Unit
        }
    }

    WxSheet(visible = true, onDismiss = onDismiss) {
        if (blockedReason != null) {
            BlockedLocationContent(
                reason = blockedReason!!,
                onBack = { blockedReason = null },
                onDismiss = onDismiss,
            )
        } else {
            Column(Modifier.fillMaxWidth().padding(bottom = 12.dp)) {
                LocationOptionRow(
                    icon = WxIcons.Common.Location,
                    title = "发送位置",
                    subtitle = "发送当前位置给对方",
                    onClick = {
                        when (status) {
                            DiscoverLocationStatus.GRANTED ->
                                blockedReason = LocationBlocker.sendLocationBlockReason()
                            DiscoverLocationStatus.DENIED,
                            DiscoverLocationStatus.DENIED_PERMANENTLY,
                            DiscoverLocationStatus.LOCATION_DISABLED ->
                                blockedReason = LocationBlocker.permissionDeniedReason()
                            else -> {
                                pendingSend = true
                                platform.location.requestPermission()
                            }
                        }
                    },
                )
                LocationOptionRow(
                    icon = WxIcons.Discover.Nearby,
                    title = "共享实时位置",
                    subtitle = "与对方实时共享位置",
                    onClick = { blockedReason = LocationBlocker.realtimeLocationBlockReason() },
                )
                Spacer(Modifier.height(8.dp))
                Box(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp).clip(RoundedCornerShape(10.dp))
                        .background(WxColor.white).clickable(onClick = onDismiss)
                        .padding(vertical = 14.dp),
                    contentAlignment = Alignment.Center,
                ) { Text("取消", style = WxType.rowTitle) }
            }
        }
    }
}

@Composable
private fun LocationOptionRow(icon: androidx.compose.ui.graphics.vector.ImageVector, title: String, subtitle: String, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(38.dp).clip(RoundedCornerShape(10.dp)).background(WxColor.greenSoft), contentAlignment = Alignment.Center) {
            Icon(icon, contentDescription = null, tint = WxColor.greenDeep, modifier = Modifier.size(20.dp))
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(title, style = WxType.rowTitleSm.copy(fontWeight = FontWeight.Medium))
            Text(subtitle, style = WxType.caption)
        }
    }
}

@Composable
private fun BlockedLocationContent(reason: String, onBack: () -> Unit, onDismiss: () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(20.dp)) {
        Text("位置发送暂不可用", style = WxType.navTitleSmall)
        Spacer(Modifier.height(10.dp))
        Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(WxColor.warmBg).padding(14.dp)) {
            Text(reason, style = WxType.bodySm.copy(color = WxColor.warmFg, lineHeight = 20.sp))
        }
        Spacer(Modifier.height(16.dp))
        Row(Modifier.fillMaxWidth()) {
            Box(
                Modifier.weight(1f).clip(RoundedCornerShape(8.dp)).background(WxColor.field).clickable(onClick = onBack)
                    .padding(vertical = 12.dp), contentAlignment = Alignment.Center,
            ) { Text("返回", style = WxType.button.copy(color = WxColor.ink)) }
            Spacer(Modifier.width(12.dp))
            Box(
                Modifier.weight(1f).clip(RoundedCornerShape(8.dp)).background(WxColor.green).clickable(onClick = onDismiss)
                    .padding(vertical = 12.dp), contentAlignment = Alignment.Center,
            ) { Text("我知道了", style = WxType.button) }
        }
        Spacer(Modifier.height(8.dp))
    }
}
