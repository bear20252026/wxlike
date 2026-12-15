package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 聊天设置（WxPage.CHAT_SETTINGS 路由）：BLOCKED。
 * 聊天偏好（免打扰/置顶/聊天背景/字体/备份）无 settings 持久化 FFI 方法，服务端无 settings 路由；
 * 不渲染看似已生效的开关。
 */
@Composable
fun ChatSettingsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "聊天",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 settings.* 持久化方法（免打扰/置顶/背景/字体/备份均未导出）；服务端无 settings 路由。",
        detail = "当前版本不保存任何聊天偏好，开关不会伪造为已生效。",
        blockedRows = listOf(
            "消息免打扰" to "免打扰缺 FFI settings.mute 与服务端路由，当前不可用",
            "置顶聊天" to "置顶缺 FFI settings.pin 与服务端路由，当前不可用",
            "聊天背景/字体" to "外观偏好无持久化通道，当前不可用",
            "聊天记录备份" to "备份缺 FFI/服务端路由与存储平面，当前不可用",
        ),
    )
}
