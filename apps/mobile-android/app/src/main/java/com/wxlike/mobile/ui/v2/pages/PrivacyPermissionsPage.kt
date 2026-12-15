package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 个人信息与权限（WxPage.PRIVACY_PERMISSIONS 路由）：BLOCKED。
 * 隐私授权/个人信息导出/黑名单/授权管理无 FFI 方法与服务端路由。
 */
@Composable
fun PrivacyPermissionsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "个人信息与权限",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 privacy.* 方法（授权管理/信息导出/黑名单均未导出）；服务端无隐私路由。",
        detail = "当前版本不渲染伪造的授权列表，也不执行无通道的隐私写操作。",
        blockedRows = listOf(
            "授权管理" to "应用授权缺 FFI privacy.grants 与服务端路由，当前不可用",
            "个人信息导出" to "导出缺 FFI privacy.export 与文件平面，当前不可用",
            "黑名单" to "黑名单缺 FFI friend.block 与服务端路由，当前不可用",
        ),
    )
}
