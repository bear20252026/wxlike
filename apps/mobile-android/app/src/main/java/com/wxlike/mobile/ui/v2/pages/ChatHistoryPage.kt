package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 聊天记录管理（WxPage.CHAT_HISTORY 路由）：BLOCKED。
 * 聊天记录导入/导出/清空/迁移无 FFI 方法与服务端路由，CoreRepository 也无本地 DB 清理入口；
 * 不弹伪造的“已清空”成功对话框。
 */
@Composable
fun ChatHistoryPage(nav: WxNav) {
    WxBlockedScreen(
        title = "聊天记录管理",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 history.manage.* 方法（导入/导出/清空/迁移均未导出）；服务端无路由；CoreRepository 无本地消息库清理方法。",
        detail = "当前版本不执行无通道的清空/导出，也不提示伪造成功。",
        blockedRows = listOf(
            "清空聊天记录" to "清空缺 FFI history.clear 与本地仓库方法，当前不可用",
            "导出聊天记录" to "导出缺 FFI history.export 与文件平面，当前不可用",
            "聊天记录迁移" to "迁移缺 FFI history.migrate 与服务端路由，当前不可用",
        ),
    )
}
