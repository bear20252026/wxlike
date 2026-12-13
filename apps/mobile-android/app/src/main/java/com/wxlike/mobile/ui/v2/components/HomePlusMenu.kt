package com.wxlike.mobile.ui.v2.components

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import com.wxlike.mobile.ui.v2.WxColor
import kotlinx.coroutines.delay

/**
 * 首页右上角“+”锚定深色菜单（D7：独立组件，开合状态内聚在组件内，无需 ViewModel）。
 *
 * 行为：
 *  - 点击“+”在其下方弹出近黑灰圆角菜单，右上角小三角指向“+”；
 *  - Popup focusable，点击菜单外部 / 返回键即收起；**不使用全屏遮罩压暗**；
 *  - 轻量锚定进出场动画（淡入 + 右上角缩放）；
 *  - 四行纵向：发起群聊 / 添加朋友 / 扫一扫 / 收付款，白色线性图标 + 白字 + 细分隔线；
 *  - 点击动作经 [HomePlusMenuLogic.resolve] 解析：可路由的回调给 ChatsPage 导航，
 *    无真实能力（发起群聊）回调 Blocked 原因，由页面 toast，不伪造群创建。
 *
 * 图标仅用公共入口 [WxIcons]（D9）。
 */
@Composable
fun HomePlusMenu(
    onAction: (HomeMenuAction) -> Unit,
    modifier: Modifier = Modifier,
) {
    var open by remember { mutableStateOf(false) }
    // mounted 控制 Popup 挂载，保证退出动画播完再移除窗口。
    var mounted by remember { mutableStateOf(false) }
    LaunchedEffect(open) { if (open) mounted = true }
    LaunchedEffect(open) { if (!open) { delay(130); mounted = false } }

    Box(modifier = modifier) {
        WxButtons.WxNavIconButton(
            onClick = { open = !open },
            icon = WxIcons.Nav.PlusCircle,
            contentDescription = "发起",
        )

        if (mounted) {
            val density = LocalDensity.current
            Popup(
                alignment = Alignment.TopEnd,
                // 锚定在“+”按钮顶缘下方 44dp（按钮 36dp + 8dp 间距），右缘对齐。
                offset = IntOffset(0, with(density) { 44.dp.roundToPx() }),
                onDismissRequest = { open = false },
                properties = PopupProperties(focusable = true, dismissOnBackPress = true),
            ) {
                AnimatedVisibility(
                    visible = open,
                    enter = fadeIn(tween(140)) +
                        scaleIn(initialScale = 0.92f, transformOrigin = TransformOrigin(1f, 0f)),
                    exit = fadeOut(tween(110)) +
                        scaleOut(targetScale = 0.92f, transformOrigin = TransformOrigin(1f, 0f)),
                ) {
                    Box {
                        Column(
                            Modifier
                                .width(196.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(WxColor.ink)
                                .padding(vertical = 4.dp),
                        ) {
                            HomePlusMenuLogic.actions().forEachIndexed { index, action ->
                                if (index > 0) {
                                    Box(
                                        Modifier
                                            .fillMaxWidth()
                                            .padding(start = 50.dp)
                                            .height(0.5.dp)
                                            .background(WxColor.white.copy(alpha = 0.12f)),
                                    )
                                }
                                Row(
                                    Modifier
                                        .fillMaxWidth()
                                        .height(48.dp)
                                        .clickable {
                                            open = false
                                            onAction(action)
                                        }
                                        .padding(horizontal = 16.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Icon(
                                        action.icon(),
                                        contentDescription = action.label,
                                        tint = WxColor.white,
                                        modifier = Modifier.size(20.dp),
                                    )
                                    Spacer(Modifier.width(14.dp))
                                    Text(
                                        action.label,
                                        color = WxColor.white,
                                        fontSize = 15.sp,
                                        maxLines = 1,
                                    )
                                }
                            }
                        }
                        // 顶部小三角，指向右上角“+”。
                        Box(
                            Modifier
                                .align(Alignment.TopEnd)
                                .padding(end = 22.dp)
                                .offset(y = (-4).dp)
                                .size(10.dp)
                                // Modifier.rotate 入参为角度 Float（非 Dp）；45° 小三角。
                                .rotate(45f)
                                .background(WxColor.ink),
                        )
                    }
                }
            }
        }
    }
}

/** 菜单动作 → 现有公共图标（仅 WxIcons，D9）。 */
private fun HomeMenuAction.icon() = when (key) {
    HomePlusMenuLogic.KEY_GROUP -> WxIcons.Contacts.GroupChat
    HomePlusMenuLogic.KEY_ADD_FRIEND -> WxIcons.Contacts.NewFriend
    HomePlusMenuLogic.KEY_SCAN -> WxIcons.Discover.Scan
    HomePlusMenuLogic.KEY_PAY -> WxIcons.Wallet.Wallet
    else -> WxIcons.Nav.More
}
