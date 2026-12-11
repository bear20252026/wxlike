package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxBrandIcons
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxIconBtn
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxLineIcon
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.components.WxAvatar

/**
 * 「我」（04 我，v3 1:1 还原）。
 * 无顶栏；白色 200dp 头部；三段白卡（服务 / 收藏·动态·作品·小店与卡包·表情 / 设置）；底部 Tab 选中「我」。
 * 行点击保持原路由：服务→WALLET、收藏→FAVORITES、动态→MOMENTS_HOME、作品→STICKER_WORK、
 * 小店与卡包→SHOP_CARDS、表情→STICKERS、设置→SETTINGS。
 */
@Composable
fun MePage(nav: WxNav) {
    WxScreen(bg = WxColor.card) {
        Column(
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .background(WxColor.page),
        ) {
            MeHeader(nav)

            Spacer(Modifier.height(10.dp))

            // 分组一：服务（单行，无内部分割线）
            WxCell(
                label = "服务",
                icon = { WxLineIcon(WxIcons.Me.Service, tint = WxColor.green, size = 24.dp) },
                onClick = { nav.push(WxPage.WALLET) },
                border = false,
            )

            Spacer(Modifier.height(10.dp))

            // 分组二：收藏 / 动态 / 作品 / 小店与卡包 / 表情
            Column(Modifier.fillMaxWidth().background(WxColor.card)) {
                MeRow("收藏", { WxBrandIcons.WxMeFavoritesCube(iconSize = 24.dp) }, nav, WxPage.FAVORITES, divider = true)
                MeRow("动态", { WxLineIcon(WxIcons.Me.Moments, tint = WxColor.blue, size = 24.dp) }, nav, WxPage.MOMENTS_HOME, divider = true)
                MeRow("作品", { WxLineIcon(WxIcons.Me.Works, tint = WxColor.blue, size = 24.dp) }, nav, WxPage.STICKER_WORK, divider = true)
                MeRow("小店与卡包", { WxLineIcon(WxIcons.Me.ShopBag, tint = WxColor.red, size = 24.dp) }, nav, WxPage.SHOP_CARDS, divider = true)
                MeRow("表情", { WxLineIcon(WxIcons.Me.Emoji, tint = WxColor.yellowEmoji, size = 24.dp) }, nav, WxPage.STICKERS, divider = false)
            }

            Spacer(Modifier.height(10.dp))

            // 分组三：设置
            WxCell(
                label = "设置",
                icon = { WxLineIcon(WxIcons.Me.Settings, tint = WxColor.blueGray, size = 24.dp) },
                onClick = { nav.push(WxPage.SETTINGS) },
                border = false,
            )

            Spacer(Modifier.height(24.dp))
        }

        WxTabBar(active = WxPage.ME, onSelect = { nav.switchTab(it) }, discoverDot = false)
    }
}

/**
 * 04 头部：白色 200dp；57dp 灰块头像（左 22dp、radius 8）、22sp 昵称、14sp ID、
 * 两个 21dp 描边胶囊（「＋ 状态」13sp / 圆形约 22dp）、右上 16dp 二维码、头像行右 16dp chevron。
 */
@Composable
private fun MeHeader(nav: WxNav) {
    Box(
        Modifier
            .fillMaxWidth()
            .height(200.dp)
            .background(WxColor.card),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .fillMaxHeight()
                .padding(start = 22.dp, end = WxDimen.pagePad)
                // v4 16 个人资料真实入口：我 → 头像/昵称区域 → PROFILE_EDIT（视觉不变）
                .clickable { nav.push(WxPage.PROFILE_EDIT) },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxAvatar(size = WxDimen.avatarLg, radius = WxDimen.cardRadius)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text("用户昵称", style = WxType.bigTitle)
                Text(
                    "ID：wxlike_00000000",
                    style = WxType.idText,
                    modifier = Modifier.padding(top = 6.dp),
                )
                Row(
                    Modifier.padding(top = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    // 「＋ 状态」胶囊：高 21dp、圆角 10.5dp、1px #DCDCDC 描边、13sp（宽度随内容，实测约 64dp）
                    WxButtons.WxPillButton(
                        text = "＋ 状态",
                        onClick = { nav.push(WxPage.STATUS) },
                        fontSize = 13.sp,
                    )
                    Spacer(Modifier.width(10.dp))
                    // 圆形状态按钮：约 22dp；圆钮内 C 弧 IC-04-10（StatusArc），leadingIcon tint 跟随 textColor
                    WxButtons.WxPillButton(
                        text = "",
                        onClick = { nav.push(WxPage.STATUS) },
                        round = true,
                        height = 22.dp,
                        textColor = WxColor.ink2,
                        leadingIcon = WxIcons.Me.StatusArc,
                        leadingIconSize = 16.dp,
                        modifier = Modifier.size(22.dp),
                    )
                }
            }
            WxLineIcon(
                WxIcons.Common.ChevronRight,
                tint = WxColor.ink4,
                size = WxDimen.chevron,
            )
        }
        // 右上二维码：16dp 图标，36dp 热区，与昵称行上沿对齐，图标右缘距屏约 16dp
        Box(Modifier.align(Alignment.TopEnd).padding(top = 46.dp, end = 6.dp)) {
            WxIconBtn(
                WxIcons.Me.QrCode,
                "我的二维码",
                tint = WxColor.section,
                size = WxDimen.iconSm,
            ) { nav.push(WxPage.MYCODE) }
        }
    }
}

/** 分组内一行：WxCell（无自带分割线）+ 可选 53dp inset 分割线（对齐文案左缘，PIL 实测 x≈88px）。 */
@Composable
private fun MeRow(
    label: String,
    icon: @Composable () -> Unit,
    nav: WxNav,
    page: WxPage,
    divider: Boolean,
) {
    WxCell(
        label = label,
        icon = icon,
        onClick = { nav.push(page) },
        border = false,
    )
    if (divider) {
        WxDivider(insetStart = 53.dp)
    }
}
