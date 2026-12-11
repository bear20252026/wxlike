package com.wxlike.mobile.ui.v2.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxType

/**
 * WxLike v3 功能按钮库（1:1 对齐设计稿；全部带 pressed / disabled 视觉，无 ripple 光圈）。
 *
 * 与基础层 [WxComponents.kt] 同名组件区分：本文件统一使用 `V3` / 独立命名，
 * 页面组直接 `import com.wxlike.mobile.ui.v2.components.WxButtons.*`。
 *
 * 按压态：`WxColor.pressed`(#E9E9E9) 覆盖或 12% 黑罩；禁用态：整体 40% 透明度、不可点。
 */
object WxButtons {

    /**
     * 顶栏图标按钮（BT-01-01/02/03、BT-02-01/02、BT-03-11/12、BT-04-01、BT-05-15/16、
     * BT-08-01/02/03、BT-09-01/02、BT-10-01、BT-11-01）。
     * 36dp 热区、24dp 图标、按压 #E9E9E9 圆罩。
     */
    @Composable
    fun WxNavIconButton(
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
        icon: ImageVector = WxIcons.Nav.Back,
        iconTint: Color = WxColor.ink,
        iconSize: Dp = 24.dp,
        hotZone: Dp = 36.dp,
        enabled: Boolean = true,
        contentDescription: String? = null,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Box(
            modifier = modifier
                .size(hotZone)
                .clip(CircleShape)
                .background(if (pressed && enabled) WxColor.pressed else Color.Transparent)
                .clickable(
                    interactionSource = interaction,
                    indication = null,
                    enabled = enabled,
                    onClick = onClick,
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = contentDescription,
                tint = iconTint,
                modifier = Modifier.size(iconSize),
            )
        }
    }

    /**
     * 底部 Tab 项（BT-01-04~07、BT-02-11~14、BT-03-13~16、BT-04-11~14）。
     * 图标 24dp + 10sp 文案；未选中 ink，选中 green；品牌 Tab 用 [brand] 槽位（WxBrandIcons.WxTabChatIcon）。
     */
    @Composable
    fun WxTabBarItem(
        selected: Boolean,
        onClick: () -> Unit,
        label: String,
        modifier: Modifier = Modifier,
        icon: ImageVector? = null,
        activeIcon: ImageVector? = null,
        badge: Int = 0,
        enabled: Boolean = true,
        brand: (@Composable () -> Unit)? = null,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Column(
            modifier = modifier
                .height(WxDimen.tabBarHeight)
                .clip(RoundedCornerShape(0.dp))
                .background(if (pressed && enabled) WxColor.pressed else Color.Transparent)
                .clickable(
                    interactionSource = interaction,
                    indication = null,
                    enabled = enabled,
                    onClick = onClick,
                )
                .padding(vertical = 4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Box(contentAlignment = Alignment.TopEnd) {
                if (brand != null) {
                    brand()
                } else if (icon != null) {
                    Icon(
                        imageVector = if (selected && activeIcon != null) activeIcon else icon,
                        contentDescription = label,
                        tint = if (selected) WxColor.green else WxColor.ink,
                        modifier = Modifier.size(24.dp),
                    )
                }
                if (badge > 0) {
                    WxBrandIcons.WxUnreadBadge(count = badge, modifier = Modifier.align(Alignment.TopEnd))
                }
            }
            Spacer(Modifier.height(2.dp))
            Text(
                text = label,
                fontSize = 10.sp,
                color = if (selected) WxColor.green else WxColor.ink,
                fontWeight = if (selected) FontWeight.Medium else FontWeight.Normal,
            )
        }
    }

    /**
     * 描边胶囊按钮（BT-04-02 状态胶囊、BT-04-03 圆形「○」）。
     * 默认高 21dp（实测，覆盖旧 28dp）、1px #DCDCDC 描边；[round]=true 时为正圆。
     */
    @Composable
    fun WxPillButton(
        text: String,
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
        height: Dp = WxDimen.pill,
        enabled: Boolean = true,
        leadingIcon: ImageVector? = null,
        borderColor: Color = WxColor.pillBorder,
        textColor: Color = WxColor.ink,
        fontSize: androidx.compose.ui.unit.TextUnit = 13.sp,
        round: Boolean = false,
        /** 前缀图标尺寸（round 时默认 height×0.55；04 状态圆钮需 16dp） */
        leadingIconSize: Dp? = null,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        val radius = if (round) height / 2 else height / 2
        Row(
            modifier = modifier
                .height(height)
                .clip(RoundedCornerShape(radius))
                .background(if (pressed && enabled) WxColor.pressed else WxColor.card)
                .border(1.dp, borderColor, RoundedCornerShape(radius))
                .alpha(if (enabled) 1f else 0.4f)
                .clickable(
                    interactionSource = interaction,
                    indication = null,
                    enabled = enabled,
                    onClick = onClick,
                )
                .padding(horizontal = if (round) 0.dp else 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            if (leadingIcon != null) {
                Icon(
                    imageVector = leadingIcon,
                    contentDescription = null,
                    tint = textColor,
                    modifier = Modifier.size(leadingIconSize ?: if (round) height * 0.55f else 13.dp),
                )
            }
            if (text.isNotEmpty()) {
                if (leadingIcon != null) Spacer(Modifier.width(4.dp))
                Text(text = text, fontSize = fontSize, color = textColor)
            }
        }
    }

    /** 07 发表 / 私密发表 88dp 方形浅灰块（BT-07-03 / BT-07-04）。 */
    @Composable
    fun WxSquareActionTile(
        kind: WxActionKind,
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
        width: Dp = 88.dp,
        height: Dp = 88.dp,
        enabled: Boolean = true,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        val (icon, label) = when (kind) {
            WxActionKind.Publish -> WxIcons.Moments.Camera to "发表"
            WxActionKind.Private -> WxIcons.Moments.Lock to "私密发表"
        }
        Column(
            modifier = modifier
                .size(width, height)
                .clip(RoundedCornerShape(8.dp))
                .background(if (pressed && enabled) WxColor.pressed else WxColor.pageTint)
                .alpha(if (enabled) 1f else 0.4f)
                .clickable(
                    interactionSource = interaction,
                    indication = null,
                    enabled = enabled,
                    onClick = onClick,
                ),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            Icon(icon, contentDescription = label, tint = WxColor.tileInk, modifier = Modifier.size(24.dp))
            Spacer(Modifier.height(6.dp))
            Text(label, fontSize = 12.sp, color = WxColor.tileInk)
        }
    }

    /** 09「添加」按钮（BT-09-05）：#F2F2F2 底、6dp 圆角、13sp、内边距 16×7dp。 */
    @Composable
    fun WxAddButton(
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
        text: String = "添加",
        enabled: Boolean = true,
        height: Dp = 22.dp,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Box(
            modifier = modifier
                .clip(RoundedCornerShape(6.dp))
                .background(if (pressed && enabled) Color(0xFFE5E5E5) else Color(0xFFF2F2F2))
                .alpha(if (enabled) 1f else 0.4f)
                .clickable(
                    interactionSource = interaction,
                    indication = null,
                    enabled = enabled,
                    onClick = onClick,
                )
                .height(height)
                .padding(horizontal = 16.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(text = text, fontSize = 13.sp, color = WxColor.ink)
        }
    }

    /** 10「添加第1个作品」绿色主按钮（BT-10-02）：44dp 高、8dp 圆角、16sp Medium 白字。 */
    @Composable
    fun WxGreenButton(
        text: String,
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
        height: Dp = 44.dp,
        radius: Dp = 8.dp,
        enabled: Boolean = true,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Box(
            modifier = modifier
                .height(height)
                .clip(RoundedCornerShape(radius))
                .background(WxColor.green)
                .alpha(if (enabled) 1f else 0.4f)
                .clickable(
                    interactionSource = interaction,
                    indication = null,
                    enabled = enabled,
                    onClick = onClick,
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (pressed && enabled) {
                Box(Modifier.matchParentSize().background(Color.Black.copy(alpha = 0.12f)))
            }
            Text(text = text, fontSize = 16.sp, fontWeight = FontWeight.Medium, color = WxColor.white)
        }
    }

    /**
     * 搜索框（BT-06-03 38dp / BT-08-04 34dp / BT-09-03 32dp / BT-11-02 32dp）。
     * 白底 8dp 圆角、左放大镜 16dp、可选 [trailing]（如 08 相机）。
     */
    @Composable
    fun WxSearchFieldV3(
        value: String,
        onValueChange: (String) -> Unit,
        modifier: Modifier = Modifier,
        hint: String = "搜索",
        height: Dp = 34.dp,
        enabled: Boolean = true,
        trailing: (@Composable () -> Unit)? = null,
        bg: Color = WxColor.card,
        /** 设计稿里 06/09/11 的搜索框是居中的「🔍 搜索」且不可输入 —— 传 true 并配 [onClick] */
        centered: Boolean = false,
        onClick: (() -> Unit)? = null,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Row(
            modifier = modifier
                .height(height)
                .clip(RoundedCornerShape(8.dp))
                .background(if (pressed && onClick != null) WxColor.pressed else bg)
                .clickable(
                    interactionSource = interaction,
                    indication = null,
                    enabled = onClick != null,
                    onClick = { onClick?.invoke() },
                )
                .padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = if (centered && onClick != null) Arrangement.Center else Arrangement.Start,
        ) {
            if (onClick != null && centered) {
                Icon(
                    WxIcons.Nav.Search,
                    contentDescription = null,
                    tint = WxColor.ink3,
                    modifier = Modifier.size(WxDimen.iconSm),
                )
                Spacer(Modifier.width(6.dp))
                Text(hint, fontSize = 14.sp, color = WxColor.ink3)
                if (trailing != null) {
                    Spacer(Modifier.width(6.dp))
                    trailing()
                }
            } else {
                Icon(
                    WxIcons.Nav.Search,
                    contentDescription = null,
                    tint = WxColor.ink3,
                    modifier = Modifier.size(WxDimen.iconSm),
                )
                Spacer(Modifier.width(6.dp))
                Box(Modifier.weight(1f)) {
                    if (value.isEmpty()) {
                        Text(hint, fontSize = 14.sp, color = WxColor.ink3)
                    }
                    BasicTextField(
                        value = value,
                        onValueChange = onValueChange,
                        enabled = enabled && onClick == null,
                        singleLine = true,
                        textStyle = TextStyle(fontSize = 14.sp, color = WxColor.ink),
                        modifier = Modifier.fillMaxWidth(),
                        decorationBox = { inner -> inner() },
                    )
                }
                if (trailing != null) {
                    Spacer(Modifier.width(6.dp))
                    trailing()
                }
            }
        }
    }

    /**
     * 页签行（BT-09-04 双页签 + 3dp 黑下划线；BT-08-11 频道行；BT-06-04 筛选行另见 [WxFilterTabV3]）。
     * 选中 17sp SemiBold ink + 底部 3dp 黑短下划线；未选 17sp ink2。
     */
    @Composable
    fun WxSegmentTab(
        tabs: List<String>,
        selectedIndex: Int,
        onSelect: (Int) -> Unit,
        modifier: Modifier = Modifier,
        selectedColor: Color = WxColor.ink,
        unselectedColor: Color = WxColor.ink2,
        underlineColor: Color = WxColor.ink,
        underlineHeight: Dp = 3.dp,
        underlineWidth: Dp = 28.dp,
        selectedFontSize: androidx.compose.ui.unit.TextUnit = 17.sp,
        unselectedFontSize: androidx.compose.ui.unit.TextUnit = 17.sp,
        /** false 时按内容宽度排布，供外层横滚使用 */
        fillWidth: Boolean = true,
    ) {
        Row(
            modifier = if (fillWidth) modifier.fillMaxWidth() else modifier,
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            tabs.forEachIndexed { i, t ->
                val selected = i == selectedIndex
                val interaction = remember { MutableInteractionSource() }
                val pressed by interaction.collectIsPressedAsState()
                Column(
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .background(if (pressed) WxColor.pressed else Color.Transparent)
                        .clickable(
                            interactionSource = interaction,
                            indication = null,
                            onClick = { onSelect(i) },
                        )
                        .padding(horizontal = 14.dp, vertical = 8.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        text = t,
                        fontSize = if (selected) selectedFontSize else unselectedFontSize,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                        color = if (selected) selectedColor else unselectedColor,
                    )
                    Spacer(Modifier.height(3.dp))
                    Box(
                        modifier = Modifier
                            .width(underlineWidth)
                            .height(underlineHeight)
                            .clip(RoundedCornerShape(underlineHeight / 2))
                            .background(if (selected) underlineColor else Color.Transparent),
                    )
                }
            }
        }
    }

    /** 页面级分组标题带（BT-02-15/16/17、BT-11-03/04/05）：31dp 高、#ECECEC 底、13sp section、左 16dp。 */
    @Composable
    fun WxSectionBandV3(
        text: String,
        modifier: Modifier = Modifier,
        height: Dp = WxDimen.sectionBand,
        bg: Color = WxColor.gap,
    ) {
        Box(
            modifier = modifier
                .fillMaxWidth()
                .height(height)
                .background(bg)
                .padding(horizontal = WxDimen.pagePad),
            contentAlignment = Alignment.CenterStart,
        ) {
            Text(text = text, style = WxType.section)
        }
    }

    /**
     * 服务页 / 小店图标网格格（BT-05-01~14、BT-08-05~10）。
     * 28dp 图标 + 13sp 文案，整格按压 #E9E9E9；[badge] 可选角标（如购物车 2）。
     */
    @Composable
    fun WxWalletActionCell(
        icon: ImageVector,
        label: String,
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
        iconSize: Dp = 28.dp,
        tint: Color = WxColor.ink,
        badge: Int = 0,
        enabled: Boolean = true,
        labelSize: androidx.compose.ui.unit.TextUnit = 12.sp,
        iconTextGap: Dp = 8.dp,
        /** 小角标（08 购物车 10–12dp；01 未读角标保持默认 false） */
        badgeSmall: Boolean = false,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Column(
            modifier = modifier
                .clip(RoundedCornerShape(8.dp))
                .background(if (pressed && enabled) WxColor.pressed else Color.Transparent)
                .alpha(if (enabled) 1f else 0.4f)
                .clickable(
                    interactionSource = interaction,
                    indication = null,
                    enabled = enabled,
                    onClick = onClick,
                )
                .padding(vertical = 10.dp, horizontal = 4.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(contentAlignment = Alignment.TopEnd) {
                if (icon === WxIcons.Shop.CardPack) {
                    WxBrandIcons.WxShopCardPackIcon(modifier = Modifier.size(iconSize))
                } else {
                    Icon(icon, contentDescription = label, tint = tint, modifier = Modifier.size(iconSize))
                }
                if (badge > 0) {
                    WxBrandIcons.WxUnreadBadge(
                        count = badge,
                        modifier = Modifier.align(Alignment.TopEnd),
                        small = badgeSmall,
                    )
                }
            }
            Spacer(Modifier.height(iconTextGap))
            Text(label, fontSize = labelSize, color = WxColor.ink, maxLines = 1)
        }
    }

    /* ---------------- 清单需要的辅助按钮（页面组可直接 import） ---------------- */

    /** 06 筛选页签（BT-06-04）：选中 15sp SemiBold #4F5B78，未选 15sp #7D7D7D，横向滚动由调用方包 LazyRow。 */
    @Composable
    fun WxFilterTabV3(
        tabs: List<String>,
        selectedIndex: Int,
        onSelect: (Int) -> Unit,
        modifier: Modifier = Modifier,
    ) {
        Row(modifier = modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            tabs.forEachIndexed { i, t ->
                val selected = i == selectedIndex
                val interaction = remember { MutableInteractionSource() }
                val pressed by interaction.collectIsPressedAsState()
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(6.dp))
                        .background(if (pressed) WxColor.pressed else Color.Transparent)
                        .clickable(interactionSource = interaction, indication = null, onClick = { onSelect(i) })
                        .padding(horizontal = 14.dp, vertical = 8.dp),
                ) {
                    Text(
                        text = t,
                        fontSize = 15.sp,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                        color = if (selected) Color(0xFF4F5B78) else WxColor.ink2,
                    )
                }
            }
        }
    }

    /** 08 平台提示条（BT-08-12）：#FCF1ED 底、12sp #E8542F、左图标、右 ✕。 */
    @Composable
    fun WxShopBannerV3(
        text: String,
        onClose: () -> Unit,
        modifier: Modifier = Modifier,
    ) {
        Row(
            modifier = modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(8.dp))
                .background(WxColor.warmBg)
                .padding(horizontal = 12.dp, vertical = 9.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(WxIcons.Shop.BannerTicket, contentDescription = null, tint = WxColor.warmFg, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(8.dp))
            Text(text = text, fontSize = 12.sp, color = WxColor.warmFg, modifier = Modifier.weight(1f))
            WxNavIconButton(
                onClick = onClose,
                icon = WxIcons.Nav.Close,
                iconTint = WxColor.ink3,
                iconSize = 16.dp,
                hotZone = 32.dp,
            )
        }
    }

    /** 08「开启」灰色按钮（BT-08-13）：#F2F2F2 底、44dp、8dp 圆角、16sp ink。 */
    @Composable
    fun WxShopOpenButtonV3(
        text: String,
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
        enabled: Boolean = true,
        width: Dp = 126.dp,
        height: Dp = 44.dp,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Box(
            modifier = modifier
                .width(width)
                .height(height)
                .clip(RoundedCornerShape(8.dp))
                .background(if (pressed && enabled) WxColor.pressed else WxColor.field)
                .alpha(if (enabled) 1f else 0.4f)
                .clickable(interactionSource = interaction, indication = null, enabled = enabled, onClick = onClick),
            contentAlignment = Alignment.Center,
        ) {
            Text(text = text, fontSize = 16.sp, color = WxColor.ink)
        }
    }

    /** 文字链接按钮（BT-07-05 前往设置、BT-10-03 什么是贴图）。 */
    @Composable
    fun WxTextLinkV3(
        text: String,
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
        color: Color = WxColor.link,
        fontSize: androidx.compose.ui.unit.TextUnit = 14.sp,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Text(
            text = text,
            fontSize = fontSize,
            color = color,
            modifier = modifier
                .clip(RoundedCornerShape(4.dp))
                .background(if (pressed) WxColor.pressed else Color.Transparent)
                .clickable(interactionSource = interaction, indication = null, onClick = onClick)
                .padding(horizontal = 4.dp, vertical = 2.dp),
        )
    }
}

/** 07 方形动作块类型。 */
enum class WxActionKind { Publish, Private }
