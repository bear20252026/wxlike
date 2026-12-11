package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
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
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow

/**
 * v4 二级页：账号安全（设计稿 15-账号安全.png，400×890dp 画布）。
 * 组 1 密码（已设置）/ 声音锁（暂未开启）；组 2 应急联系人 / 登录过的设备 / 更多安全设置；
 * 组 3 WxLike 安全中心 + 下方说明。品牌词中性化（微信安全中心→WxLike 安全中心）。
 * 稿面无红字危险操作行（任务提示中的「注销账号/红字」未出现在本稿，以稿面为准）。
 * 行点击仅 toast「演示模式」。
 */
@Composable
fun AccountSecurityPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar("账号安全", onBack = { nav.pop() })

        WxSettingsGroup(gapTop = 0.dp) {
            AccountPasswordRow(value = "已设置", onClick = { toast("演示模式") })
            WxSettingsRow(
                label = "声音锁",
                value = "暂未开启",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }

        WxSettingsGroup {
            WxSettingsRow(
                label = "应急联系人",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "登录过的设备",
                onClick = { toast("演示模式") },
            )
            WxSettingsRow(
                label = "更多安全设置",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }

        WxSettingsGroup {
            WxSettingsRow(
                label = "WxLike 安全中心",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }

        Text(
            text = "如果遇到账号信息泄漏、忘记密码、诈骗等账号问题，可前往 WxLike 安全中心。",
            fontSize = 13.sp,
            lineHeight = 18.2.sp,
            color = WxColor.value,
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, top = 8.dp),
        )
    }
}

/**
 * 「密码」行：稿面标签左缘实测 50dp（其余行均为 16dp，属稿面独有缩进），
 * 其余几何与 [WxSettingsRow] 一致（56dp 行高、右侧值 + 8×14 chevron、1px 缩进分割线）。
 */
@Composable
private fun AccountPasswordRow(value: String, onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.card),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(56.dp)
                .clickable(onClick = onClick)
                .padding(start = 50.dp, end = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "密码",
                fontSize = 17.sp,
                color = WxColor.ink,
            )
            Spacer(Modifier.weight(1f))
            Text(
                text = value,
                fontSize = 17.sp,
                color = WxColor.value,
            )
            Spacer(Modifier.width(8.dp))
            Icon(
                WxIcons.Common.ChevronRight,
                contentDescription = null,
                tint = WxColor.chevron,
                modifier = Modifier.size(width = 8.dp, height = 14.dp),
            )
        }
        WxDivider(insetStart = 16.dp, color = WxColor.divider)
    }
}
