package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.components.WxCard
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSectionLabel
import com.wxlike.mobile.ui.v2.components.WxTextField
import com.wxlike.mobile.ui.v2.components.WxDarkScreen
import kotlinx.coroutines.delay

// E 组：服务 / 收付款 / 转账 / 红包 / 视频通话（负责人：子代理 E）
//
// 数据状态（依据 docs/ui-v2-contract-matrix.md）：
// - WalletPage / PayPage / TransferPage / RedPacketPage：PARTIAL（EE-2：commerce.* 未进
//   cmd catalog 与 FFI 导出；server 端点与契约已有，Android 无封装）。一律演示态，
//   资金写操作（支付/转账/领取/改发）禁用或仅 toast，绝不伪造成功。
// - CallPage：PARTIAL（EE-2：call.* 未进 FFI；SE-3：通话媒体面缺失）。计时/静音/翻转等
//   纯本地交互可演示，挂断仅关闭演示页，不模拟“已接通”。

/* ================================================================== 服务（钱包） */

/** 演示余额：仅本文件 private val，不代表真实资产，也不随任何操作变动。 */
private val wxWalletDemoBalance = "12,860.24"

/**
 * 服务（钱包）：v3 1:1 还原设计稿 05-服务.png。
 * 顶栏（返回 / 服务 / 更多）+ 绿卡（收付款 / 钱包）+ 四张白卡网格
 * （金融理财 / 生活服务 / 交通出行 / 购物消费）。
 * 演示态：网格点击统一 LocalWxToast「演示数据」；收付款保持跳 PAY。
 */
@Composable
fun WalletPage(nav: WxNav) {
    val toast = LocalWxToast.current

    WxScreen {
        WalletTopBar(
            onBack = { nav.pop() },
            onMore = { toast("演示数据") },
        )

        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(top = 20.dp, bottom = 12.dp),
        ) {
            // v4 17 支付会话真实入口：服务页「支付消息」行（仅本 WalletPage 新增，不改其他页面）
            WxCard {
                WxCell(
                    label = "支付消息",
                    icon = {
                        Icon(
                            WxIcons.Moments.ChatBubble,
                            contentDescription = null,
                            tint = WxColor.brandGreen,
                            modifier = Modifier.size(24.dp),
                        )
                    },
                    showChevron = true,
                    border = false,
                    onClick = { nav.push(WxPage.PAY_CHAT) },
                )
            }

            Spacer(Modifier.height(10.dp))

            WalletGreenCard(
                onPay = { nav.push(WxPage.PAY) },
                onWallet = { toast("演示数据") },
            )

            Spacer(Modifier.height(10.dp))
            WalletGridCard(
                title = "金融理财",
                onCell = { toast("演示数据") },
                items = listOf(
                    WalletGridItem(WxIcons.Wallet.CreditCard, "信用卡还款", WxColor.brandGreen),
                    WalletGridItem(WxIcons.Wallet.Finance, "理财通", WxColor.brandBlue),
                    WalletGridItem(WxIcons.Wallet.Insurance, "保险服务", WxColor.brandOrange),
                ),
            )

            Spacer(Modifier.height(10.dp))
            WalletGridCard(
                title = "生活服务",
                onCell = { toast("演示数据") },
                items = listOf(
                    WalletGridItem(WxIcons.Wallet.PhoneRecharge, "手机充值", WxColor.blue),
                    WalletGridItem(WxIcons.Wallet.Utility, "生活缴费", WxColor.green),
                    WalletGridItem(WxIcons.Wallet.Points, "积分充值", WxColor.brandBlueSoft),
                    WalletGridItem(WxIcons.Wallet.City, "城市服务", WxColor.green),
                    WalletGridItem(WxIcons.Wallet.Charity, "公益", WxColor.brandRed),
                    WalletGridItem(WxIcons.Wallet.Medical, "医疗健康", WxColor.orange),
                ),
            )

            Spacer(Modifier.height(10.dp))
            WalletGridCard(
                title = "交通出行",
                onCell = { toast("演示数据") },
                items = listOf(
                    WalletGridItem(WxIcons.Wallet.Travel, "出行服务", WxColor.brandBlueDeep),
                    WalletGridItem(WxIcons.Wallet.Train, "火车票机票", WxColor.brandGreenLight),
                    WalletGridItem(WxIcons.Wallet.Hotel, "酒店民宿", WxColor.green),
                ),
            )

            Spacer(Modifier.height(10.dp))
            WalletGridCard(
                title = "购物消费",
                onCell = { toast("演示数据") },
                items = listOf(
                    WalletGridItem(WxIcons.Wallet.ShoppingBag, "品质购物", WxColor.orange),
                    WalletGridItem(WxIcons.Wallet.Coupon, "本地生活", WxColor.red),
                    WalletGridItem(WxIcons.Wallet.Gift, "电影演出", WxColor.blue),
                ),
            )
        }
    }
}

/** 05 顶栏（BT-05-15/16）：44dp、page 底、底 1px #F0F0F0；左 WxIcons.Nav.Back、居中 17sp SemiBold、右 WxIcons.Nav.More。 */
@Composable
private fun WalletTopBar(onBack: () -> Unit, onMore: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(WxDimen.navHeight)
            .background(WxColor.page),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxButtons.WxNavIconButton(
                icon = WxIcons.Nav.Back,
                contentDescription = "返回",
                onClick = onBack,
            )
            Spacer(Modifier.weight(1f))
            WxButtons.WxNavIconButton(
                icon = WxIcons.Nav.More,
                contentDescription = "更多",
                onClick = onMore,
            )
        }
        Text(
            text = "服务",
            style = WxType.navTitle,
            modifier = Modifier.align(Alignment.Center),
        )
        Box(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .height(1.dp)
                .background(WxColor.hair),
        )
    }
}

/** 05 顶部绿卡（BT-05-17）：#56AC6F、左右外距 8dp、圆角 8dp、高 128dp；左收付款、右钱包（含 ¥ ***）。 */
@Composable
private fun WalletGreenCard(onPay: () -> Unit, onWallet: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = WxDimen.cardPad)
            .height(128.dp)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(WxColor.greenCard),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(top = 32.dp),
        ) {
            WalletGreenCell(
                icon = WxIcons.Wallet.ScanFrame,
                label = "收付款",
                onClick = onPay,
                modifier = Modifier.weight(1f),
            )
            WalletGreenCell(
                icon = WxIcons.Wallet.Wallet,
                label = "钱包",
                sublabel = "¥ ***",
                onClick = onWallet,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

/** 绿卡内两列格（BT-05-01/02）：白色 28dp 图标 + 15sp 白字；右列可带 12sp 副标题；按压 12% 黑罩。 */
@Composable
private fun WalletGreenCell(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    sublabel: String? = null,
    modifier: Modifier = Modifier,
) {
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    Column(
        modifier = modifier
            .fillMaxHeight()
            .clip(RoundedCornerShape(8.dp))
            .background(if (pressed) Color.Black.copy(alpha = 0.12f) else Color.Transparent)
            .clickable(
                interactionSource = interaction,
                indication = null,
                onClick = onClick,
            ),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Top,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = label,
            tint = WxColor.white,
            modifier = Modifier.size(28.dp),
        )
        Spacer(Modifier.height(8.dp))
        Text(
            text = label,
            style = WxType.rowTitle.copy(fontSize = 15.sp, color = WxColor.white),
        )
        if (sublabel != null) {
            Spacer(Modifier.height(2.dp))
            Text(
                text = sublabel,
                style = WxType.caption.copy(color = WxColor.white),
            )
        }
    }
}

/** 05 白卡网格（BT-05-03~14）：卡内标题 + 4 列节奏网格；3 项行占前 3 列，对齐设计稿列中心 53/137/221/306dp。 */
@Composable
private fun WalletGridCard(
    title: String,
    items: List<WalletGridItem>,
    onCell: () -> Unit,
) {
    WxCard {
        WxSectionLabel(title)
        Spacer(Modifier.height(4.dp))
        val rows = items.chunked(WALLET_GRID_COLUMNS)
        rows.forEachIndexed { rowIndex, rowItems ->
            Row(modifier = Modifier.fillMaxWidth()) {
                rowItems.forEach { item ->
                    WxButtons.WxWalletActionCell(
                        icon = item.icon,
                        label = item.label,
                        tint = item.tint,
                        onClick = onCell,
                        // 05 网格标签清单标 13sp（组件默认 12sp），12 个格子统一在此调用处显式传 13sp。
                        labelSize = 13.sp,
                        modifier = Modifier.weight(1f),
                    )
                }
                repeat(WALLET_GRID_COLUMNS - rowItems.size) {
                    Spacer(Modifier.weight(1f))
                }
            }
            if (rowIndex != rows.lastIndex) {
                Spacer(Modifier.height(6.dp))
            }
        }
        Spacer(Modifier.height(14.dp))
    }
}

private data class WalletGridItem(
    val icon: ImageVector,
    val label: String,
    val tint: Color,
)

/** 05 网格统一按 4 列节奏排布（金融/交通/购物为 3 项，占前 3 列）。 */
private const val WALLET_GRID_COLUMNS = 4

/* ================================================================== 收付款 */

/** E 组二级页统一顶栏：44dp、page 底、底 1px #F0F0F0；左 WxIcons.Nav.Back、居中 17sp SemiBold。 */
@Composable
private fun EPageTopBar(title: String, onBack: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(WxDimen.navHeight)
            .background(WxColor.page),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxButtons.WxNavIconButton(
                icon = WxIcons.Nav.Back,
                contentDescription = "返回",
                onClick = onBack,
            )
        }
        Text(
            text = title,
            style = WxType.navTitle,
            modifier = Modifier.align(Alignment.Center),
        )
        Box(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .height(1.dp)
                .background(WxColor.hair),
        )
    }
}

/**
 * 收付款（24 PAY）：v3 白卡语言。收款码/付款码分段切换 + 灰块占位 + 金额/零钱/转账行；
 * 转账入口跳 TRANSFER。PARTIAL（EE-2）：支付域未接入，二维码仅视觉占位，不产生真实交易。
 */
@Composable
fun PayPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var payTab by remember { mutableStateOf(0) } // 0=收款码 1=付款码

    WxScreen {
        EPageTopBar(title = "收付款", onBack = { nav.pop() })

        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(top = 10.dp, bottom = 12.dp),
        ) {
            // 收款码 / 付款码
            WxCard {
                WxButtons.WxSegmentTab(
                    tabs = listOf("收款码", "付款码"),
                    selectedIndex = payTab,
                    onSelect = { payTab = it },
                    modifier = Modifier.padding(top = 6.dp),
                )
                Spacer(Modifier.height(14.dp))
                Box(
                    modifier = Modifier
                        .align(Alignment.CenterHorizontally)
                        .size(168.dp)
                        .clip(RoundedCornerShape(WxDimen.cardRadius))
                        .background(WxColor.placeholder),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = if (payTab == 0) WxIcons.Me.QrCode else WxIcons.Wallet.ScanFrame,
                        contentDescription = if (payTab == 0) "收款码占位" else "付款码占位",
                        tint = WxColor.white,
                        modifier = Modifier.size(56.dp),
                    )
                }
                Spacer(Modifier.height(12.dp))
                Text(
                    text = if (payTab == 0) "扫一扫，向我付款" else "向商家付款",
                    style = WxType.rowTitle,
                    modifier = Modifier.fillMaxWidth(),
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(4.dp))
                Text(
                    text = "演示占位图形，不可用于真实收付款",
                    style = WxType.caption,
                    modifier = Modifier.fillMaxWidth(),
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(14.dp))
            }

            Spacer(Modifier.height(10.dp))

            // 金额 / 零钱 / 转账
            WxCard {
                WxCell(
                    label = "收款金额",
                    sublabel = if (payTab == 0) "演示收款 · 不产生真实资金" else "演示付款 · 不产生真实扣款",
                    showChevron = false,
                    border = false,
                    onClick = { toast("演示数据 · 支付域未接入（EE-2）") },
                )
                WxDivider(insetStart = WxDimen.pagePad)
                WxCell(
                    label = "付款限额",
                    sublabel = "演示限额 · 以实际账户为准",
                    showChevron = false,
                    border = false,
                    onClick = { toast("演示数据 · 支付域未接入（EE-2）") },
                )
                WxDivider(insetStart = WxDimen.pagePad)
                WxCell(
                    label = "零钱",
                    sublabel = "演示余额 ¥$wxWalletDemoBalance",
                    showChevron = false,
                    border = false,
                    onClick = { toast("演示数据 · 支付域未接入（EE-2）") },
                )
                WxDivider(insetStart = WxDimen.pagePad)
                WxCell(
                    label = "转账",
                    showChevron = true,
                    border = false,
                    onClick = { nav.push(WxPage.TRANSFER) },
                )
            }

            Spacer(Modifier.height(12.dp))
            Text(
                text = "演示页面 · 支付域未接入（EE-2），不产生真实交易",
                style = WxType.caption,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp),
                textAlign = TextAlign.Center,
            )
        }
    }
}

/* ================================================================== 转账 */

/**
 * 转账（25 TRANSFER）：收款人 + 金额输入（WxTextField）+ 转账说明 + 绿色主按钮。
 * PARTIAL（EE-2）：commerce transfer 未接入；按钮仅给明确演示 toast，绝不伪造转账成功态。
 */
@Composable
fun TransferPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var amount by remember { mutableStateOf("") }
    var note by remember { mutableStateOf("") }

    WxScreen {
        EPageTopBar(title = "转账", onBack = { nav.pop() })

        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(top = 10.dp, bottom = 12.dp),
        ) {
            // 收款人
            WxCard {
                WxCell(
                    label = "Anna Chen",
                    sublabel = "WxLike 号 · anna_chen（演示）",
                    icon = { WxAvatar("Anna Chen", size = 40.dp, radius = 20.dp) },
                    showChevron = false,
                    border = false,
                    onClick = { toast("演示数据 · 收款人仅为示例") },
                )
            }

            Spacer(Modifier.height(10.dp))

            WxCard {
                // 金额输入
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = WxDimen.pagePad, vertical = 14.dp),
                    verticalAlignment = Alignment.Bottom,
                ) {
                    Text(
                        text = "¥",
                        style = WxType.bigNumber,
                        modifier = Modifier.padding(bottom = 4.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                    WxTextField(
                        value = amount,
                        onValueChange = { amount = filterWxAmountInput(it) },
                        placeholder = "0.00",
                        modifier = Modifier.weight(1f),
                        textStyle = WxType.bigNumber,
                        keyboardType = KeyboardType.Number,
                    )
                }
                WxDivider(insetStart = WxDimen.pagePad)
                // 转账说明
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = WxDimen.pagePad, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    WxTextField(
                        value = note,
                        onValueChange = { if (it.length <= 20) note = it },
                        placeholder = "添加转账说明（演示）",
                        modifier = Modifier.weight(1f),
                        textStyle = WxType.bodySm,
                    )
                    Text("${note.length}/20", style = WxType.caption)
                }
                WxDivider(insetStart = WxDimen.pagePad)
                WxButtons.WxGreenButton(
                    text = "转账",
                    onClick = { toast("演示数据 · 转账未接入（EE-2），不会真实扣款") },
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = WxDimen.pagePad, vertical = 12.dp),
                )
            }

            Spacer(Modifier.height(12.dp))
            Text(
                text = "演示页面 · commerce 转账未接入（EE-2），不产生真实资金",
                style = WxType.caption,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp),
                textAlign = TextAlign.Center,
            )
        }
    }
}

/** 金额输入过滤：仅数字与一个小数点、小数最多 2 位、整数总长封顶。 */
private fun filterWxAmountInput(raw: String): String {
    val filtered = raw.filter { it.isDigit() || it == '.' }
    val parts = filtered.split('.')
    val intPart = parts.getOrNull(0).orEmpty().take(8)
    val decPart = if (parts.size > 1) parts.drop(1).joinToString("").take(2) else null
    return if (decPart == null) intPart else "$intPart.$decPart"
}

/* ================================================================== 红包 */

/**
 * 红包（26 REDPACKET）：金额 + 祝福语输入 + 绿色主按钮 + 说明。
 * PARTIAL（EE-2）：commerce 红包未接入；发送仅给明确演示 toast，不伪造“已领取/已发送”成功态。
 */
@Composable
fun RedPacketPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var amount by remember { mutableStateOf("") }
    var message by remember { mutableStateOf("") }

    WxScreen {
        EPageTopBar(title = "红包", onBack = { nav.pop() })

        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(top = 10.dp, bottom = 12.dp),
        ) {
            WxCard {
                WxSectionLabel("红包金额")
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = WxDimen.pagePad, vertical = 10.dp),
                    verticalAlignment = Alignment.Bottom,
                ) {
                    Text(
                        text = "¥",
                        style = WxType.bigNumber,
                        modifier = Modifier.padding(bottom = 4.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                    WxTextField(
                        value = amount,
                        onValueChange = { amount = filterWxAmountInput(it) },
                        placeholder = "0.00",
                        modifier = Modifier.weight(1f),
                        textStyle = WxType.bigNumber,
                        keyboardType = KeyboardType.Number,
                    )
                }
                WxDivider(insetStart = WxDimen.pagePad)
                WxSectionLabel("祝福语")
                WxTextField(
                    value = message,
                    onValueChange = { if (it.length <= 30) message = it },
                    placeholder = "写下你的祝福（演示）",
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = WxDimen.pagePad, vertical = 10.dp),
                    textStyle = WxType.bodySm,
                )
                WxDivider(insetStart = WxDimen.pagePad)
                WxButtons.WxGreenButton(
                    text = "塞钱进红包",
                    onClick = { toast("演示数据 · 红包未接入（EE-2），不产生真实资金") },
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = WxDimen.pagePad, vertical = 12.dp),
                )
            }

            Spacer(Modifier.height(12.dp))
            Text(
                text = "演示页面 · 红包未接入（EE-2），不产生真实资金",
                style = WxType.caption,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp),
                textAlign = TextAlign.Center,
            )
        }
    }
}

/* ================================================================== 视频通话 */

/**
 * 视频通话（27 CALL）：深色全屏 + 57dp 头像灰块 + 通话状态 + 底部三个圆形控制钮。
 * PARTIAL（EE-2 / SE-3）：通话媒体面未接入；静音/扬声器为本地演示，挂断仅关闭演示页，
 * 不模拟“已接通”。
 */
@Composable
fun CallPage(nav: WxNav) {
    var muted by remember { mutableStateOf(false) }
    var speaker by remember { mutableStateOf(true) }
    var seconds by remember { mutableStateOf(0) }

    // 纯本地演示计时（不代表真实通话时长，媒体面未接入）
    LaunchedEffect(Unit) {
        while (true) {
            delay(1000)
            seconds += 1
        }
    }

    WxDarkScreen {
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxSize()
                .padding(horizontal = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Spacer(Modifier.height(40.dp))
            Box(
                modifier = Modifier
                    .size(WxDimen.avatarLg)
                    .clip(CircleShape)
                    .background(WxColor.placeholder),
            )
            Spacer(Modifier.height(14.dp))
            Text(
                text = "Anna Chen",
                style = WxType.rowTitle.copy(color = WxColor.white),
            )
            Spacer(Modifier.height(6.dp))
            Text(
                text = "未接通 · 本地计时 ${formatWxCallTime(seconds)}",
                style = WxType.caption.copy(color = WxColor.white.copy(alpha = 0.75f)),
            )
            Spacer(Modifier.height(6.dp))
            Text(
                text = "通话媒体面未接入（SE-3），不会真实接通",
                style = WxType.caption.copy(color = WxColor.white.copy(alpha = 0.55f)),
                textAlign = TextAlign.Center,
            )

            Spacer(Modifier.weight(1f))

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(bottom = 28.dp),
                horizontalArrangement = Arrangement.SpaceEvenly,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ECallCircleButton(
                    icon = WxIcons.Nav.Close,
                    label = if (muted) "已静音" else "静音",
                    active = muted,
                    onClick = { muted = !muted },
                )
                ECallCircleButton(
                    icon = WxIcons.Discover.Listen,
                    label = "扬声器",
                    active = speaker,
                    onClick = { speaker = !speaker },
                )
                ECallCircleButton(
                    icon = WxIcons.Wallet.PhoneRecharge,
                    label = "挂断",
                    active = false,
                    hangup = true,
                    onClick = { nav.pop() },
                )
            }
        }
    }
}

/** 通话底部圆形控制钮（WxButtons 风格）：52dp 圆、24dp 图标、12sp 白色标签；挂断为红底。 */
@Composable
private fun ECallCircleButton(
    icon: ImageVector,
    label: String,
    active: Boolean,
    onClick: () -> Unit,
    hangup: Boolean = false,
) {
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        modifier = Modifier.clickable(onClick = onClick),
    ) {
        Box(
            modifier = Modifier
                .size(52.dp)
                .clip(CircleShape)
                .background(
                    when {
                        hangup -> WxColor.red
                        active -> WxColor.white
                        else -> WxColor.white.copy(alpha = 0.16f)
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = if (active && !hangup) WxColor.ink else WxColor.white,
                modifier = Modifier.size(24.dp),
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = label,
            style = WxType.caption.copy(color = WxColor.white.copy(alpha = 0.85f)),
        )
    }
}

private fun formatWxCallTime(totalSeconds: Int): String =
    "%02d:%02d".format(totalSeconds / 60, totalSeconds % 60)
