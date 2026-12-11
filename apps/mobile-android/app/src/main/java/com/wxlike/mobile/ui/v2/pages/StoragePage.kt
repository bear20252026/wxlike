package com.wxlike.mobile.ui.v2.pages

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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxActionButton
import com.wxlike.mobile.ui.v2.components.WxActionStyle
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen

/**
 * v4 二级页：存储空间（设计稿 10-存储空间.png，400×890dp 画布）。
 * 顶部：分段进度条（微信已用 / 其他App已用 / 手机剩余可用）+ 图例 + 微信已用空间大数字；
 * 下方 4 张圆角分类白卡（缓存-绿按钮、聊天记录-灰按钮、资源文件-灰按钮、必要文件-无按钮）；
 * 底部裸行「其他账号占用了 189.2 MB」+ 蓝色文字清理。
 * 所有清理操作仅 toast「演示模式」，不伪造成功。
 *
 * 稿面独有色（无对应 WxColor 令牌，页面私有常量，汇报单列）：
 * [StorageAmber] 进度条「其他App已用」黄 #FFBB05；[StorageBarGray] 进度条剩余灰 #D5D5D5。
 */
private val StorageAmber = Color(0xFFFFBB05)
private val StorageBarGray = Color(0xFFD5D5D5)

@Composable
fun StoragePage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar("存储空间", onBack = { nav.pop() })

        // 顶部占用总览（稿面左右 24dp）
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 24.dp),
        ) {
            Spacer(Modifier.height(8.dp))
            // 分段进度条：稿面高约 16dp，分段宽比 4.3 : 157 : 188.7
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(16.dp)
                    .clip(RoundedCornerShape(2.dp)),
            ) {
                Box(
                    Modifier
                        .weight(4.3f)
                        .fillMaxHeight()
                        .background(WxColor.switchOn),
                )
                Box(
                    Modifier
                        .weight(157f)
                        .fillMaxHeight()
                        .background(StorageAmber),
                )
                Box(
                    Modifier
                        .weight(188.7f)
                        .fillMaxHeight()
                        .background(StorageBarGray),
                )
            }

            // 图例
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 5.dp),
                horizontalArrangement = Arrangement.spacedBy(18.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                StorageLegendDot(WxColor.switchOn, "WxLike 已用")
                StorageLegendDot(StorageAmber, "其他App已用")
                StorageLegendDot(StorageBarGray, "手机剩余可用")
            }

            Spacer(Modifier.height(14.dp))
            Text(
                text = "WxLike 已用空间",
                fontSize = 17.sp,
                color = WxColor.ink,
            )
            Spacer(Modifier.height(4.dp))
            Text(
                text = "9.8 GB",
                fontSize = 32.sp,
                lineHeight = 36.sp,
                fontWeight = FontWeight.Medium,
                color = WxColor.ink,
            )
            Spacer(Modifier.height(4.dp))
            Text(
                text = "占手机不到 1% 存储空间",
                fontSize = 13.sp,
                lineHeight = 18.2.sp,
                color = WxColor.value,
            )
        }

        Spacer(Modifier.height(14.dp))

        // 分类白卡（稿面 x16 / w368 / 圆角 12dp / 卡间 8dp）
        StorageCategoryCard(
            title = "缓存",
            size = "4.0 GB",
            desc = "缓存是使用 WxLike 过程中产生的临时数据，清理缓存不会影响 WxLike 的正常使用。",
            action = {
                WxActionButton(
                    text = "清理",
                    style = WxActionStyle.Green,
                    width = 52.dp,
                    onClick = { toast("演示模式") },
                )
            },
        )
        Spacer(Modifier.height(8.dp))
        StorageCategoryCard(
            title = "聊天记录",
            size = "3.4 GB",
            desc = "可清理聊天记录里的图片、视频和文件，或者删除指定的聊天记录。",
            action = {
                WxActionButton(
                    text = "清理",
                    style = WxActionStyle.Secondary,
                    width = 52.dp,
                    onClick = { toast("演示模式") },
                )
            },
        )
        Spacer(Modifier.height(8.dp))
        StorageCategoryCard(
            title = "资源文件",
            size = "807.7 MB",
            desc = "包含 WxLike 部分功能运行时所需的资源文件。",
            action = {
                WxActionButton(
                    text = "清理",
                    style = WxActionStyle.Secondary,
                    width = 52.dp,
                    onClick = { toast("演示模式") },
                )
            },
        )
        Spacer(Modifier.height(8.dp))
        StorageCategoryCard(
            title = "必要文件",
            size = "1.5 GB",
            desc = "包含 WxLike 运行所需的必要文件，该类别的大小因当前 WxLike 的使用状态而异。",
        )

        Spacer(Modifier.height(18.dp))

        // 底部裸行（与卡内文字对齐：左右 32dp）
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 32.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = "其他账号占用了 189.2 MB",
                    fontSize = 17.sp,
                    color = WxColor.ink,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "清理",
                    fontSize = 17.sp,
                    color = WxColor.link,
                    modifier = Modifier.clickable { toast("演示模式") },
                )
            }
            Spacer(Modifier.height(6.dp))
            Text(
                text = "包含在当前设备登录过的其他账号的聊天记录和登录记录。",
                fontSize = 13.sp,
                lineHeight = 18.2.sp,
                color = WxColor.value,
            )
        }
    }
}

/** 图例色块 + 13sp 标签。 */
@Composable
private fun StorageLegendDot(color: Color, label: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(
            modifier = Modifier
                .size(8.dp)
                .clip(RoundedCornerShape(2.dp))
                .background(color),
        )
        Spacer(Modifier.width(6.dp))
        Text(
            text = label,
            fontSize = 13.sp,
            lineHeight = 18.2.sp,
            color = WxColor.attachLabel,
        )
    }
}

/**
 * 存储空间分类白卡：x16 外边距、圆角 12dp、内边距 上14/下10/左右16；
 * 标题 + 大号容量在左，操作按钮在右上，说明文字通栏置于下方。
 */
@Composable
private fun StorageCategoryCard(
    title: String,
    size: String,
    desc: String,
    action: @Composable (() -> Unit)? = null,
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(WxColor.card)
            .padding(start = 16.dp, end = 16.dp, top = 14.dp, bottom = 10.dp),
    ) {
        Row(verticalAlignment = Alignment.Top) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = title,
                    fontSize = 17.sp,
                    color = WxColor.ink,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = size,
                    fontSize = 24.sp,
                    lineHeight = 30.sp,
                    fontWeight = FontWeight.Medium,
                    color = WxColor.ink,
                )
            }
            if (action != null) {
                Spacer(Modifier.width(12.dp))
                action()
            }
        }
        Spacer(Modifier.height(6.dp))
        Text(
            text = desc,
            fontSize = 13.sp,
            lineHeight = 18.2.sp,
            color = WxColor.value,
        )
    }
}
