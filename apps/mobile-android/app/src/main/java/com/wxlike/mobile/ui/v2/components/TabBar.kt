package com.wxlike.mobile.ui.v2.components

// 由 WxComponents.kt 按组件类型拆分（issue #528 Batch C3）；同包顶层声明，签名/可见性不变。

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxBrand
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType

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
