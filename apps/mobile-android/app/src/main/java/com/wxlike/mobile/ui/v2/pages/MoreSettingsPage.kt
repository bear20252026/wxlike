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
 * v4 二级页：更多（设计稿 09-更多.png，400×890dp 画布）。
 *
 * 稿面实测：四组通栏白卡，组间 8dp；组1 未成年人模式/关怀模式，
 * 组2 声音清晰度增强，组3 自动保存图片/视频（双开开关，51×31dp 右缘 384dp），
 * 组4 系统权限/表情。稿面无存储/缓存行，故不接 STORAGE 路由；写操作仅 toast。
 */
@Composable
fun MoreSettingsPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar(title = "更多", onBack = { nav.pop() })
        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "未成年人模式",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "关怀模式",
                onClick = { toast("演示模式") },
            )
        }
        WxSettingsGroup {
            WxSettingsRow(
                label = "声音清晰度增强",
                onClick = { toast("演示模式") },
            )
        }
        WxSettingsGroup {
            WxSettingsRow(
                label = "自动保存拍摄或编辑后的图片",
                chevron = false,
                trailing = { WxSwitch(checked = true, onCheckedChange = null) },
            )
            WxSettingsRow(
                label = "自动保存拍摄或编辑后的视频",
                chevron = false,
                trailing = { WxSwitch(checked = true, onCheckedChange = null) },
            )
        }
        WxSettingsGroup {
            WxSettingsRow(
                label = "系统权限",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "表情",
                onClick = { toast("演示模式") },
            )
        }
    }
}
