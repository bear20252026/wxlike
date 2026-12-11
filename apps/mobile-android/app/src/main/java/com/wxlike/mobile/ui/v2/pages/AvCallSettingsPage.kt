package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSwitch

/**
 * v4 二级页：音视频通话（设计稿 07-音视频通话.png，400×890dp 画布）。
 *
 * 稿面实测：单组通栏白卡 y94.7–189.4dp；行内左侧 17sp 标题 + 两行 13sp #B2B2B2 说明，
 * 右侧 51×31dp 开关（稿面为开态 #07C160，右缘 384dp、垂直居中）。
 * 开关为演示态只读（onCheckedChange = null）。
 */
@Composable
fun AvCallSettingsPage(nav: WxNav) {
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar(title = "音视频通话", onBack = { nav.pop() })
        WxSettingsGroup(gapTop = 0.dp) {
            WxSubtitleSwitchRow(
                title = "使用移动网络改善语音质量",
                subtitle = "Wi-Fi下通话效果不佳时，使用移动网络改善语音质量，流量消耗约1M/分钟。",
                checked = true,
                rowHeight = 95.dp,
            )
        }
    }
}

/**
 * 页面私有：标题 + 多行说明 + 右侧开关的设置行（稿面 07/08 形态，WxSettingsRow 不支持副标题）。
 * 颜色全部走 [WxColor] 令牌，字号走 [WxType]；仅行高用 18sp 对齐 13sp×1.4 说明行距。
 */
@Composable
private fun WxSubtitleSwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    rowHeight: androidx.compose.ui.unit.Dp,
    showDivider: Boolean = true,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.card),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(rowHeight)
                .padding(start = 16.dp, end = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = WxType.rowTitle,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(modifier = Modifier.height(4.dp))
                Text(
                    text = subtitle,
                    style = WxType.section.copy(
                        color = WxColor.ink3,
                        lineHeight = 18.sp,
                    ),
                )
            }
            Spacer(modifier = Modifier.width(12.dp))
            WxSwitch(checked = checked, onCheckedChange = null)
        }
        if (showDivider) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 16.dp)
                    .height(1.dp)
                    .background(WxColor.divider),
            )
        }
    }
}
