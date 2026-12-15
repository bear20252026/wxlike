package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 其他功能（WxPage.SETTINGS_OTHER 路由）：BLOCKED。
 * 动态/听一听/发现页管理/辅助功能等均无对应 FFI 方法与服务端路由。
 */
@Composable
fun SettingsOtherPage(nav: WxNav) {
    WxBlockedScreen(
        title = "其他功能",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 discover/assist.* 方法（动态/听一听/发现页管理/辅助功能均未导出）；服务端无对应路由。",
        detail = "当前版本不渲染伪造的功能开关，也不执行无通道操作。",
        blockedRows = listOf(
            "动态" to "朋友圈/状态缺 moment/status FFI 与服务端路由，当前不可用",
            "听一听" to "音频推荐缺 FFI 与音频媒体平面，当前不可用",
            "发现页管理" to "发现页开关无 settings FFI 持久化，当前不可用",
            "辅助功能" to "辅助能力无 FFI 与系统集成平面，当前不可用",
        ),
    )
}
