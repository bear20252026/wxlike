package com.wxlike.mobile.ui.v2.components

// 由 WxComponents.kt 按组件类型拆分（issue #528 Batch C3）；同包顶层声明，签名/可见性不变。

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen

/* ------------------------------------------------------------------ 头像 / 徽标 / 图标块 */

/**
 * 头像（v3）：纯 [WxColor.placeholder] 灰块，无渐变、无首字母；radius 默认 6dp，badge 保留。
 * [name] 仅为兼容旧调用签名保留，v3 不再渲染。
 */
@Composable
fun WxAvatar(
    name: String = "",
    size: Dp = WxDimen.avatar,
    radius: Dp = WxDimen.radiusSm,
    online: Boolean = false,
    badge: Int? = null,
    modifier: Modifier = Modifier,
) {
    Box(modifier.size(size)) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .clip(RoundedCornerShape(radius))
                .background(WxColor.placeholder),
        )
        if (online) {
            Box(
                Modifier
                    .align(Alignment.BottomEnd)
                    .offset(x = 1.dp, y = 1.dp)
                    .size(9.dp)
                    .clip(CircleShape)
                    .background(WxColor.green)
                    .border(1.5.dp, WxColor.white, CircleShape),
            )
        }
        if (badge != null && badge > 0) {
            Box(Modifier.align(Alignment.TopEnd).offset(x = 7.dp, y = (-7).dp)) { WxBadge(badge) }
        }
    }
}

@Composable
fun WxBadge(count: Int, modifier: Modifier = Modifier) {
    WxBadge(if (count > 99) "99+" else count.toString(), modifier = modifier)
}

@Composable
fun WxBadge(text: String, small: Boolean = false, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .defaultMinSize(minWidth = if (small) 14.dp else 17.dp, minHeight = if (small) 14.dp else 17.dp)
            .clip(CircleShape)
            .background(if (small) WxColor.red.copy(alpha = 0.12f) else WxColor.red)
            .padding(horizontal = if (small) 4.dp else 5.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text,
            color = if (small) WxColor.red else Color.White,
            fontSize = if (small) 9.sp else 10.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
        )
    }
}

@Composable
fun WxDot(color: Color = WxColor.red, size: Dp = 8.dp) {
    Box(Modifier.size(size).clip(CircleShape).background(color))
}

/** 彩色圆角图标块（旧页面功能入口使用）：纯色底 + 白色字形，v3 不再使用渐变。 */
@Composable
fun WxTile(
    icon: ImageVector,
    color: Color,
    size: Dp = 30.dp,
    iconSize: Dp = 17.dp,
    radius: Dp = 8.dp,
) {
    Box(
        modifier = Modifier
            .size(size)
            .clip(RoundedCornerShape(radius))
            .background(color),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = null, tint = Color.White, modifier = Modifier.size(iconSize))
    }
}

/** 实心圆角图标方块（v3）：[bg] 底色 + 白色线性字形，默认 40dp / 8dp 圆角。 */
@Composable
fun WxIconSquare(
    icon: ImageVector,
    bg: Color,
    size: Dp = WxDimen.iconSquare,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .size(size)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(bg),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = null, tint = Color.White, modifier = Modifier.size(size * 0.55f))
    }
}

/** 彩色线性图标（v3）：默认 24dp、[WxColor.ink] 描边。 */
@Composable
fun WxLineIcon(
    icon: ImageVector,
    tint: Color = WxColor.ink,
    size: Dp = WxDimen.icon,
    modifier: Modifier = Modifier,
) {
    Icon(icon, contentDescription = null, tint = tint, modifier = modifier.size(size))
}

/**
 * 离线图片占位（v3）：统一为 [WxColor.placeholder] 纯灰块，忽略 [seed]，不加载任何网络图。
 * [label] 可选居中文字（用于封面占位说明）。
 */
@Composable
fun WxPhoto(
    seed: Int,
    modifier: Modifier = Modifier,
    corner: Dp = 4.dp,
    label: String? = null,
) {
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(corner))
            .background(WxColor.placeholder),
        contentAlignment = Alignment.Center,
    ) {
        if (label != null) {
            Text(label, color = Color.White.copy(alpha = 0.9f), fontSize = 11.sp)
        }
    }
}

/**
 * 灰块占位（文档 §4.7 的 `WxPlaceholder`，此前只有文档没有实现）。
 * 规则：任何第三方图片/插画/二维码一律用本组件占位，颜色统一 `#CED4DA`。
 */
@Composable
fun WxPlaceholder(
    modifier: Modifier = Modifier,
    corner: Dp = 8.dp,
    label: String? = null,
) {
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(corner))
            .background(WxColor.placeholder),
        contentAlignment = Alignment.Center,
    ) {
        if (label != null) {
            Text(label, color = Color.White.copy(alpha = 0.9f), fontSize = 12.sp)
        }
    }
}
