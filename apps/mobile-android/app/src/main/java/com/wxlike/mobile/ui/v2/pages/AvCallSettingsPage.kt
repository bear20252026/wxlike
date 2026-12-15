package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 音视频通话设置（WxPage.AV_CALL_SETTINGS 路由）：BLOCKED。
 * 通话偏好与媒体设置无 call/rtc FFI、无音视频媒体平面、无 settings 持久化。
 */
@Composable
fun AvCallSettingsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "音视频通话",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 call/rtc.* 方法；无 WebRTC/音视频媒体平面；通话偏好无 settings 持久化 FFI/路由。",
        detail = "当前版本不渲染看似生效的通话开关，也不模拟通话设置保存。",
        blockedRows = listOf(
            "通话铃声/振动" to "铃声偏好无 settings FFI 与资源平面，当前不可用",
            "视频通话画质" to "媒体参数无 rtc FFI 与媒体平面，当前不可用",
            "通话权限" to "系统权限与通话平面未接入，当前不可用",
        ),
    )
}
