package com.wxlike.mobile.ui.v2.pages.status

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 「我的状态」入口（B-2 从 拆分前的合集文件 拆出）。
 * 导航语义不变：返回键走 [WxNav.pop]；WxPage.STATUS 路由仍由 WxNav 分发到本函数。
 */
@Composable
fun StatusPage(nav: WxNav) {
    val state = remember { statusPageUiState() }
    StatusPageScaffold(state = state, onBack = { nav.pop() })
}
