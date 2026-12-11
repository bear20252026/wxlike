package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen

/**
 * v4 支付会话 / 支付消息（设计稿 17-支付会话.png，400×890dp 画布，dp=px/3）。
 *
 * 稿面实测（measure_v4.py）：
 * - 导航栏：返回 + 865 胶囊 + 标题「WxLike 支付」+ 右侧喇叭 14dp #999999 / 搜索 22dp / 齿轮 22dp，
 *   图标间距 16dp、右距 16dp（喇叭在稿面紧邻标题，受 WxNavBar 既有槽位约束置于右侧图标组）。
 * - 正文 #EEEEEE 可滚动：时间戳 12sp #B2B2B2 居中；收款到账通知白卡（左右 16dp、圆角 6dp）；
 *   第二段时间戳 + 账单白卡（顶部绿色图标 + 标题、¥3.88、账单详情、公益行）。
 * - 底部固定操作栏：顶 1px #E5E5E5、底 #F8F8F8、内容高 52dp + 安全区；
 *   四格 = 键盘图标(48dp 宽) | 我的账单 | 支付服务 | 优惠，格间 1px 竖分隔（高 32dp）。
 *
 * 品牌中性化：微信支付 → WxLike 支付；零钱保留；图标一律中性占位。写操作仅 toast。
 */
@Composable
fun PaymentChatPage(nav: WxNav) {
    val toast = LocalWxToast.current

    WxScreen(bg = WxColor.pageBg) {
        WxNavBar(
            title = "WxLike 支付",
            onBack = { nav.pop() },
            unread = "865",
            unreadOnLeft = true,
            titleTrailing = {
                // 稿面：小喇叭紧邻标题右侧（14dp，#999999）
                Icon(
                    imageVector = WxIconsV4.Common.Speaker,
                    contentDescription = "支付通知铃声",
                    tint = WxColor.value,
                    modifier = Modifier
                        .size(PAY_NAV_SPEAKER_SIZE)
                        .clickable { toast("演示模式") },
                )
            },
            right = {
                Icon(
                    imageVector = WxIconsV4.Nav.Search,
                    contentDescription = "搜索",
                    tint = WxColor.ink,
                    modifier = Modifier
                        .size(PAY_NAV_ICON_SIZE)
                        .clickable { toast("演示模式") },
                )
                Spacer(Modifier.width(PAY_NAV_ICON_GAP))
                Icon(
                    imageVector = WxIconsV4.Nav.Gear,
                    contentDescription = "设置",
                    tint = WxColor.ink,
                    modifier = Modifier
                        .size(PAY_NAV_ICON_SIZE)
                        .clickable { toast("演示模式") },
                )
            },
        )

        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState()),
        ) {
            PaymentTimestamp(
                text = "12月2日 15:15",
                modifier = Modifier.padding(top = PAY_TS_TOP),
            )

            Spacer(Modifier.height(PAY_TS_TO_CARD))
            PaymentReceiveCard(onClick = { toast("演示模式") })

            Spacer(Modifier.height(PAY_CARD_GAP))
            PaymentTimestamp(text = "昨天 16:16")

            Spacer(Modifier.height(PAY_TS2_TO_CARD))
            PaymentBillCard(onClick = { toast("演示模式") })

            Spacer(Modifier.height(PAY_CONTENT_BOTTOM))
        }

        PaymentActionBar(onToast = { toast("演示模式") })
    }
}

/* ---------------- 时间戳 ---------------- */

@Composable
private fun PaymentTimestamp(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        fontSize = PAY_TS_SIZE,
        color = WxColor.chevron,
        textAlign = TextAlign.Center,
        modifier = modifier.fillMaxWidth(),
    )
}

/* ---------------- 收款到账通知卡 ---------------- */

@Composable
private fun PaymentReceiveCard(onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = PAY_CARD_SIDE)
            .clip(RoundedCornerShape(PAY_CARD_RADIUS))
            .background(WxColor.card),
    ) {
        Text(
            text = "收款到账通知",
            fontSize = PAY_CARD_TITLE_SIZE,
            color = WxColor.ink,
            modifier = Modifier.padding(start = PAY_CARD_PAD, top = PAY_RECV_TITLE_TOP),
        )
        Text(
            text = "收款金额",
            fontSize = PAY_LABEL_SIZE,
            color = WxColor.value,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = PAY_RECV_LABEL_TOP),
        )
        Text(
            text = "¥ 20.00",
            fontSize = PAY_AMOUNT_SIZE,
            fontWeight = FontWeight.Bold,
            color = WxColor.ink,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = PAY_RECV_AMOUNT_TOP),
        )
        PaymentSummaryRow(
            label = "汇总",
            value = "今日第1笔收款，共计 ¥ 20.00",
            modifier = Modifier.padding(
                start = PAY_CARD_PAD,
                end = PAY_CARD_PAD,
                top = PAY_RECV_SUMMARY_TOP,
            ),
        )
        PaymentSummaryRow(
            label = "备注",
            value = "收款成功，已存入零钱。点击可查看详情",
            modifier = Modifier.padding(
                start = PAY_CARD_PAD,
                end = PAY_CARD_PAD,
                top = PAY_RECV_NOTE_TOP,
            ),
        )
        Spacer(Modifier.height(PAY_RECV_DIVIDER_TOP))
        WxDivider(color = WxColor.divider)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(PAY_RECV_LEDGER_H)
                .clickable(onClick = onClick)
                .padding(horizontal = PAY_CARD_PAD),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "收款小账本",
                fontSize = PAY_ROW_SIZE,
                color = WxColor.ink,
            )
            Spacer(Modifier.weight(1f))
            Icon(
                imageVector = WxIcons.Common.ChevronRight,
                contentDescription = null,
                tint = WxColor.chevron,
                modifier = Modifier.size(width = PAY_CHEVRON_W, height = PAY_CHEVRON_H),
            )
        }
    }
}

/** 汇总 / 备注行：左侧固定宽标签 13sp #999999，右侧正文 17sp #191919。 */
@Composable
private fun PaymentSummaryRow(label: String, value: String, modifier: Modifier = Modifier) {
    Row(
        modifier = modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            fontSize = PAY_LABEL_SIZE,
            color = WxColor.value,
            modifier = Modifier.width(PAY_SUMMARY_LABEL_W),
        )
        Text(
            text = value,
            fontSize = PAY_SUMMARY_VALUE_SIZE,
            color = WxColor.ink,
            modifier = Modifier.weight(1f),
        )
    }
}

/* ---------------- 账单卡（¥3.88 + 公益行） ---------------- */

@Composable
private fun PaymentBillCard(onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = PAY_CARD_SIDE)
            .clip(RoundedCornerShape(PAY_CARD_RADIUS))
            .background(WxColor.card),
    ) {
        // 顶部来源行：绿色中性图标 + 标题（稿面标题不可辨，按语义补「支付账单」）
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(PAY_BILL_HEADER_H)
                .padding(start = PAY_BILL_ICON_START, end = PAY_CARD_PAD),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(PAY_BILL_ICON_SIZE)
                    .clip(CircleShape)
                    .background(WxColor.switchOn),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = WxIcons.Wallet.Wallet,
                    contentDescription = null,
                    tint = WxColor.white,
                    modifier = Modifier.size(PAY_BILL_ICON_GLYPH),
                )
            }
            Spacer(Modifier.width(PAY_BILL_ICON_GAP))
            Text(
                text = "支付账单",
                fontSize = PAY_BILL_TITLE_SIZE,
                color = WxColor.ink,
            )
        }
        WxDivider(color = WxColor.divider)

        Text(
            text = "¥ 3.88",
            fontSize = PAY_AMOUNT_SIZE,
            fontWeight = FontWeight.Bold,
            color = WxColor.ink,
            textAlign = TextAlign.Center,
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = PAY_BILL_AMOUNT_TOP),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = PAY_BILL_DETAIL_TOP)
                .clickable(onClick = onClick),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "账单详情",
                fontSize = PAY_LABEL_SIZE,
                color = WxColor.link,
            )
            Spacer(Modifier.width(PAY_BILL_DETAIL_GAP))
            Icon(
                imageVector = WxIcons.Common.ChevronRight,
                contentDescription = null,
                tint = WxColor.link,
                modifier = Modifier.size(PAY_BILL_DETAIL_CHEVRON),
            )
        }

        Spacer(Modifier.height(PAY_BILL_CHARITY_TOP))
        WxDivider(color = WxColor.divider)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(PAY_BILL_CHARITY_H)
                .clickable(onClick = onClick)
                .padding(horizontal = PAY_BILL_ICON_START),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = WxIcons.Shop.Heart,
                contentDescription = null,
                tint = WxColor.switchOn,
                modifier = Modifier.size(PAY_CHARITY_ICON_SIZE),
            )
            Spacer(Modifier.width(PAY_CHARITY_ICON_GAP))
            Text(
                text = "你光盘，我捐餐，一起做好事",
                fontSize = PAY_ROW_SIZE,
                color = WxColor.ink,
            )
            Spacer(Modifier.weight(1f))
            Icon(
                imageVector = WxIcons.Common.ChevronRight,
                contentDescription = null,
                tint = WxColor.chevron,
                modifier = Modifier.size(width = PAY_CHEVRON_W, height = PAY_CHEVRON_H),
            )
        }
    }
}

/* ---------------- 底部固定操作栏（四格） ---------------- */

@Composable
private fun PaymentActionBar(onToast: () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.chatBar)
            .navigationBarsPadding(),
    ) {
        // 顶 1px hairline（稿面 #E5E5E5，复用同值令牌 switchOff）
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(PAY_BAR_HAIRLINE)
                .background(WxColor.switchOff),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(PAY_BAR_H),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            // 第一格：键盘图标（稿面 48dp 宽，图标约 26dp）
            Box(
                modifier = Modifier
                    .width(PAY_BAR_KEY_CELL_W)
                    .fillMaxHeight()
                    .clickable(onClick = onToast),
                contentAlignment = Alignment.Center,
            ) {
                PaymentKeyboardIcon(modifier = Modifier.size(PAY_BAR_KEY_ICON))
            }
            PaymentBarDivider()
            PaymentBarCell(text = "我的账单", modifier = Modifier.weight(1f), onClick = onToast)
            PaymentBarDivider()
            PaymentBarCell(text = "支付服务", modifier = Modifier.weight(1f), onClick = onToast)
            PaymentBarDivider()
            PaymentBarCell(text = "优惠", modifier = Modifier.weight(1f), onClick = onToast)
        }
        // 稿面底部 home indicator 安全区（内容行 52dp 之下约 24dp 同色底）
        Spacer(Modifier.height(PAY_BAR_BOTTOM_SPACE))
    }
}

@Composable
private fun PaymentBarCell(text: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Box(
        modifier = modifier
            .fillMaxHeight()
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            fontSize = PAY_BAR_TEXT_SIZE,
            color = WxColor.ink,
        )
    }
}

@Composable
private fun PaymentBarDivider() {
    Box(
        modifier = Modifier
            .width(PAY_BAR_DIVIDER_W)
            .height(PAY_BAR_DIVIDER_H)
            .background(WxColor.switchOff),
    )
}

/**
 * 底部栏第一格键盘/九宫格图标（稿面为圆框 + 6 个小方块 + 底部横条）。
 * 组件库无同形图标，按任务允许在底部栏私有 composable 内用 Canvas + 令牌绘制。
 */
@Composable
private fun PaymentKeyboardIcon(modifier: Modifier = Modifier) {
    Canvas(modifier = modifier) {
        val stroke = PAY_KEY_STROKE.toPx()
        drawCircle(
            color = WxColor.ink,
            radius = size.minDimension / 2f - stroke / 2f,
            style = Stroke(width = stroke),
        )
        val square = PAY_KEY_SQUARE.toPx()
        val gap = PAY_KEY_GAP.toPx()
        val gridW = 3 * square + 2 * gap
        val startX = (size.width - gridW) / 2f
        val startY = size.height * PAY_KEY_GRID_TOP_RATIO
        repeat(2) { row ->
            repeat(3) { col ->
                drawRect(
                    color = WxColor.ink,
                    topLeft = Offset(startX + col * (square + gap), startY + row * (square + gap)),
                    size = Size(square, square),
                )
            }
        }
        val barW = PAY_KEY_BAR_W.toPx()
        val barH = PAY_KEY_BAR_H.toPx()
        drawRoundRect(
            color = WxColor.ink,
            topLeft = Offset((size.width - barW) / 2f, size.height * PAY_KEY_BAR_TOP_RATIO),
            size = Size(barW, barH),
            cornerRadius = CornerRadius(barH / 2f, barH / 2f),
        )
    }
}

/* ---------------- 页面私有尺寸常量（稿面实测 dp/sp） ---------------- */

private val PAY_NAV_SPEAKER_SIZE = 14.dp
private val PAY_NAV_ICON_SIZE = 22.dp
private val PAY_NAV_ICON_GAP = 16.dp

private val PAY_TS_SIZE = 12.sp
private val PAY_TS_TOP = 16.dp
private val PAY_TS_TO_CARD = 17.dp
private val PAY_TS2_TO_CARD = 12.dp
private val PAY_CARD_GAP = 24.dp
private val PAY_CONTENT_BOTTOM = 10.dp

private val PAY_CARD_SIDE = 16.dp
private val PAY_CARD_RADIUS = 6.dp
private val PAY_CARD_PAD = 16.dp
private val PAY_CARD_TITLE_SIZE = 17.sp
private val PAY_LABEL_SIZE = 13.sp
private val PAY_ROW_SIZE = 17.sp
private val PAY_SUMMARY_VALUE_SIZE = 15.sp
private val PAY_AMOUNT_SIZE = 36.sp
private val PAY_CHEVRON_W = 8.dp
private val PAY_CHEVRON_H = 14.dp

private val PAY_RECV_TITLE_TOP = 15.dp
private val PAY_RECV_LABEL_TOP = 22.dp
private val PAY_RECV_AMOUNT_TOP = 14.dp
private val PAY_RECV_SUMMARY_TOP = 9.dp
private val PAY_RECV_NOTE_TOP = 9.dp
private val PAY_RECV_DIVIDER_TOP = 23.dp
private val PAY_RECV_LEDGER_H = 40.dp
private val PAY_SUMMARY_LABEL_W = 44.dp

private val PAY_BILL_HEADER_H = 58.dp
private val PAY_BILL_ICON_START = 18.dp
private val PAY_BILL_ICON_SIZE = 20.dp
private val PAY_BILL_ICON_GLYPH = 12.dp
private val PAY_BILL_ICON_GAP = 10.dp
private val PAY_BILL_TITLE_SIZE = 15.sp
private val PAY_BILL_AMOUNT_TOP = 75.dp
private val PAY_BILL_DETAIL_TOP = 12.dp
private val PAY_BILL_DETAIL_GAP = 4.dp
private val PAY_BILL_DETAIL_CHEVRON = 12.dp
private val PAY_BILL_CHARITY_TOP = 41.dp
private val PAY_BILL_CHARITY_H = 56.dp
private val PAY_CHARITY_ICON_SIZE = 18.dp
private val PAY_CHARITY_ICON_GAP = 12.dp

private val PAY_BAR_HAIRLINE = 1.dp
private val PAY_BAR_H = 52.dp
private val PAY_BAR_BOTTOM_SPACE = 24.dp
private val PAY_BAR_KEY_CELL_W = 48.dp
private val PAY_BAR_KEY_ICON = 26.dp
private val PAY_BAR_DIVIDER_W = 1.dp
private val PAY_BAR_DIVIDER_H = 32.dp
private val PAY_BAR_TEXT_SIZE = 17.sp

private val PAY_KEY_STROKE = 1.5.dp
private val PAY_KEY_SQUARE = 2.2.dp
private val PAY_KEY_GAP = 1.3.dp
private val PAY_KEY_GRID_TOP_RATIO = 0.27f
private val PAY_KEY_BAR_W = 5.dp
private val PAY_KEY_BAR_H = 1.8.dp
private val PAY_KEY_BAR_TOP_RATIO = 0.72f
