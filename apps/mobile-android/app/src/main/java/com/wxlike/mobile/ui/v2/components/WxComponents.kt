package com.wxlike.mobile.ui.v2.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxBrand
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType

/** 页面里的轻提示（"已复制""演示数据"等）。由 WxApp 在最外层注入。 */
val LocalWxToast = compositionLocalOf<(String) -> Unit> { {} }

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

/* ------------------------------------------------------------------ 搜索 */

/** 只读搜索入口（旧页面使用）：白底 34dp、圆角 8dp、居中放大镜 + 提示。 */
@Composable
fun WxSearchBar(
    hint: String = "搜索",
    onClick: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(34.dp)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(WxColor.card)
            .clickable(enabled = onClick != null) { onClick?.invoke() },
        contentAlignment = Alignment.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(WxIcons.Nav.Search, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(15.dp))
            Spacer(Modifier.width(6.dp))
            Text(hint, style = TextStyle(fontSize = 13.sp, color = WxColor.ink3))
        }
    }
}

/** 可输入的搜索框（搜索页用） */
@Composable
fun WxSearchInput(
    value: String,
    onValueChange: (String) -> Unit,
    hint: String = "搜索",
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(34.dp)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(WxColor.card),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Spacer(Modifier.width(10.dp))
        Icon(WxIcons.Nav.Search, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(15.dp))
        Spacer(Modifier.width(6.dp))
        WxTextField(
            value = value,
            onValueChange = onValueChange,
            placeholder = hint,
            modifier = Modifier.weight(1f),
            textStyle = TextStyle(fontSize = 14.sp, color = WxColor.ink),
        )
        Spacer(Modifier.width(10.dp))
    }
}

/**
 * 搜索字段（v3）：白底圆角 8dp，居中放大镜 + [hint]，可选右侧 [trailing]（如相机图标）。
 */
@Composable
fun WxSearchField(
    hint: String = "搜索",
    height: Dp = 34.dp,
    trailing: @Composable (() -> Unit)? = null,
    onClick: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(height)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(WxColor.card)
            .clickable(enabled = onClick != null) { onClick?.invoke() },
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Icon(WxIcons.Nav.Search, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(15.dp))
            Spacer(Modifier.width(6.dp))
            Text(hint, style = TextStyle(fontSize = 13.sp, color = WxColor.ink3))
            if (trailing != null) {
                Spacer(Modifier.weight(1f))
                trailing()
            }
        }
    }
}

@Composable
fun WxTextField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String = "",
    modifier: Modifier = Modifier,
    textStyle: TextStyle = WxType.body,
    singleLine: Boolean = true,
    keyboardType: KeyboardType = KeyboardType.Text,
) {
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        singleLine = singleLine,
        textStyle = textStyle,
        cursorBrush = SolidColor(WxColor.green),
        keyboardOptions = KeyboardOptions(keyboardType = keyboardType),
        modifier = modifier,
        decorationBox = { inner ->
            Box(contentAlignment = Alignment.CenterStart) {
                if (value.isEmpty()) {
                    Text(placeholder, style = textStyle.copy(color = WxColor.ink4), maxLines = 1)
                }
                inner()
            }
        },
    )
}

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

/* ------------------------------------------------------------------ 状态控件 */

@Composable
fun WxSwitch(checked: Boolean, onCheckedChange: (Boolean) -> Unit) {
    Switch(
        checked = checked,
        onCheckedChange = onCheckedChange,
        colors = SwitchDefaults.colors(
            checkedThumbColor = Color.White,
            checkedTrackColor = WxColor.green,
            checkedBorderColor = WxColor.green,
            uncheckedThumbColor = Color.White,
            uncheckedTrackColor = Color(0xFFDDDDDD),
            uncheckedBorderColor = Color(0xFFDDDDDD),
        ),
    )
}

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

/* ------------------------------------------------------------------ 底部 Tab */

private data class WxTabSpec(
    val page: WxPage,
    val label: String,
    val icon: ImageVector,
    val iconActive: ImageVector = icon,
)

/**
 * 第一个 Tab 的品牌双气泡（设计稿 01/03 底部实测，dp=px×0.6）：
 * 组框 43×23dp —— 主气泡 x0–19.8 / y3–21（19.8×18，含左下小尾巴）、圆角 5dp；
 * 红气泡为 25.8×13.8 的胶囊 x16.8–42 / y3–16.8（圆角 6.9dp），内嵌三个白点。
 * 选中：主气泡绿色实心；未选中：黑色 1.5dp 描边。红气泡两种状态都实心红。
 */
@Composable
private fun WxBrandBubble(selected: Boolean, modifier: Modifier = Modifier) {
    val main = if (selected) WxColor.green else WxColor.ink
    Canvas(modifier) {
        // 设计稿 43dp 宽 → 换算系数（宽高比固定 43:23）
        val u = size.width / 43f
        val stroke = 1.5f * u
        val mainTopLeft = Offset(0f, 3f * u)
        val mainSize = Size(19.8f * u, 18f * u)
        val mainRadius = CornerRadius(5f * u, 5f * u)
        if (selected) {
            drawRoundRect(color = main, topLeft = mainTopLeft, size = mainSize, cornerRadius = mainRadius)
        } else {
            drawRoundRect(
                color = main,
                topLeft = mainTopLeft,
                size = mainSize,
                cornerRadius = mainRadius,
                style = Stroke(width = stroke),
            )
        }
        // 主气泡左下小尾巴
        val tail = Path().apply {
            moveTo(1.6f * u, 19.6f * u)
            lineTo(0.6f * u, 23f * u)
            lineTo(7.4f * u, 20.4f * u)
            close()
        }
        if (selected) drawPath(tail, main) else drawPath(tail, main, style = Stroke(width = stroke))
        // 红色胶囊副气泡（三个白点）
        drawRoundRect(
            color = WxColor.red,
            topLeft = Offset(16.8f * u, 3f * u),
            size = Size(25.2f * u, 13.8f * u),
            cornerRadius = CornerRadius(6.9f * u, 6.9f * u),
        )
        listOf(25.4f, 29.4f, 33.4f).forEach { dx ->
            drawCircle(Color.White, radius = 1.05f * u, center = Offset(dx * u, 9.9f * u))
        }
    }
}

/**
 * 底部 Tab 栏（v3，设计稿实测）：背景 #F6F6F6、顶部 1px #E8E8E8、栏高 49dp、图标 23–24dp、标签 12sp；
 * 未选中黑色描边图标 + 黑字，选中绿色（发现为绿圆白针、我为实心人形）+ 绿字。第一个 Tab 为 Canvas 品牌双气泡（43×23dp）。
 */
@Composable
fun WxTabBar(
    active: WxPage,
    onSelect: (WxPage) -> Unit,
    chatBadge: Int = 0,
    discoverDot: Boolean = true,
) {
    val tabs = listOf(
        WxTabSpec(WxPage.CHATS, WxBrand.tabChat, WxIcons.Tab.Me),
        WxTabSpec(WxPage.CONTACTS, WxBrand.tabContacts, WxIcons.Tab.Contacts, WxIcons.Tab.ContactsActive),
        WxTabSpec(WxPage.DISCOVER, WxBrand.tabDiscover, WxIcons.Tab.Discover, WxIcons.Tab.DiscoverActive),
        WxTabSpec(WxPage.ME, WxBrand.tabMe, WxIcons.Tab.Me, WxIcons.Tab.MeActive),
    )
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.tabBg)
            .navigationBarsPadding(),
    ) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(WxColor.tabHair))
        Row(Modifier.fillMaxWidth().height(WxDimen.tabBarHeight)) {
            tabs.forEach { tab ->
                val selected = tab.page == active
                val tint = if (selected) WxColor.green else WxColor.ink
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxSize()
                        .clickable { onSelect(tab.page) },
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Spacer(Modifier.height(6.dp))
                    Box(
                        modifier = Modifier.height(23.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        when {
                            // 微信：品牌双气泡（含红色未读气泡），实测 43×23dp
                            tab.page == WxPage.CHATS -> {
                                WxBrandBubble(selected = selected, modifier = Modifier.size(width = 43.dp, height = 23.dp))
                                if (chatBadge > 0) {
                                    Box(Modifier.align(Alignment.TopEnd).offset(x = 6.dp, y = (-4).dp)) {
                                        WxBadge(chatBadge)
                                    }
                                }
                            }
                            // 发现选中：绿色实心圆底 + 白色指针（IC-03-16）
                            tab.page == WxPage.DISCOVER && selected -> {
                                Canvas(Modifier.size(22.dp)) {
                                    drawCircle(WxColor.green)
                                }
                                Icon(
                                    WxIcons.Tab.DiscoverActive,
                                    contentDescription = tab.label,
                                    tint = Color.White,
                                    modifier = Modifier.size(22.dp),
                                )
                            }
                            else -> {
                                Icon(
                                    if (selected) tab.iconActive else tab.icon,
                                    contentDescription = tab.label,
                                    tint = tint,
                                    modifier = Modifier.size(24.dp),
                                )
                                if (tab.page == WxPage.DISCOVER && discoverDot) {
                                    Box(Modifier.align(Alignment.TopEnd).offset(x = 2.dp, y = 0.dp)) {
                                        WxDot(size = 7.dp)
                                    }
                                }
                            }
                        }
                    }
                    Spacer(Modifier.height(3.dp))
                    Text(
                        tab.label,
                        style = WxType.tab.copy(
                            fontSize = 12.sp,
                            color = tint,
                            fontWeight = if (selected) FontWeight.Medium else FontWeight.Normal,
                        ),
                    )
                }
            }
        }
    }
}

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

/** 页面占位：子代理实现页面时必须替换掉，最终产物里不允许出现。 */
@Composable
fun WxStubPage(title: String) {
    WxScreen {
        WxHomeTopBar(title)
        WxEmpty(title = "页面构建中", desc = "UI v3 占位（WxStubPage），不应出现在最终包内。")
    }
}
