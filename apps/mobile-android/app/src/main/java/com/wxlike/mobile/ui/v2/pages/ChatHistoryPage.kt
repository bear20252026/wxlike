package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxActionButton
import com.wxlike.mobile.ui.v2.components.WxActionStyle
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxIconsV4
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen

/**
 * v4 二级页：聊天记录管理（设计稿 06-聊天记录管理.png，400×890dp 画布）。
 *
 * 稿面实测：两张左右 16dp 边距、圆角 12dp 的白卡（卡1 y110.7–209.7、卡2 y226.0–345.7，
 * 卡间距 16dp），卡内左图标 24dp + 17sp 标题 + 13sp #666 说明，右侧 8×14 chevron 垂直居中；
 * 页面底部居中 15sp 蓝灰（#576B95 系）「清空全部聊天记录」。
 * 点击清空先弹自绘二次确认卡（圆角 12dp），确认后仅 toast，不真删。
 *
 * 图标说明：稿面为「导入导出方框箭头」「时钟恢复」两枚线性图标，已在 WxIconsV4.Common
 * 补 Export / HistoryClock 并在本页引用（06 稿面图标渲染 24dp）。
 */
@Composable
fun ChatHistoryPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var showClearDialog by remember { mutableStateOf(false) }

    WxScreen(bg = WxColor.pageBg) {
        WxNavBar(title = "聊天记录管理", onBack = { nav.pop() })
        Column(modifier = Modifier.fillMaxSize()) {
            Spacer(modifier = Modifier.height(16.dp))
            HistoryCard(
                icon = WxIconsV4.Common.Export,
                title = "导入与导出",
                desc = "从其它设备导入聊天记录，或将聊天记录导出到其它设备。",
                minHeight = 99.dp,
                onClick = { toast("演示模式") },
            )
            Spacer(modifier = Modifier.height(16.dp))
            HistoryCard(
                icon = WxIconsV4.Common.HistoryClock,
                title = "备份与恢复",
                desc = "把手机里的聊天记录备份到其他存储设备，以便在遗失或使用新手机时恢复聊天记录。",
                minHeight = 120.dp,
                onClick = { toast("演示模式") },
            )
            Spacer(modifier = Modifier.weight(1f))
            Text(
                text = "清空全部聊天记录",
                style = WxType.navTitleSmall.copy(
                    color = WxColor.link,
                    fontWeight = FontWeight.Normal,
                ),
                textAlign = TextAlign.Center,
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable { showClearDialog = true }
                    .padding(vertical = 12.dp),
            )
            Spacer(modifier = Modifier.height(20.dp))
        }
    }

    if (showClearDialog) {
        ClearHistoryDialog(
            onDismiss = { showClearDialog = false },
            onConfirm = {
                showClearDialog = false
                toast("演示模式，未实际清空")
            },
        )
    }
}

/** 页面私有：稿面 06 的圆角图标说明卡（左右 16dp 边距、圆角 12dp）。 */
@Composable
private fun HistoryCard(
    icon: ImageVector,
    title: String,
    desc: String,
    minHeight: androidx.compose.ui.unit.Dp,
    onClick: () -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp)
            .heightIn(min = minHeight)
            .clip(RoundedCornerShape(12.dp))
            .background(WxColor.card)
            .clickable(onClick = onClick),
    ) {
        Column(
            modifier = Modifier.padding(
                start = 16.dp,
                end = 40.dp,
                top = 16.dp,
                bottom = 16.dp,
            ),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = WxColor.ink,
                    modifier = Modifier.width(24.dp).height(24.dp),
                )
                Spacer(modifier = Modifier.width(12.dp))
                Text(text = title, style = WxType.rowTitle)
            }
            Spacer(modifier = Modifier.height(8.dp))
            Text(
                text = desc,
                style = WxType.section.copy(
                    color = WxColor.attachLabel,
                    lineHeight = 18.sp,
                ),
                modifier = Modifier.padding(start = 36.dp),
            )
        }
        Icon(
            imageVector = WxIcons.Common.ChevronRight,
            contentDescription = null,
            tint = WxColor.chevron,
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 16.dp)
                .width(8.dp)
                .height(14.dp),
        )
    }
}

/** 页面私有：清空聊天记录二次确认弹层（AlertDialog 风格自绘卡片，圆角 12dp，令牌配色）。 */
@Composable
private fun ClearHistoryDialog(
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(WxColor.mask)
                .clickable { onDismiss() },
            contentAlignment = Alignment.Center,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 40.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(WxColor.card)
                    .clickable { },
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Column(
                    modifier = Modifier.padding(20.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        text = "清空全部聊天记录",
                        style = WxType.navTitle,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(modifier = Modifier.height(12.dp))
                    Text(
                        text = "清空后聊天记录将无法恢复，且不会删除已备份的记录。",
                        style = WxType.section.copy(
                            color = WxColor.value,
                            lineHeight = 18.sp,
                        ),
                        textAlign = TextAlign.Center,
                    )
                    Spacer(modifier = Modifier.height(20.dp))
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.Center) {
                            WxActionButton(
                                text = "取消",
                                style = WxActionStyle.Secondary,
                                onClick = onDismiss,
                            )
                        }
                        Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.Center) {
                            WxActionButton(
                                text = "清空",
                                style = WxActionStyle.Danger,
                                onClick = onConfirm,
                            )
                        }
                    }
                }
            }
        }
    }
}
