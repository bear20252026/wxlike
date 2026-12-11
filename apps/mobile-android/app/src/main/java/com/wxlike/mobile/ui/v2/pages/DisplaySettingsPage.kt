package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow
import com.wxlike.mobile.ui.v2.components.WxSwitch

/**
 * v4 二级页：界面与显示（设计稿 12-界面与显示.png，400×890dp 画布）。
 * 组 1：深色模式（跟随系统）/ 支持横屏模式（关）；组 2：字体大小 / 多语言（跟随系统）/ 翻译。
 * 所有写操作仅 toast「演示模式」，不伪造状态。
 */
@Composable
fun DisplaySettingsPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar("界面与显示", onBack = { nav.pop() })

        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "深色模式",
                value = "跟随系统",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "支持横屏模式",
                chevron = false,
                trailing = { WxSwitch(checked = false) },
                showDivider = false,
            )
        }

        WxSettingsGroup {
            WxSettingsRow(
                label = "字体大小",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "多语言",
                value = "跟随系统",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "翻译",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }
    }
}
