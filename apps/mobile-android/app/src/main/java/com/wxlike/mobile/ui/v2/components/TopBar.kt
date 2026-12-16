package com.wxlike.mobile.ui.v2.components

// 由 WxComponents.kt 按组件类型拆分（issue #528 Batch C3）；同包顶层声明，签名/可见性不变。

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxType

/* ------------------------------------------------------------------ 顶部栏 */

/**
 * 顶部栏图标按钮。
 * 注意：[onClick] 必须放在最后一位（尾 lambda 与 [size] 参数容易冲突）。
 */
@Composable
fun WxIconBtn(
    icon: ImageVector,
    contentDescription: String?,
    tint: Color = WxColor.ink,
    size: Dp = 22.dp,
    onClick: () -> Unit,
) {
    Box(
        modifier = Modifier
            .size(36.dp)
            .clip(CircleShape)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = contentDescription, tint = tint, modifier = Modifier.size(size))
    }
}

/**
 * 二级页顶部栏（v3）：44dp、标题 17sp SemiBold 居中、24dp 返回、底部 1px #F0F0F0。
 *
 * @param bg 顶栏底色，默认 [WxColor.page]；[dark] 为深色底（白字）；[transparent] 透明且不画底分割线。
 */
@Composable
fun WxTopBar(
    title: String,
    subtitle: String? = null,
    onBack: (() -> Unit)? = null,
    transparent: Boolean = false,
    dark: Boolean = false,
    bg: Color = WxColor.page,
    actions: @Composable RowScope.() -> Unit = {},
) {
    val barBg = when {
        transparent -> Color.Transparent
        dark -> Color(0xFF111111)
        else -> bg
    }
    val fg = if (dark) Color.White else WxColor.ink
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(WxDimen.navHeight)
            .background(barBg),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.width(40.dp), contentAlignment = Alignment.CenterStart) {
                if (onBack != null) {
                    WxIconBtn(
                        icon = WxIcons.Nav.Back,
                        contentDescription = "返回",
                        onClick = onBack,
                        tint = fg,
                        size = 24.dp,
                    )
                }
            }
            Spacer(Modifier.weight(1f))
            Row(
                modifier = Modifier.width(96.dp),
                horizontalArrangement = Arrangement.End,
                verticalAlignment = Alignment.CenterVertically,
                content = actions,
            )
        }
        // 居中标题（覆盖在左右动作区之上，保证视觉居中）
        Column(
            modifier = Modifier.align(Alignment.Center).padding(horizontal = 84.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                title,
                style = WxType.navTitle.copy(color = fg),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (subtitle != null) {
                Text(
                    subtitle,
                    style = WxType.navSub.copy(color = fg.copy(alpha = 0.6f)),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (!transparent) {
            Box(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .height(1.dp)
                    .background(WxColor.hair),
            )
        }
    }
}

/**
 * 一级 Tab 页顶部栏（v3）：44dp、标题居中、无返回。
 *
 * @param leading 标题左侧槽位（如 01 聊天列表的「••」），默认 null；右侧为 [actions]。
 */
@Composable
fun WxHomeTopBar(
    title: String,
    leading: @Composable (() -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit = {},
) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(WxDimen.navHeight)
            .background(WxColor.page),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(start = WxDimen.pagePad, end = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (leading != null) {
                leading()
            } else {
                Spacer(Modifier.width(40.dp))
            }
            Spacer(Modifier.weight(1f))
            Row(
                verticalAlignment = Alignment.CenterVertically,
                content = actions,
            )
        }
        Text(
            title,
            style = WxType.navTitle,
            modifier = Modifier.align(Alignment.Center),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Box(
            Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .height(1.dp)
                .background(WxColor.hair),
        )
    }
}
