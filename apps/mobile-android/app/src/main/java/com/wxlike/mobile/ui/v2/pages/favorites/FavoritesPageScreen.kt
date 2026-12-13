package com.wxlike.mobile.ui.v2.pages.favorites

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 「收藏」入口（B-2 从 拆分前的合集文件 拆出）。
 * 导航语义不变：返回键走 [WxNav.pop]；WxPage.FAVORITES 路由仍由 WxNav 分发到本函数。
 */
@Composable
fun FavoritesPage(nav: WxNav) {
    val state = remember { favoritesPageUiState() }
    FavoritesPageScaffold(state = state, onBack = { nav.pop() })
}
