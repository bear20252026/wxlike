package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 更多设置（WxPage.MORE_SETTINGS 路由）：BLOCKED。
 * 通用设置（语言/字体/照片视频/聊天记录备份）无 settings 持久化 FFI 与服务端路由。
 */
@Composable
fun MoreSettingsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "更多",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 settings.* 持久化方法（语言/字体/照片视频/备份均未导出）；服务端无 settings 路由。",
        detail = "当前版本不保存通用偏好，开关不会伪造为已生效。",
        blockedRows = listOf(
            "语言/字体" to "偏好无 settings FFI 持久化，当前不可用",
            "照片/视频自动下载" to "媒体策略无 settings FFI 与媒体平面，当前不可用",
            "聊天记录备份" to "备份缺 FFI/服务端路由与存储平面，当前不可用",
        ),
    )
}
