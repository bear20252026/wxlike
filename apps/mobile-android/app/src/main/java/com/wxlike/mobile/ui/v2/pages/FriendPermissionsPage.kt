package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 朋友权限（WxPage.FRIEND_PERMISSIONS 路由）：BLOCKED。
 * 朋友权限/黑名单/仅聊天无 friend-permission FFI 字段与服务端路由；
 * 现有好友申请仅 incoming/outgoing/create/accept/decline，不覆盖权限域。
 */
@Composable
fun FriendPermissionsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "朋友权限",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 friend.permission.* 方法（加好友方式/朋友圈权限/黑名单均未导出）；服务端无权限字段与路由。",
        detail = "当前版本不渲染看似已保存的权限开关，也不执行无通道的权限写操作。",
        blockedRows = listOf(
            "加我为朋友时需要验证" to "验证开关无 settings/friend FFI 持久化，当前不可用",
            "朋友圈/微信运动权限" to "权限字段无 FFI 与服务端路由，当前不可用",
            "黑名单" to "黑名单缺 FFI friend.block 与服务端路由，当前不可用",
        ),
    )
}
