package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 存储空间（WxPage.STORAGE 路由）：BLOCKED。
 * 无存储占用统计/缓存清理 FFI 方法，CoreRepository 也没有本地缓存清理入口；
 * 不渲染伪造的 9.8GB 占用数字。
 */
@Composable
fun StoragePage(nav: WxNav) {
    WxBlockedScreen(
        title = "存储空间",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 storage.* 方法（占用统计/缓存清理均未导出）；CoreRepository 无本地缓存清理入口；服务端无存储路由。",
        detail = "当前版本不显示伪造的占用大小，也不执行无通道的清理操作。",
        blockedRows = listOf(
            "缓存占用统计" to "统计缺 FFI storage.usage，当前不可用",
            "清理缓存" to "清理缺 FFI storage.clear 与本地仓库方法，当前不可用",
            "聊天记录占用" to "消息存储统计无 FFI/服务端路由，当前不可用",
        ),
    )
}
