package com.wxlike.mobile.ui.v2.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor

/**
 * v4 二级页设置类共享控件库（ui-v4-spec.md 第 1/3 节，400×890dp 画布）。
 *
 * 所有尺寸均为本文件 private 常量，页面代理只许调用、不许在页面里写字面尺寸或裸色值。
 * 导航栏总高 94.7dp = 状态栏 46.7dp（由 [WxScreen] 的 statusBarsPadding 提供）+ 本栏 48dp。
 */

/* ---------------- 尺寸常量（spec 第 1 节实测） ---------------- */

private val NAV_BAR_H = 48.dp            // 导航栏内容行高（不含状态栏）
private val NAV_BACK_ICON = 20.dp         // 返回 chevron 描边尺寸
private val NAV_SIDE_PAD = 16.dp          // 导航栏左右边距
private val NAV_RIGHT_ICON = 22.dp        // 右侧图标区基准尺寸（调用方图标用）
private val NAV_UNREAD_W = 46.dp          // 未读胶囊宽
private val NAV_UNREAD_H = 22.dp           // 未读胶囊高
private val GROUP_GAP = 8.dp              // 分组上下页面底色间隔
private val ROW_H = 56.dp                 // 设置行高
private val ROW_H_PAD = 16.dp             // 行左右内边距 / divider 左缩进
private val ROW_CHEVRON_W = 8.dp          // chevron 宽
private val ROW_CHEVRON_H = 14.dp         // chevron 高
private val SW_W = 51.dp                  // 开关宽
private val SW_H = 31.dp                  // 开关高（轨道圆角 = 半高 15.5dp）
private val SW_THUMB = 27.dp              // 滑块直径
private val SW_THUMB_ON_START = 22.dp     // 开态滑块起始 x（51-27-2）
private val SW_THUMB_OFF_START = 2.dp     // 关态滑块起始 x
private val BTN_H = 32.dp                 // 主按钮高
private val BTN_RADIUS = 4.dp             // 主按钮圆角
private val BTN_H_PAD = 16.dp             // 主按钮左右内边距
private val FOOTER_LINE_H = 18.2.sp       // 页脚 13sp × 1.4 行高

/**
 * v4 二级页导航栏：48dp 行、标题 17sp SemiBold #191919 居中、返回 20dp chevron 左 16dp、
 * 右侧 [right] 图标槽（图标基准 22dp）；[unread] 非空时在标题旁渲染 46×22dp #EDEDED 胶囊（13sp）。
 *
 * 置于 [WxScreen] 内使用（状态栏 inset 由 WxScreen 处理）。
 */
@Composable
fun WxNavBar(
    title: String,
    onBack: () -> Unit,
    right: @Composable RowScope.() -> Unit = {},
    unread: String? = null,
    unreadOnLeft: Boolean = false,
    titleTrailing: (@Composable () -> Unit)? = null,
) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(NAV_BAR_H)
            .background(WxColor.pageBg),
    ) {
        // 返回：视觉图标左缘 16dp，热区 32dp
        Box(
            modifier = Modifier
                .align(Alignment.CenterStart)
                .padding(start = NAV_SIDE_PAD)
                .size(32.dp)
                .clip(CircleShape)
                .clickable(onClick = onBack),
            contentAlignment = Alignment.CenterStart,
        ) {
            Icon(
                WxIconsV4.Nav.ChevronLeft,
                contentDescription = "返回",
                tint = WxColor.ink,
                modifier = Modifier.size(NAV_BACK_ICON),
            )
        }

        // 左侧未读胶囊（稿面 17/04：紧贴返回右侧，46×22dp）
        if (unread != null && unreadOnLeft) {
            Box(
                modifier = Modifier
                    .align(Alignment.CenterStart)
                    .padding(start = 32.dp)
                    .size(width = NAV_UNREAD_W, height = NAV_UNREAD_H)
                    .clip(RoundedCornerShape(NAV_UNREAD_H / 2))
                    .background(WxColor.pillBg),
                contentAlignment = Alignment.Center,
            ) {
                Text(text = unread, fontSize = 13.sp, color = WxColor.ink, maxLines = 1)
            }
        }

        // 右侧图标区
        Row(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = NAV_SIDE_PAD),
            verticalAlignment = Alignment.CenterVertically,
            content = right,
        )

        // 居中标题 + 未读胶囊（左右留 84dp 避免与返回/右侧重叠）
        Row(
            modifier = Modifier
                .align(Alignment.Center)
                .padding(horizontal = 84.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Text(
                text = title,
                style = TextStyle(
                    fontSize = 17.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = WxColor.ink,
                ),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (titleTrailing != null) {
                Spacer(Modifier.width(4.dp))
                titleTrailing()
            }
            if (unread != null && !unreadOnLeft) {
                Spacer(Modifier.width(6.dp))
                Box(
                    modifier = Modifier
                        .size(width = NAV_UNREAD_W, height = NAV_UNREAD_H)
                        .clip(RoundedCornerShape(NAV_UNREAD_H / 2))
                        .background(WxColor.pillBg),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = unread,
                        fontSize = 13.sp,
                        color = WxColor.ink,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}

/**
 * 通栏白卡分组：左右通栏无边距，顶部 [gapTop]（默认 8dp）页面底色间隔；
 * 卡片之间的 8dp 间隔由下一组的 top gap 提供。组内分割线由 [WxSettingsRow] 统一绘制。
 */
@Composable
fun WxSettingsGroup(
    gapTop: Dp = GROUP_GAP,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = gapTop),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .background(WxColor.card),
            content = content,
        )
    }
}

/**
 * 设置行：高 56dp、左 16dp；主文案 17sp #191919，右侧 [value] 17sp [WxColor.value]；
 * [chevron] 为 8×14dp #B2B2B2、右距 16dp（有 value 时 value 右缘距屏 32dp）；
 * [trailing] 为自定义尾槽（如 [WxSwitch]），渲染在 value 与 chevron 之间；
 * [onClick] 为 null 时整行只读（不响应点击）。
 *
 * 分割线：1px [WxColor.divider]、左缩进 16dp，由本行统一绘制；最后一行传 [showDivider] = false。
 */
@Composable
fun WxSettingsRow(
    label: String,
    value: String? = null,
    chevron: Boolean = true,
    labelSize: TextUnit = 17.sp,
    valueColor: Color = WxColor.value,
    onClick: (() -> Unit)? = null,
    trailing: (@Composable RowScope.() -> Unit)? = null,
    showDivider: Boolean = true,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.card),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(ROW_H)
                .clickable(enabled = onClick != null) { onClick?.invoke() }
                .padding(start = ROW_H_PAD, end = ROW_H_PAD),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = label,
                fontSize = labelSize,
                color = WxColor.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (value != null) {
                Text(
                    text = value,
                    fontSize = 17.sp,
                    color = valueColor,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (chevron) Spacer(Modifier.width(8.dp))
            }
            if (trailing != null) {
                Row(verticalAlignment = Alignment.CenterVertically) { trailing() }
            }
            if (chevron) {
                Spacer(Modifier.width(8.dp))
                Icon(
                    WxIcons.Common.ChevronRight,
                    contentDescription = null,
                    tint = WxColor.chevron,
                    modifier = Modifier.size(width = ROW_CHEVRON_W, height = ROW_CHEVRON_H),
                )
            }
        }
        if (showDivider) {
            WxDivider(insetStart = ROW_H_PAD, color = WxColor.divider)
        }
    }
}

/**
 * 开关：51×31dp、轨道圆角 15.5dp、滑块 27dp 白；开态轨道 [WxColor.switchOn]，
 * 关态轨道 [WxColor.switchOff]（滑块带阴影）；[enabled] = false 时整组 38% 透明。
 * [onCheckedChange] 为 null 表示只读演示态（不响应点击）。
 */
@Composable
fun WxSwitch(
    checked: Boolean,
    onCheckedChange: ((Boolean) -> Unit)? = null,
    enabled: Boolean = true,
) {
    val interactive = onCheckedChange != null && enabled
    Box(
        modifier = Modifier
            .size(width = SW_W, height = SW_H)
            .alpha(if (enabled) 1f else 0.38f)
            .clip(RoundedCornerShape(SW_H / 2))
            .background(if (checked) WxColor.switchOn else WxColor.switchOff)
            .clickable(enabled = interactive) { onCheckedChange?.invoke(!checked) },
        contentAlignment = Alignment.CenterStart,
    ) {
        Box(
            modifier = Modifier
                .padding(start = if (checked) SW_THUMB_ON_START else SW_THUMB_OFF_START)
                .size(SW_THUMB)
                .shadow(1.dp, CircleShape)
                .clip(CircleShape)
                .background(WxColor.white),
        )
    }
}

/** 主操作按钮风格：绿主按钮 / 灰次级 / 红危险。 */
enum class WxActionStyle { Green, Secondary, Danger }

/**
 * 操作按钮：高 32dp、圆角 4dp、左右内边距 16dp、字 15sp。
 * Green：底 [WxColor.switchOn] 白字；Secondary：底 [WxColor.field] 字 [WxColor.link]；
 * Danger：底 [WxColor.red] 白字；[enabled] = false 时 40% 透明且不可点。
 */
@Composable
fun WxActionButton(
    text: String,
    style: WxActionStyle = WxActionStyle.Green,
    enabled: Boolean = true,
    width: Dp? = null,
    onClick: () -> Unit,
) {
    val bg = when (style) {
        WxActionStyle.Green -> WxColor.switchOn
        WxActionStyle.Secondary -> WxColor.field
        WxActionStyle.Danger -> WxColor.red
    }
    val fg = when (style) {
        WxActionStyle.Secondary -> WxColor.link
        else -> WxColor.white
    }
    Box(
        modifier = Modifier
            .then(if (width != null) Modifier.width(width) else Modifier)
            .height(BTN_H)
            .clip(RoundedCornerShape(BTN_RADIUS))
            .background(bg)
            .alpha(if (enabled) 1f else 0.4f)
            .clickable(enabled = enabled, onClick = onClick)
            // 固定宽度时由 contentAlignment 居中，避免 16dp 内边距把两字文案挤出裁剪；
            // width=null（默认）保持原 wrap-content + 16dp 内边距，其余页面零变化。
            .padding(horizontal = if (width != null) 0.dp else BTN_H_PAD),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            fontSize = 15.sp,
            color = fg,
            maxLines = 1,
        )
    }
}

/** 页脚说明：13sp [WxColor.value]、行高 1.4、左右 16dp；[modifier] 可追加布局约束。 */
@Composable
fun WxFooterNote(
    text: String,
    modifier: Modifier = Modifier,
) {
    Text(
        text = text,
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = ROW_H_PAD),
        style = TextStyle(
            fontSize = 13.sp,
            color = WxColor.value,
            lineHeight = FOOTER_LINE_H,
        ),
    )
}
