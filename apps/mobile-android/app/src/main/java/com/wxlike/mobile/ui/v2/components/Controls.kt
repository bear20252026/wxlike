package com.wxlike.mobile.ui.v2.components

// 由 WxComponents.kt 按组件类型拆分（issue #528 Batch C3）；同包顶层声明，签名/可见性不变。

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxType

/** 绿色主按钮（v3）：44dp 高、8dp 圆角、16sp Medium 白字。 */
@Composable
fun WxPrimaryButton(
    text: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
    modifier: Modifier = Modifier,
    height: Dp = 44.dp,
    radius: Dp = 8.dp,
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(height)
            .clip(RoundedCornerShape(radius))
            .background(if (enabled) WxColor.green else WxColor.green.copy(alpha = 0.35f))
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, style = WxType.button)
    }
}

@Composable
fun WxOutlineButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    color: Color = WxColor.ink,
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(44.dp)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .border(0.5.dp, WxColor.hairStrong, RoundedCornerShape(WxDimen.cardRadius))
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, style = TextStyle(fontSize = 15.sp, color = color))
    }
}

/**
 * 状态条（v3 已停用）：保留同名同签名的空实现，确保其余未迁移页面仍可编译。
 * 能力状态统一改由「设置 → 关于与演示数据」出口呈现，页面顶部不再显示状态条。
 */
@Deprecated("v3 已移除顶部状态条，请勿在新页面调用")
@Composable
fun WxStateBanner(
    text: String,
    tone: WxBannerTone = WxBannerTone.Info,
    action: String? = null,
    onAction: (() -> Unit)? = null,
) {
    // no-op：v3 不渲染顶部状态条
}

enum class WxBannerTone { Info, Warn, Muted }

@Composable
fun WxEmpty(
    title: String,
    desc: String? = null,
    icon: ImageVector? = null,
) {
    Column(
        modifier = Modifier.fillMaxWidth().padding(vertical = 56.dp, horizontal = 32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (icon != null) Icon(icon, contentDescription = null, tint = WxColor.ink4, modifier = Modifier.size(40.dp))
        Text(title, style = WxType.rowTitleSm.copy(fontWeight = FontWeight.Medium), modifier = Modifier.padding(top = 12.dp))
        if (desc != null) {
            Text(
                desc,
                style = WxType.caption.copy(textAlign = TextAlign.Center, lineHeight = 16.sp),
                modifier = Modifier.padding(top = 6.dp),
            )
        }
    }
}
