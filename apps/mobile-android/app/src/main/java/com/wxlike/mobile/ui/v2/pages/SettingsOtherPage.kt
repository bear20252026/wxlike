package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow

/**
 * v4 二级页：其他功能（设计稿 05-其他功能.png，400×890dp 画布）。
 *
 * 稿面实测：卡面顶 y94.7dp（导航栏底），行高 56dp，组间 8dp #EEEEEE，
 * divider 1px #E7E7E7 左缩进 16dp、右到边；两组通栏白卡。
 * 组1：朋友圈 / 听一听；组2：发现页管理 / 辅助功能。
 * 朋友圈进入动态主页，其余写操作仅 toast（演示态）。
 */
@Composable
fun SettingsOtherPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar(title = "其他功能", onBack = { nav.pop() })
        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "动态",
                onClick = { nav.push(WxPage.MOMENTS_HOME) },
            )
            WxSettingsRow(
                label = "听一听",
                onClick = { toast("演示模式") },
            )
        }
        WxSettingsGroup {
            WxSettingsRow(
                label = "发现页管理",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "辅助功能",
                onClick = { toast("演示模式") },
            )
        }
    }
}
