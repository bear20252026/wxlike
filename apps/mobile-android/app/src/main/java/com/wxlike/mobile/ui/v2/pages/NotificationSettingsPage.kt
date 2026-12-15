package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 通知设置（WxPage.NOTIFICATION_SETTINGS 路由）：BLOCKED。
 * 通知偏好（新消息/声音/振动/免打扰）无 settings 持久化 FFI；
 * registerPushToken 仅一次性注册推送 token，不提供通知开关的读取/保存。
 */
@Composable
fun NotificationSettingsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "通知",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 settings.notification.* 方法（开关/声音/振动/免打扰均未导出）；服务端无通知偏好路由。",
        detail = "当前版本不渲染看似已生效的通知开关，也不保存偏好。",
        blockedRows = listOf(
            "新消息通知" to "通知开关无 settings FFI 持久化，当前不可用",
            "声音/振动" to "提醒偏好无 settings FFI 与资源平面，当前不可用",
            "通知显示详情" to "隐私偏好无 settings FFI 持久化，当前不可用",
        ),
    )
}
