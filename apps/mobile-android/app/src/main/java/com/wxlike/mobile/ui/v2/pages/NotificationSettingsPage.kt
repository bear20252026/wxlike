package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow
import com.wxlike.mobile.ui.v2.components.WxSwitch

/**
 * v4 二级页：通知（设计稿 13-通知.png，400×890dp 画布）。
 * 组 1 消息通知（关）/ 语音和视频通话通知（开）；分区「声音与震动」；
 * 组 2 语音和视频通话通知（前往系统设置）；分区「提示音和铃声」；
 * 组 3 消息提示音 / 来电铃声 / 呼叫我时朋友也可听见我的来电铃声（开）。
 * 开关为只读演示态；行点击仅 toast「演示模式」。
 */
@Composable
fun NotificationSettingsPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar("通知", onBack = { nav.pop() })

        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "消息通知",
                chevron = false,
                trailing = { WxSwitch(checked = false) },
            )
            WxSettingsRow(
                label = "语音和视频通话通知",
                chevron = false,
                trailing = { WxSwitch(checked = true) },
                showDivider = false,
            )
        }

        NotificationSectionLabel("声音与震动")

        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "语音和视频通话通知",
                value = "前往系统设置",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }

        NotificationSectionLabel("提示音和铃声")

        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "消息提示音",
                value = "跟随系统",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "来电铃声",
                value = "背景声音",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "呼叫我时朋友也可听见我的来电铃声",
                chevron = false,
                trailing = { WxSwitch(checked = true) },
                showDivider = false,
            )
        }
    }
}

/** 组间分区标题：13sp [WxColor.attachLabel]，左 16dp，上下 8dp（白卡间约 34.6dp 间隔）。 */
@Composable
private fun NotificationSectionLabel(text: String) {
    Text(
        text = text,
        fontSize = 13.sp,
        lineHeight = 18.2.sp,
        color = WxColor.attachLabel,
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 16.dp, top = 8.dp, bottom = 8.dp),
    )
}
