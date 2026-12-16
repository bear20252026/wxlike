package com.wxlike.mobile.ui.v2.components

// 由 WxComponents.kt 按组件类型拆分（issue #528 Batch C3）；同包顶层声明，签名/可见性不变。

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxType

/* ------------------------------------------------------------------ 列表单元 */

/**
 * 设置 / 功能列表项（v3）：默认 49dp 行高、16dp 左右内边距、24dp 图标或 40dp 方块、
 * 16dp #C9C9C9 chevron、分割线可 inset。
 *
 * 注意：[trailing] 是可空 lambda，不能直接传 `Row(content = ...)`；用 `trailing = { ... }`。
 *
 * @param height 行最小高度，默认 [WxDimen.cellHeight]；带 [sublabel] 时可向下生长。
 * @param inset  是否使用 16dp 左右内边距与 inset 分割线（false 时贴边）。
 */
@Composable
fun WxCell(
    label: String,
    sublabel: String? = null,
    badge: String? = null,
    icon: (@Composable () -> Unit)? = null,
    trailing: (@Composable RowScope.() -> Unit)? = null,
    showChevron: Boolean = true,
    border: Boolean = true,
    inset: Boolean = true,
    onClick: (() -> Unit)? = null,
    titleStyle: TextStyle = WxType.rowTitle,
    bg: Color = WxColor.card,
    height: Dp = WxDimen.cellHeight,
    /** 左右内边距（03 实测 18dp、多数页 16dp） */
    hPad: Dp = WxDimen.cellHPad,
    /** 图标 → 文案间距（03 实测 14dp） */
    iconGap: Dp = 12.dp,
) {
    Column(Modifier.fillMaxWidth().background(bg)) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .defaultMinSize(minHeight = height)
                .clickable(enabled = onClick != null) { onClick?.invoke() }
                .padding(horizontal = if (inset) hPad else 0.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (icon != null) {
                Box(Modifier.padding(end = iconGap)) { icon() }
            }
            Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        label,
                        style = titleStyle,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (badge != null) {
                        Spacer(Modifier.width(6.dp))
                        WxBadge(badge, small = true)
                    }
                }
                if (sublabel != null) {
                    Text(
                        sublabel,
                        style = WxType.rowSub,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(top = 2.dp),
                    )
                }
            }
            if (trailing != null) {
                Row(verticalAlignment = Alignment.CenterVertically) { trailing() }
            }
            if (showChevron) {
                Spacer(Modifier.width(6.dp))
                Icon(
                    WxIcons.Common.ChevronRight,
                    contentDescription = null,
                    tint = WxColor.ink4,
                    modifier = Modifier.size(WxDimen.chevron),
                )
            }
        }
        if (border) WxDivider(insetStart = if (inset) hPad else 0.dp)
    }
}

@Composable
fun WxDivider(insetStart: Dp = 0.dp, color: Color = WxColor.hair) {
    Box(
        Modifier
            .fillMaxWidth()
            .padding(start = insetStart)
            .height(1.dp)
            .background(color),
    )
}

/**
 * 卡内分组标题（v3）：左 16dp、上 14dp、下 6dp，13sp [WxColor.section]，不大写、不加字距。
 */
@Composable
fun WxSectionLabel(text: String, trailing: String? = null) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = WxDimen.pagePad, end = WxDimen.pagePad, top = 14.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, style = WxType.section, modifier = Modifier.weight(1f))
        if (trailing != null) Text(trailing, style = WxType.caption)
    }
}

/** 页面级分组标题带（v3）：满宽 31dp、[WxColor.page] 底、13sp section、左 16dp、垂直居中。 */
@Composable
fun WxSectionBand(text: String, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(WxDimen.sectionBand)
            .background(WxColor.page)
            .padding(horizontal = WxDimen.pagePad),
        contentAlignment = Alignment.CenterStart,
    ) {
        Text(text, style = WxType.section)
    }
}
