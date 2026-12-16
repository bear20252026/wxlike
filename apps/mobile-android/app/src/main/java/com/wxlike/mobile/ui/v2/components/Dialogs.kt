package com.wxlike.mobile.ui.v2.components

// 由 WxComponents.kt 按组件类型拆分（issue #528 Batch C3）；同包顶层声明，签名/可见性不变。

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen

/** 页面里的轻提示（"已复制""演示数据"等）。由 WxApp 在最外层注入。 */
val LocalWxToast = compositionLocalOf<(String) -> Unit> { {} }

/* ------------------------------------------------------------------ 浮层 */

/** 轻提示（居中偏下），message 为 null 时不渲染。 */
@Composable
fun WxToastHost(message: String?) {
    if (message == null) return
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
        Box(
            Modifier
                .padding(bottom = 140.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(Color(0xCC1A1A1A))
                .padding(horizontal = 16.dp, vertical = 10.dp),
        ) {
            Text(message, color = Color.White, fontSize = 13.sp)
        }
    }
}

/** 底部弹出面板（首页「+」、发送工具、更多操作）。 */
@Composable
fun WxSheet(
    visible: Boolean,
    onDismiss: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    if (!visible) return
    Box(Modifier.fillMaxSize()) {
        Box(
            Modifier
                .fillMaxSize()
                .background(WxColor.mask)
                .clickable(
                    interactionSource = MutableInteractionSource(),
                    indication = null,
                    onClick = onDismiss,
                ),
        )
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .heightIn(max = 620.dp)
                .clip(RoundedCornerShape(topStart = WxDimen.radiusSheet, topEnd = WxDimen.radiusSheet))
                .background(WxColor.pageTint)
                .clickable(
                    interactionSource = MutableInteractionSource(),
                    indication = null,
                    onClick = {},
                )
                .navigationBarsPadding(),
            content = content,
        )
    }
}

/** 半透明遮罩层（自定义弹窗内容自己摆）。 */
@Composable
fun WxScrim(onDismiss: () -> Unit, content: @Composable BoxScope.() -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(WxColor.mask)
            .clickable(interactionSource = MutableInteractionSource(), indication = null, onClick = onDismiss),
        contentAlignment = Alignment.Center,
    ) {
        content()
    }
}
