package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxActionKind
import com.wxlike.mobile.ui.v2.components.WxBrandIcons
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTopBar

/**
 * v3 新增路由三页（07 动态主页 / 08 小店与卡包 / 10 贴图作品页）。
 * 仅使用 v3 令牌与登记组件；商品图/封面均为本地灰块占位，不引用任何第三方图片。
 */

/* ================================================================== 07 动态主页 */

/** 07 动态主页（设计稿 07）：325dp 灰底封面 + 悬浮返回/聊天气泡；今天与两个 88dp 动作块；半年提示；2024 时间线。 */
@Composable
fun MomentsHomePage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.card) {
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding(),
        ) {
            // 全宽封面 325dp（设计稿 PNG 实测底边 y≈541px=324.6dp）：本地抽象占位（灰底 + 居中「封面」），禁止第三方插画。
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(325.dp)
                    .background(WxColor.placeholder),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "封面",
                    fontSize = 12.sp,
                    color = WxColor.white.copy(alpha = 0.4f),
                )
                // 顶部透明悬浮控件：左返回（白）、右聊天气泡（白，距右 16dp）。
                Row(
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .fillMaxWidth()
                        .padding(top = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    WxButtons.WxNavIconButton(
                        onClick = { nav.pop() },
                        icon = WxIcons.Nav.Back,
                        iconTint = WxColor.white,
                        contentDescription = "返回",
                        modifier = Modifier.padding(start = 4.dp),
                    )
                    Spacer(Modifier.weight(1f))
                    WxButtons.WxNavIconButton(
                        onClick = { toast("演示数据") },
                        icon = WxIcons.Moments.BubbleSolid,
                        iconTint = WxColor.white,
                        contentDescription = "聊天",
                        modifier = Modifier.padding(end = 16.dp),
                    )
                }
            }

            // 白底内容区。
            Column(modifier = Modifier.fillMaxWidth().background(WxColor.card)) {
                // 「今天」22sp SemiBold + 两个 88dp 方形浅灰块。
                // 顶部留白 116dp：设计稿 07 封面底边 541px(324.6dp) →「今天」字形顶 735px(441dp)，实测之间为纯白留白。
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 16.dp, end = 16.dp, top = 116.dp),
                    verticalAlignment = Alignment.Top,
                ) {
                    Text(text = "今天", style = WxType.bigTitle)
                    Spacer(Modifier.width(20.dp))
                    WxButtons.WxSquareActionTile(
                        kind = WxActionKind.Publish,
                        onClick = { toast("演示数据") },
                        width = 79.dp,
                        height = 56.dp,
                    )
                    Spacer(Modifier.width(8.dp))
                    WxButtons.WxSquareActionTile(
                        kind = WxActionKind.Private,
                        onClick = { toast("演示数据") },
                        width = 79.dp,
                        height = 56.dp,
                    )
                }

                // 仅对朋友展示最近半年的内容 + 前往设置。
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 44.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        text = "—— 仅对朋友展示最近半年的内容 ——",
                        style = WxType.caption,
                    )
                    Spacer(Modifier.height(10.dp))
                    WxButtons.WxTextLinkV3(
                        text = "前往设置",
                        onClick = { toast("演示数据") },
                        fontSize = 12.sp,
                    )
                }

                // 2024年 + 时间线条目。
                Text(
                    text = "2024年",
                    style = WxType.bigTitle,
                    modifier = Modifier.padding(start = 16.dp, top = 40.dp),
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 16.dp, end = 16.dp, top = 20.dp, bottom = 24.dp)
                        .clickable { nav.push(WxPage.MOMENTS) },
                    verticalAlignment = Alignment.Top,
                ) {
                    Row(verticalAlignment = Alignment.Bottom) {
                        Text(text = "19", style = WxType.rowTitle)
                        Spacer(Modifier.width(2.dp))
                        Text(text = "12月", style = WxType.caption)
                    }
                    Spacer(Modifier.width(10.dp))
                    Box(
                        modifier = Modifier
                            .size(66.dp)
                            .clip(RoundedCornerShape(6.dp))
                            .background(WxColor.placeholder),
                    )
                    Spacer(Modifier.width(12.dp))
                    Column(
                        modifier = Modifier
                            .weight(1f)
                            .padding(top = 4.dp),
                    ) {
                        TimelineBar(modifier = Modifier.fillMaxWidth())
                        Spacer(Modifier.height(10.dp))
                        TimelineBar(modifier = Modifier.fillMaxWidth())
                        Spacer(Modifier.height(10.dp))
                        TimelineBar(modifier = Modifier.fillMaxWidth(0.55f))
                    }
                }
            }
        }
    }
}

/** 07 时间线右侧 7dp 高灰条。 */
@Composable
private fun TimelineBar(modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .height(7.dp)
            .clip(RoundedCornerShape(3.5.dp))
            .background(WxColor.placeholder),
    )
}

/* ================================================================== 08 小店与卡包 */

/** 08 小店与卡包（设计稿 08）：顶栏 + 搜索 + 横滚图标行 + 频道页签 + 提示条 + 双列瀑布流。 */
@Composable
fun ShopCardsPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var search by remember { mutableStateOf("") }
    var channelIndex by remember { mutableStateOf(0) }
    var showBanner by remember { mutableStateOf(true) }

    WxScreen(bg = WxColor.card) {
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState()),
        ) {
            // 顶栏：左返回、居中标题、右铃铛 + 更多。
            WxTopBar(
                title = "小店与卡包",
                bg = WxColor.card,
                onBack = { nav.pop() },
                actions = {
                    WxButtons.WxNavIconButton(
                        onClick = { toast("演示数据") },
                        icon = WxIcons.Nav.Bell,
                        contentDescription = "通知",
                    )
                    WxButtons.WxNavIconButton(
                        onClick = { toast("演示数据") },
                        icon = WxIcons.Nav.More,
                        contentDescription = "更多",
                    )
                },
            )

            // 搜索框：34dp、左放大镜、右相机；稿面浅灰底 #F2F2F2（WxColor.field）。
            WxButtons.WxSearchFieldV3(
                value = search,
                onValueChange = { search = it },
                hint = "搜索",
                height = 34.dp,
                bg = WxColor.field,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp, vertical = 8.dp),
                trailing = {
                    Icon(
                        imageVector = WxIcons.Nav.Camera,
                        contentDescription = "拍照搜索",
                        tint = WxColor.ink3,
                        modifier = Modifier
                            .size(22.dp)
                            .clickable { toast("演示数据") },
                    )
                },
            )

            // 图标行：横滚，约 5.5 项可见。
            LazyRow(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 4.dp, bottom = 8.dp),
                contentPadding = PaddingValues(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(0.dp),
            ) {
                item {
                    ShopIconCell(
                        icon = WxIcons.Shop.Order,
                        label = "订单",
                        tint = WxColor.warmFg,
                        onClick = { toast("演示数据") },
                    )
                }
                item {
                    ShopIconCell(
                        icon = WxIcons.Shop.Cart,
                        label = "购物车",
                        tint = WxColor.orange,
                        badge = 2,
                        badgeSmall = true,
                        onClick = { toast("演示数据") },
                    )
                }
                item {
                    ShopIconCell(
                        icon = WxIcons.Shop.CardPack,
                        label = "卡包",
                        tint = WxColor.blue,
                        onClick = { nav.push(WxPage.CARDS) },
                    )
                }
                item { ShopFlashCell(onClick = { toast("演示数据") }) }
                item {
                    ShopIconCell(
                        icon = WxIcons.Shop.Discount,
                        label = "满减专区",
                        tint = WxColor.orange,
                        onClick = { toast("演示数据") },
                    )
                }
                item {
                    ShopIconCell(
                        icon = WxIcons.Shop.SignIn,
                        label = "签到",
                        tint = WxColor.orange,
                        onClick = { toast("演示数据") },
                    )
                }
            }

            // 灰色内容区：频道行 + 提示条 + 双列瀑布流。
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(WxColor.pageTint),
            ) {
                // 频道行：横滚页签，推荐选中 17sp SemiBold + 3dp 黑下划线。
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .padding(top = 6.dp),
                ) {
                    WxButtons.WxSegmentTab(
                        tabs = listOf("推荐", "购物直播", "礼物", "官方补贴", "主播好物"),
                        selectedIndex = channelIndex,
                        onSelect = { channelIndex = it },
                        modifier = Modifier.width(440.dp),
                        underlineWidth = 34.dp,
                    )
                }

                // 平台提示条。
                if (showBanner) {
                    WxButtons.WxShopBannerV3(
                        text = "平台新客专享，下单至高立减 7 元",
                        onClose = { showBanner = false },
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(start = 8.dp, end = 8.dp, top = 8.dp),
                    )
                }

                // 双列瀑布流。
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 8.dp, vertical = 8.dp)
                        .navigationBarsPadding(),
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        ShopProductCard(
                            title = "气泡饮料 300ml",
                            price = "7.89",
                            sales = "已售 3085",
                            onClick = { toast("演示数据") },
                        )
                        Spacer(Modifier.height(8.dp))
                        ShopProductCard(
                            title = "番茄调味酱 625g",
                            price = "12.90",
                            sales = "已售 1206",
                            onClick = { toast("演示数据") },
                        )
                    }
                    Spacer(Modifier.width(8.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        ShopRecommendCard(onClick = { toast("演示数据") })
                        Spacer(Modifier.height(8.dp))
                        ShopProductCard(
                            title = "番茄风味拌面 120g",
                            price = "15.90",
                            sales = "已售 860",
                            onClick = { toast("演示数据") },
                        )
                    }
                }
            }
        }
    }
}

/** 08 图标行普通格：24dp 彩色线性图标 + 12sp 文案（组件当前固定 13sp，见交付说明）。 */
@Composable
private fun ShopIconCell(
    icon: ImageVector,
    label: String,
    tint: Color,
    badge: Int = 0,
    badgeSmall: Boolean = false,
    onClick: () -> Unit,
) {
    WxButtons.WxWalletActionCell(
        icon = icon,
        label = label,
        tint = tint,
        badge = badge,
        badgeSmall = badgeSmall,
        iconSize = 24.dp,
        onClick = onClick,
        modifier = Modifier.width(63.dp),
    )
}

/** 08 限时秒杀格：红色闪电 + 「1元抢」气泡。 */
@Composable
private fun ShopFlashCell(onClick: () -> Unit) {
    Box(modifier = Modifier.width(63.dp)) {
        WxButtons.WxWalletActionCell(
            icon = WxIcons.Shop.FlashSale,
            label = "限时秒杀",
            tint = WxColor.warmFg,
            iconSize = 24.dp,
            onClick = onClick,
            modifier = Modifier.width(63.dp),
        )
        WxBrandIcons.WxFlashBubble(
            modifier = Modifier
                .align(Alignment.TopEnd)
                .offset(x = (-2).dp, y = (-2).dp),
        )
    }
}

/** 08 瀑布流商品卡：1:1 灰块图 + 小店好货/标题/价格补贴标签/销量/保障行。 */
@Composable
private fun ShopProductCard(
    title: String,
    price: String,
    sales: String,
    onClick: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.card)
            .clickable(onClick = onClick)
            .padding(8.dp),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .aspectRatio(1f)
                .clip(RoundedCornerShape(8.dp))
                .background(WxColor.placeholder),
        )
        Spacer(Modifier.height(8.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(text = "小店好货", style = WxType.caption)
            Spacer(Modifier.width(4.dp))
            Text(
                text = title,
                style = WxType.navTitleSmall.copy(fontWeight = FontWeight.Normal),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
        Spacer(Modifier.height(6.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = "¥$price",
                fontSize = 20.sp,
                fontWeight = FontWeight.SemiBold,
                color = WxColor.warmFg,
            )
            Spacer(Modifier.width(4.dp))
            Text(
                text = "补贴价",
                fontSize = 10.sp,
                color = WxColor.warmFg,
                modifier = Modifier
                    .clip(RoundedCornerShape(4.dp))
                    .background(WxColor.warmBg)
                    .padding(horizontal = 4.dp, vertical = 1.dp),
            )
            Text(
                text = sales,
                style = WxType.caption,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textAlign = TextAlign.End,
                modifier = Modifier.weight(1f),
            )
        }
        Spacer(Modifier.height(6.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(
                imageVector = WxIcons.Shop.Shield,
                contentDescription = null,
                tint = WxColor.gold,
                modifier = Modifier.size(18.dp),
            )
            Spacer(Modifier.width(4.dp))
            Text(text = "平台保障·正品低价", style = WxType.caption)
        }
    }
}

/** 08 右列顶部「开启个性化推荐」白卡：爱心 + 说明 + 开启按钮（126dp 宽）。 */
@Composable
private fun ShopRecommendCard(onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.card)
            .padding(horizontal = 12.dp, vertical = 18.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(
            imageVector = WxIcons.Shop.Heart,
            contentDescription = null,
            tint = WxColor.warmFg,
            modifier = Modifier.size(32.dp),
        )
        Spacer(Modifier.height(16.dp))
        Text(
            text = "开启个性化推荐，提升购物体验。",
            fontSize = 15.sp,
            color = WxColor.ink,
            textAlign = TextAlign.Center,
            lineHeight = 22.sp,
        )
        Spacer(Modifier.height(20.dp))
        WxButtons.WxShopOpenButtonV3(
            text = "开启",
            onClick = onClick,
            modifier = Modifier.width(126.dp),
        )
    }
}

/* ================================================================== 10 贴图作品页 */

/** 10 贴图作品页（设计稿 10）：白页仅左返回；居中偏上标题/说明/绿色按钮/空态提示。 */
@Composable
fun StickerWorkPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.card) {
        Box(modifier = Modifier.weight(1f).fillMaxWidth().navigationBarsPadding()) {
            // 只有左返回：无标题、无分割线。
            WxButtons.WxNavIconButton(
                onClick = { nav.pop() },
                icon = WxIcons.Nav.Back,
                iconTint = WxColor.ink,
                contentDescription = "返回",
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .padding(start = 8.dp, top = 4.dp),
            )
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(top = 104.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(text = "拍照发贴图，记录此刻", style = WxType.bigTitle)
                Spacer(Modifier.height(14.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(text = "你的贴图默认不推荐给朋友", style = WxType.idText)
                    WxButtons.WxTextLinkV3(
                        text = "什么是贴图？",
                        onClick = { toast("演示数据") },
                        fontSize = 14.sp,
                    )
                }
                Spacer(Modifier.height(32.dp))
                WxButtons.WxGreenButton(
                    text = "添加第1个作品",
                    onClick = { toast("演示数据") },
                    height = 42.dp,
                    modifier = Modifier.width(168.dp),
                )
                Spacer(Modifier.height(40.dp))
                Text(text = "周边暂无贴图", style = WxType.idText)
            }
        }
    }
}
