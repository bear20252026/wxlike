package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow

/**
 * v4 二级页：个人信息与权限（设计稿 14-个人信息与权限.png，400×890dp 画布）。
 * 三组纯 chevron 行：授权管理 / 个性化广告管理 / 个人信息浏览与导出；
 * 底部居中两枚蓝色协议链接（《隐私保护指引摘要》《隐私保护指引》）。
 * 点击仅 toast「演示模式」。
 */
@Composable
fun PrivacyPermissionsPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar("个人信息与权限", onBack = { nav.pop() })

        WxSettingsGroup(gapTop = 0.dp) {
            WxSettingsRow(
                label = "授权管理",
                onClick = { toast("演示模式") },
            )
        }

        WxSettingsGroup {
            WxSettingsRow(
                label = "个性化广告管理",
                onClick = { toast("演示模式") },
            )
        }

        WxSettingsGroup {
            WxSettingsRow(
                label = "个人信息浏览与导出",
                onClick = { toast("演示模式") },
                showDivider = false,
            )
        }

        Spacer(Modifier.weight(1f))

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = 18.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterHorizontally),
        ) {
            Text(
                text = "《隐私保护指引摘要》",
                fontSize = 13.sp,
                color = WxColor.link,
                modifier = Modifier.clickable { toast("演示模式") },
            )
            Text(
                text = "《隐私保护指引》",
                fontSize = 13.sp,
                color = WxColor.link,
                modifier = Modifier.clickable { toast("演示模式") },
            )
        }
    }
}
