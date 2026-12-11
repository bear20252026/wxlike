package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow

/**
 * v4 个人资料（设计稿 16-个人资料.png，400×890dp 画布，dp=px/3）。
 *
 * 稿面实测（measure_v4.py）：
 * - 首组白卡顶 y94.7dp（紧贴导航栏，gapTop=0）；行高 55.6→56dp；组间 8dp。
 * - 组一 9 行：头像 / 名字(Bear) / 性别(男) / 地区(爱沙尼亚) / 手机号(159******25) /
 *   WxLike 号(wxlike_ 前缀，品牌中性化) / 我的二维码(QR 22dp) / 拍一拍 / 签名(未填写)。
 * - 组二：来电铃声(背景声音)；组三：我的地址 / 我的发票抬头。
 * - 组四：稿面末行文字被裁切仅露一个「豆」字，按语义补中性行「更多资料」（稿面不可见、语义补）。
 * - 头像尾槽 32×32dp、圆角 6dp 中性灰块；右侧值 17sp #999999，chevron 8×14dp。
 *
 * 交互：头像行 / 名字行 toast「演示模式」（不弹系统选图）；其余行同样仅 toast，不伪造成功。
 */
@Composable
fun ProfileEditPage(nav: WxNav) {
    val toast = LocalWxToast.current

    WxScreen(bg = WxColor.pageBg) {
        WxNavBar("个人资料", onBack = { nav.pop() })

        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState()),
        ) {
            // 组一：头像 / 名字 / 性别 / 地区 / 手机号 / WxLike 号 / 我的二维码 / 拍一拍 / 签名
            WxSettingsGroup(gapTop = 0.dp) {
                WxSettingsRow(
                    label = "头像",
                    onClick = { toast("演示模式") },
                    trailing = {
                        // 稿面头像右侧 32dp、圆角 6dp 中性占位块（不加载真实图片）
                        Box(
                            modifier = Modifier
                                .size(PROFILE_AVATAR_SIZE)
                                .clip(RoundedCornerShape(PROFILE_AVATAR_RADIUS))
                                .background(WxColor.placeholder),
                        )
                    },
                )
                WxSettingsRow(
                    label = "名字",
                    value = "Bear",
                    onClick = { toast("演示模式") },
                )
                WxSettingsRow(
                    label = "性别",
                    value = "男",
                    onClick = { toast("演示模式") },
                )
                WxSettingsRow(
                    label = "地区",
                    value = "爱沙尼亚",
                    onClick = { toast("演示模式") },
                )
                WxSettingsRow(
                    label = "手机号",
                    value = "159******25",
                    onClick = { toast("演示模式") },
                )
                WxSettingsRow(
                    label = "WxLike 号",
                    value = "wxlike_bear",
                    onClick = { toast("演示模式") },
                )
                WxSettingsRow(
                    label = "我的二维码",
                    onClick = { toast("演示模式") },
                    trailing = {
                        Icon(
                            imageVector = WxIconsV4.Nav.QrCode,
                            contentDescription = null,
                            tint = WxColor.value,
                            modifier = Modifier.size(PROFILE_QR_ICON_SIZE),
                        )
                    },
                )
                WxSettingsRow(
                    label = "拍一拍",
                    onClick = { toast("演示模式") },
                )
                WxSettingsRow(
                    label = "签名",
                    value = "未填写",
                    onClick = { toast("演示模式") },
                    showDivider = false,
                )
            }

            // 组二：来电铃声（稿面 606.7–662.3dp，独立成组）
            WxSettingsGroup {
                WxSettingsRow(
                    label = "来电铃声",
                    value = "背景声音",
                    onClick = { toast("演示模式") },
                    showDivider = false,
                )
            }

            // 组三：我的地址 / 我的发票抬头（稿面 670.7–782.3dp）
            WxSettingsGroup {
                WxSettingsRow(
                    label = "我的地址",
                    onClick = { toast("演示模式") },
                )
                WxSettingsRow(
                    label = "我的发票抬头",
                    onClick = { toast("演示模式") },
                    showDivider = false,
                )
            }

            // 组四：稿面该行文字被裁切仅露一个「豆」字（y790.7–846.3dp），
            // 按语义补中性行「更多资料」；登记为「稿面不可见、语义补」。
            WxSettingsGroup {
                WxSettingsRow(
                    label = "更多资料",
                    onClick = { toast("演示模式") },
                    showDivider = false,
                )
            }

            Spacer(Modifier.height(PROFILE_BOTTOM_SPACE))
        }
    }
}

/* 页面私有尺寸常量（稿面实测 dp；行高/分组/字号/chevron 走 WxSettings 组件） */
private val PROFILE_AVATAR_SIZE = 32.dp
private val PROFILE_AVATAR_RADIUS = 6.dp
private val PROFILE_QR_ICON_SIZE = 22.dp
private val PROFILE_BOTTOM_SPACE = 16.dp
