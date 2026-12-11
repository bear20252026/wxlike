package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow
import com.wxlike.mobile.ui.v2.components.WxSwitch

/**
 * v4 二级页：朋友权限（设计稿 11-朋友权限.png，400×890dp 画布）。
 * 组 1 加我为朋友时需要验证（开）；组 2 添加我的方式 / 向我推荐通讯录朋友（开 + 说明）/ 常用打招呼语；
 * 分区标题「朋友权限」；组 3 仅聊天 / 动态 / 视频号 / 看一看 / WxLike 运动；组 4 通讯录黑名单。
 * 品牌词按 ui-v4-spec 第 4 节中性化（朋友圈→动态、微信运动→WxLike 运动）。
 * 开关只读演示态；行点击仅 toast「演示模式」。
 */
@Composable
fun FriendPermissionsPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar("朋友权限", onBack = { nav.pop() })

        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "加我为朋友时需要验证",
                chevron = false,
                trailing = { WxSwitch(checked = true) },
                showDivider = false,
            )
        }

        WxSettingsGroup {
            WxSettingsRow(
                label = "添加我的方式",
                onClick = { toast("演示模式") },
            )
            FriendRecommendRow()
            WxSettingsRow(
                label = "常用打招呼语",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }

        FriendSectionLabel("朋友权限")

        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "仅聊天",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "动态",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "视频号",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "看一看",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "WxLike 运动",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }

        WxSettingsGroup {
            WxSettingsRow(
                label = "通讯录黑名单",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }
    }
}

/** 组间分区标题：13sp [WxColor.attachLabel]，左 16dp，上下 8dp。 */
@Composable
private fun FriendSectionLabel(text: String) {
    Text(
        text = text,
        fontSize = 13.sp,
        lineHeight = 18.2.sp,
        color = WxColor.attachLabel,
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 16.dp, top = 8.dp, bottom = 8.dp),
    )
}

/**
 * 「向我推荐通讯录朋友」行：左侧标题 + 两行说明，右侧只读开态开关；
 * 说明文字走 [WxColor.ink3]（稿面实测浅灰 #B0B0B0，与 ink3 #B2B2B2 同族）。
 */
@Composable
private fun FriendRecommendRow() {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.card),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, top = 14.dp, bottom = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "向我推荐通讯录朋友",
                    fontSize = 17.sp,
                    color = WxColor.ink,
                )
                Spacer(Modifier.height(6.dp))
                Text(
                    text = "开启后，在「通讯录 > 新的朋友」为你推荐已经注册账号的手机联系人。",
                    fontSize = 13.sp,
                    lineHeight = 18.2.sp,
                    color = WxColor.ink3,
                )
            }
            Spacer(Modifier.width(12.dp))
            WxSwitch(checked = true)
        }
        WxDivider(insetStart = 16.dp, color = WxColor.divider)
    }
}
