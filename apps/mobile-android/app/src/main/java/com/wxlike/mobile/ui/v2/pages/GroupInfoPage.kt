package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 聊天信息 / 群资料（WxPage.GROUP_INFO 路由）：BLOCKED。
 * 群聊域在 45 个类型化 FFI 方法中无任何 group.* 入口，服务端也无群路由，
 * 不渲染伪造群成员/群名称/公告；群二维码入口保留但标注由扫码/同步代理接管。
 */
@Composable
fun GroupInfoPage(nav: WxNav) {
    WxBlockedScreen(
        title = "聊天信息",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 group.* 方法（成员列表/群名称/群公告/群设置/免打扰/置顶均未导出）；服务端无群路由；无群成员头像与群媒体平面。",
        detail = "当前版本不渲染任何伪造群成员或群资料，也不提供群管理写操作。",
        blockedRows = listOf(
            "群二维码" to "由扫码/同步代理接管，缺 FFI scanText/scanImageBase64/scanConfirm/qrEncode 与真机相机验证",
            "群成员管理" to "群成员/踢人/邀请缺 FFI group.members 与服务端路由，当前不可用",
            "群名称/群公告" to "群资料编辑缺 FFI group.update 与服务端路由，当前不可用",
            "群设置（免打扰/置顶/保存通讯录）" to "群偏好无 settings FFI 持久化与服务端路由，当前不可用",
            "查找聊天记录" to "群消息检索无 FFI/服务端路由，当前不可用",
        ),
    )
}
