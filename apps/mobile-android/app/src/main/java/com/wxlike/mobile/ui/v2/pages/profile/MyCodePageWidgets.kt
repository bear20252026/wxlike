package com.wxlike.mobile.ui.v2.pages.profile

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxCard

/**
 * 「我的二维码」页正文：白卡 + 200dp 方形灰块占位（radius 8）+ 昵称/ID + 保存图片按钮。
 * 本文件只放 Composable 子组件；昵称/ID 展示由 [myCodeDisplayName] / [myCodeIdLine] 归一。
 */
@Composable
internal fun ColumnScope.MyCodeContent(
    name: String,
    idLine: String,
    onSave: () -> Unit,
) {
    Column(
        Modifier
            .weight(1f)
            .fillMaxWidth()
            .verticalScroll(rememberScrollState())
            .padding(vertical = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        // 白卡：200dp 方形灰块占位 + 昵称/ID（WxCard 自带左右 8dp 外距）
        WxCard {
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp, vertical = 24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                // 二维码灰块占位：200dp 方形、圆角 8（等价规范 WxPlaceholder：#CED4DA）
                Box(
                    Modifier
                        .size(200.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(WxColor.placeholder),
                )
                Spacer(Modifier.height(16.dp))
                Text(name, style = WxType.rowTitle)
                Text(
                    idLine,
                    style = WxType.idText,
                    modifier = Modifier.padding(top = 4.dp),
                )
                Spacer(Modifier.height(12.dp))
                Text(
                    "扫一扫上面的二维码，加我为朋友",
                    style = WxType.caption,
                    textAlign = TextAlign.Center,
                )
            }
        }

        Spacer(Modifier.height(16.dp))

        // 个人名片码契约缺 EE-5/SE-2：保存仅给「演示数据」提示，不把登录票当名片码
        WxButtons.WxGreenButton(
            text = "保存图片",
            onClick = onSave,
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 8.dp),
        )
        Spacer(Modifier.height(20.dp))
    }
}
