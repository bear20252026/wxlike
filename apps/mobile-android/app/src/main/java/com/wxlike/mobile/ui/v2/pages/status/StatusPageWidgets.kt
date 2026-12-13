package com.wxlike.mobile.ui.v2.pages.status

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.pages.WxBlockedScreen

/**
 * 「我的状态」页骨架：复用公共 [WxBlockedScreen] 渲染缺失层说明与只读阻塞行。
 * 本文件只放 Composable 子组件，状态与文案来自 [StatusPageUiState]。
 */
@Composable
internal fun StatusPageScaffold(
    state: StatusPageUiState,
    onBack: () -> Unit,
) {
    WxBlockedScreen(
        title = state.title,
        onBack = onBack,
        missingLayer = state.missingLayer,
        detail = state.detail,
        blockedRows = state.blockedRows,
    )
}
