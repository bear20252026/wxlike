package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 界面与显示（WxPage.DISPLAY_SETTINGS 路由）：BLOCKED。
 * 深色模式/字号/语言/字体等偏好无 settings 持久化 FFI 方法，服务端无 settings 路由。
 */
@Composable
fun DisplaySettingsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "界面与显示",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 settings.* 持久化方法（深色模式/字号/语言/字体均未导出）；服务端无 settings 路由。",
        detail = "当前版本不保存界面偏好，开关不会伪造为已生效。",
        blockedRows = listOf(
            "深色模式" to "主题偏好无 settings FFI 持久化，当前不可用",
            "字体大小" to "字号偏好无 settings FFI 持久化，当前不可用",
            "语言" to "语言偏好无 settings FFI 与多语言资源平面，当前不可用",
        ),
    )
}
