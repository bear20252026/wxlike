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
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow
import com.wxlike.mobile.ui.v2.components.WxSwitch

/**
 * v4 二级页：聊天设置（设计稿 08-聊天设置.png，400×890dp 画布；稿面导航标题为「聊天」）。
 *
 * 稿面实测三组通栏白卡：
 *  组1 聊天背景（chevron 行）；
 *  组2 使用听筒播放语音消息（开）/ 使用独立的发送按钮（开，带说明）/
 *      聊天图片搜索（关，带说明）/ 展示「可按住 转文字」（开，带说明）；
 *  组3 自动下载在其他设备查看的内容（开，带说明）/ 保留查看过的原图、原视频（关，带说明）。
 * 开关均为演示态只读；说明文字 13sp #B2B2B2，开关 51×31dp 右缘 384dp。
 * 稿面无「查找聊天记录/聊天记录管理」行，故不接 CHAT_HISTORY 路由；写操作仅 toast。
 */
@Composable
fun ChatSettingsPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar(title = "聊天", onBack = { nav.pop() })
        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "聊天背景",
                onClick = { toast("演示模式") },
            )
        }
        WxSettingsGroup {
            WxSettingsRow(
                label = "使用听筒播放语音消息",
                chevron = false,
                trailing = { WxSwitch(checked = true, onCheckedChange = null) },
            )
            WxSubtitleSwitchRow(
                title = "使用独立的发送按钮",
                subtitle = "开启后，键盘上的发送按钮会被替换成换行。",
                checked = true,
                rowHeight = 74.dp,
            )
            WxSubtitleSwitchRow(
                title = "聊天图片搜索",
                subtitle = "开启后，可以通过图片信息搜索聊天中的图片。",
                checked = false,
                rowHeight = 95.dp,
            )
            WxSubtitleSwitchRow(
                title = "展示「可按住 转文字」",
                subtitle = "开启后，文字输入框中展示提示语。",
                checked = true,
                rowHeight = 74.dp,
            )
        }
        WxSettingsGroup {
            WxSubtitleSwitchRow(
                title = "自动下载在其他设备查看的内容",
                subtitle = "内容包括「图片、视频和文件」。",
                checked = true,
                rowHeight = 74.dp,
            )
            WxSubtitleSwitchRow(
                title = "保留查看过的原图、原视频",
                subtitle = "开启后，保留「已发送」和「已接收并查看」的原图原视频在 WxLike。开启前的原图原视频不受影响。",
                checked = false,
                rowHeight = 115.dp,
            )
        }
    }
}

/**
 * 页面私有：标题 + 多行说明 + 右侧开关的设置行（稿面 08 形态，WxSettingsRow 不支持副标题）。
 * 颜色全部走 [WxColor] 令牌，字号走 [WxType]；仅说明行距用 18sp 对齐 13sp×1.4。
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
