package com.wxlike.mobile.ui.v2.pages.cards

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 「卡包」入口（B-2 从 拆分前的合集文件 拆出）。
 * 导航语义不变：返回键走 [WxNav.pop]；WxPage.CARDS 路由仍由 WxNav 分发到本函数。
 */
@Composable
fun CardsPage(nav: WxNav) {
    val state = remember { cardsPageUiState() }
    CardsPageScaffold(state = state, onBack = { nav.pop() })
}
