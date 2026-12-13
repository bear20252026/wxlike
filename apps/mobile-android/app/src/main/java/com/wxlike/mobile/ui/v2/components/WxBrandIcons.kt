package com.wxlike.mobile.ui.v2.components

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen

/**
 * WxLike v3 品牌/多层图标：需要渐变、多层叠加或 Canvas 绘制的图标。
 *
 * - [WxTabChatIcon]：底部 Tab 品牌双气泡（绿渐变气泡 + 红气泡三白点 + 可选计数角标）。
 * - [WxUnreadBadge]：未读计数角标 / 红点。
 * - [WxAlphaIndexRail]：通讯录右侧字母索引条（↑ ☆ A-Z，触摸/拖动联动回调）。
 * - [WxStatusPill]：04「＋ 状态」胶囊（高 21dp，1px #DCDCDC 描边）。
 * - 另含彩色多层图标 [WxDiscoverMomentsIcon] / [WxDiscoverGameIcon] / [WxMeFavoritesCube] / [WxFlashBubble]。
 *
 * 全部纯矢量 / Canvas 绘制，无网络图片、无第三方 logo 位图。
 */
// C-2：品牌/多层图标集合仅模块内可见（internal）；对外唯一图标入口是 public 的 [WxIcons]。
internal object WxBrandIcons {

    /**
     * 底部 Tab 第一项品牌双气泡（IC-01-09 / IC-02-11 / IC-03-14 / IC-04-13）。
     *
     * @param selected 选中态：绿气泡为渐变实心；未选中：绿气泡为 ink 描边（红气泡恒为品牌红）。
     * @param badge 未读计数；>0 时在右上角叠红色计数角标，0 不显示。
     */
    @Composable
    fun WxTabChatIcon(
        selected: Boolean,
        badge: Int = 0,
        modifier: Modifier = Modifier,
    ) {
        Box(modifier = modifier.size(width = 46.dp, height = 24.dp)) {
            Canvas(modifier = Modifier.size(width = 46.dp, height = 24.dp)) {
                val w = size.width
                val h = size.height
                // 左：绿色大气泡
                val gx = 1f; val gy = 5f; val gw = w * 0.58f; val gh = h * 0.62f
                val gRadius = CornerRadius(gh * 0.42f, gh * 0.42f)
                if (selected) {
                    drawRoundRect(
                        brush = Brush.verticalGradient(listOf(Color(0xFF8FE09A), Color(0xFF3FA85A))),
                        topLeft = Offset(gx, gy), size = Size(gw, gh), cornerRadius = gRadius,
                    )
                } else {
                    drawRoundRect(
                        color = WxColor.ink, topLeft = Offset(gx, gy), size = Size(gw, gh),
                        cornerRadius = gRadius, style = Stroke(width = 1.6f),
                    )
                }
                // 绿气泡小尾巴
                drawPath(
                    Path().apply {
                        moveTo(gx + gw * 0.28f, gy + gh - 1f)
                        lineTo(gx + gw * 0.16f, gy + gh + 4.5f)
                        lineTo(gx + gw * 0.46f, gy + gh - 1f)
                        close()
                    },
                    color = if (selected) Color(0xFF46B363) else WxColor.ink,
                )
                // 右：红色气泡（带三个白点）
                val rx = w * 0.40f; val ry = 2.5f; val rw = w * 0.52f; val rh = h * 0.60f
                val rRadius = CornerRadius(rh * 0.42f, rh * 0.42f)
                drawRoundRect(
                    color = WxColor.red, topLeft = Offset(rx, ry), size = Size(rw, rh),
                    cornerRadius = rRadius,
                )
                drawPath(
                    Path().apply {
                        moveTo(rx + rw * 0.62f, ry + rh - 1f)
                        lineTo(rx + rw * 0.74f, ry + rh + 4f)
                        lineTo(rx + rw * 0.44f, ry + rh - 1f)
                        close()
                    },
                    color = WxColor.red,
                )
                val dotY = ry + rh * 0.5f
                listOf(0.30f, 0.52f, 0.74f).forEach { fx ->
                    drawCircle(Color.White, radius = 1.35f, center = Offset(rx + rw * fx, dotY))
                }
            }
            if (badge > 0) {
                WxUnreadBadge(count = badge, modifier = Modifier.align(Alignment.TopEnd))
            }
        }
    }

    /**
     * 未读角标 / 红点（IC-01-07 计数、IC-01-08 红点）。
     *
     * @param dot true 时只画 7~8dp 纯红圆点；否则画红底白字计数胶囊（默认高 17dp）。
     */
    @Composable
    fun WxUnreadBadge(
        count: Int,
        modifier: Modifier = Modifier,
        dot: Boolean = false,
        height: Dp = 17.dp,
        small: Boolean = false,
    ) {
        if (dot) {
            Box(
                modifier = modifier
                    .size(if (small) 6.dp else 8.dp)
                    .clip(CircleShape)
                    .background(WxColor.red),
            )
            return
        }
        if (count <= 0) return
        val text = if (count > 99) "99+" else count.toString()
        val badgeH = if (small) 11.dp else height
        val badgeFs = if (small) 8.sp else 11.sp
        val badgePad = if (small) 3.dp else 5.dp
        Box(
            modifier = modifier
                .height(badgeH)
                .clip(RoundedCornerShape(badgeH / 2))
                .background(WxColor.red)
                .padding(horizontal = badgePad),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                text = text,
                color = Color.White,
                fontSize = badgeFs,
                fontWeight = FontWeight.Medium,
            )
        }
    }

    /**
     * 通讯录右侧字母索引条（IC-02-08 / BT-02-10）。
     * 触摸或上下拖动时回调 [onLetter]（↑ / ☆ / A-Z），页面据此滚动到对应分组。
     */
    @Composable
    fun WxAlphaIndexRail(
        onLetter: (String) -> Unit,
        modifier: Modifier = Modifier,
    ) {
        val letters = remember { listOf("↑", "☆") + ('A'..'Z').map { it.toString() } }
        Column(
            modifier = modifier
                .width(20.dp)
                .pointerInput(letters) {
                    fun update(y: Float) {
                        val idx = (y / size.height * letters.size).toInt().coerceIn(0, letters.size - 1)
                        onLetter(letters[idx])
                    }
                    detectVerticalDragGestures(
                        onDragStart = { offset -> update(offset.y) },
                        onVerticalDrag = { change, _ -> update(change.position.y) },
                    )
                },
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            letters.forEach { l ->
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { onLetter(l) }
                        .padding(vertical = 0.5.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(text = l, fontSize = 10.sp, color = WxColor.ink3)
                }
            }
        }
    }

    /**
     * 04「＋ 状态」胶囊（IC-04-09 / BT-04-02）：高 21dp、1px #DCDCDC 描边、圆角 10.5dp。
     * 圆形「○」按钮见 [WxButtons.WxPillButton] 的 round 形态。
     */
    @Composable
    fun WxStatusPill(
        text: String = "＋ 状态",
        onClick: () -> Unit,
        modifier: Modifier = Modifier,
    ) {
        val interaction = remember { MutableInteractionSource() }
        val pressed by interaction.collectIsPressedAsState()
        Row(
            modifier = modifier
                .height(WxDimen.pill)
                .clip(RoundedCornerShape(WxDimen.pill / 2))
                .background(if (pressed) WxColor.pressed else WxColor.card)
                .border(1.dp, Color(0xFFDCDCDC), RoundedCornerShape(WxDimen.pill / 2))
                .clickable(interactionSource = interaction, indication = null, onClick = onClick)
                .padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(text = text, fontSize = 12.sp, color = WxColor.ink)
        }
    }

    /** 03 动态：彩色同心圆环（IC-03-01，18dp 调用）。 */
    @Composable
    fun WxDiscoverMomentsIcon(modifier: Modifier = Modifier, iconSize: Dp = WxDimen.icon) {
        Canvas(modifier = modifier.size(iconSize)) {
            val colors = listOf(
                Color(0xFFFA5151), Color(0xFFF5A623), Color(0xFFF7D046),
                Color(0xFF5BBE6C), Color(0xFF3C76E6), Color(0xFF8A6ED6),
            )
            val cx = size.width / 2; val cy = size.height / 2
            val r = size.minDimension / 2 - 1.2f
            val seg = 360f / colors.size
            colors.forEachIndexed { i, c ->
                drawArc(
                    color = c,
                    startAngle = i * seg - 90f,
                    sweepAngle = seg * 0.82f,
                    useCenter = false,
                    topLeft = Offset(cx - r, cy - r),
                    size = Size(r * 2, r * 2),
                    style = Stroke(width = 2.1f),
                )
            }
            drawCircle(Color(0xFFFA5151), radius = r * 0.22f, center = Offset(cx, cy))
        }
    }

    /** 03 游戏：多彩菱形方块（IC-03-09，18dp 调用）。 */
    @Composable
    fun WxDiscoverGameIcon(modifier: Modifier = Modifier, iconSize: Dp = WxDimen.icon) {
        Canvas(modifier = modifier.size(iconSize)) {
            val w = size.width; val h = size.height
            val cx = w / 2; val cy = h / 2
            val top = Offset(cx, 1.5f); val right = Offset(w - 1.5f, cy)
            val bottom = Offset(cx, h - 1.5f); val left = Offset(1.5f, cy)
            val center = Offset(cx, cy)
            drawPath(Path().apply { moveTo(top.x, top.y); lineTo(right.x, right.y); lineTo(center.x, center.y); close() }, Color(0xFF3C76E6))
            drawPath(Path().apply { moveTo(right.x, right.y); lineTo(bottom.x, bottom.y); lineTo(center.x, center.y); close() }, Color(0xFF5BBE6C))
            drawPath(Path().apply { moveTo(bottom.x, bottom.y); lineTo(left.x, left.y); lineTo(center.x, center.y); close() }, Color(0xFFF5A623))
            drawPath(Path().apply { moveTo(left.x, left.y); lineTo(top.x, top.y); lineTo(center.x, center.y); close() }, Color(0xFFFA5151))
        }
    }

    /** 04 收藏：彩色立方（IC-04-02，24dp 调用）。 */
    @Composable
    fun WxMeFavoritesCube(modifier: Modifier = Modifier, iconSize: Dp = 24.dp) {
        Canvas(modifier = modifier.size(iconSize)) {
            val w = size.width; val h = size.height
            val top = Offset(w / 2, 2f); val right = Offset(w - 2f, h * 0.30f)
            val bottom = Offset(w / 2, h - 2f); val left = Offset(2f, h * 0.30f)
            val mid = Offset(w / 2, h * 0.52f)
            drawPath(Path().apply { moveTo(top.x, top.y); lineTo(right.x, right.y); lineTo(mid.x, mid.y); lineTo(left.x, left.y); close() }, Color(0xFFF5C542))
            drawPath(Path().apply { moveTo(left.x, left.y); lineTo(mid.x, mid.y); lineTo(bottom.x, bottom.y); lineTo(2f, h * 0.72f); close() }, Color(0xFFFA5151))
            drawPath(Path().apply { moveTo(right.x, right.y); lineTo(mid.x, mid.y); lineTo(bottom.x, bottom.y); lineTo(w - 2f, h * 0.72f); close() }, Color(0xFF3C76E6))
        }
    }

    /** 08 限时秒杀「1元抢」红色小气泡（IC-08-05）。 */
    @Composable
    fun WxFlashBubble(text: String = "1元抢", modifier: Modifier = Modifier) {
        Box(
            modifier = modifier
                .height(15.dp)
                .clip(RoundedCornerShape(7.5.dp))
                .background(WxColor.red)
                .padding(horizontal = 6.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(text = text, color = Color.White, fontSize = 9.sp, fontWeight = FontWeight.Medium)
        }
    }

    /**
     * 08 卡包双色叠卡（IC-08-03）：蓝 #3C76E6 前卡 + 绿 #3FA866 后卡，Canvas 硬编码、tint 免疫。
     * 页面经 WxButtons.WxWalletActionCell 传入 WxIcons.Shop.CardPack 时会自动改渲染本组件。
     */
    @Composable
    fun WxShopCardPackIcon(modifier: Modifier = Modifier, iconSize: Dp = 24.dp) {
        Canvas(modifier = modifier.size(iconSize)) {
            val w = size.width; val h = size.height
            val sw = w * 0.075f
            // 后卡（绿，右上）
            drawRoundRect(
                color = Color(0xFF3FA866),
                topLeft = Offset(w * 0.30f, h * 0.14f),
                size = Size(w * 0.58f, h * 0.44f),
                cornerRadius = CornerRadius(w * 0.05f, w * 0.05f),
                style = Stroke(width = sw),
            )
            // 前卡（蓝，左下）
            drawRoundRect(
                color = Color(0xFF3C76E6),
                topLeft = Offset(w * 0.12f, h * 0.30f),
                size = Size(w * 0.58f, h * 0.44f),
                cornerRadius = CornerRadius(w * 0.05f, w * 0.05f),
                style = Stroke(width = sw),
            )
            drawLine(
                color = Color(0xFF3C76E6),
                start = Offset(w * 0.12f, h * 0.42f),
                end = Offset(w * 0.70f, h * 0.42f),
                strokeWidth = sw,
                cap = StrokeCap.Round,
            )
        }
    }
}
