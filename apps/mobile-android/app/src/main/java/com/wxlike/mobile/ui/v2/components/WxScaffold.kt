package com.wxlike.mobile.ui.v2.components

// 由 WxComponents.kt 按组件类型拆分（issue #528 Batch C3）；同包顶层声明，签名/可见性不变。

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen

/* ------------------------------------------------------------------ 骨架 */

@Composable
fun WxScreen(
    bg: Color = WxColor.page,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = modifier
            .fillMaxSize()
            .background(bg)
            .statusBarsPadding(),
        content = content,
    )
}

/** 深色页面（全屏视频通话 / 扫一扫 / 短视频）。 */
@Composable
fun WxDarkScreen(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    WxScreen(bg = Color(0xFF111111), modifier = modifier, content = content)
}

/** 白色分组卡片容器（旧页面使用，等价于满宽白卡）。 */
@Composable
fun WxCardGroup(content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth().background(WxColor.card), content = content)
}

/**
 * 白卡容器（v3）：横向外距 8dp、圆角 8dp、白底；卡间距 10dp 由调用方在卡间放 Spacer(10dp)。
 */
@Composable
fun WxCard(
    modifier: Modifier = Modifier,
    radius: Dp = WxDimen.cardRadius,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = WxDimen.cardPad)
            .clip(RoundedCornerShape(radius))
            .background(WxColor.card),
        content = content,
    )
}

/** 页面占位：子代理实现页面时必须替换掉，最终产物里不允许出现。 */
@Composable
fun WxStubPage(title: String) {
    WxScreen {
        WxHomeTopBar(title)
        WxEmpty(title = "页面构建中", desc = "UI v3 占位（WxStubPage），不应出现在最终包内。")
    }
}
