package com.wxlike.mobile.ui.v2.pages.stickers

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items as rowItems
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTopBar

/**
 * 「表情」入口（B-2 从 拆分前的合集文件 拆出，归入 stickers 域）。
 * 本地内置表情包：图片在 res/drawable-nodpi，清单在 res/values/builtin_emoji.xml；
 * APK 安装后即可离线显示。聊天页点选后进入草稿，多个表情合并为同一条 text 消息发送；
 * 这里展示最近使用与全部表情。导航语义不变：WxPage.STICKERS 仍由 WxNav 分发到本函数。
 */
@Composable
fun StickersPage(nav: WxNav) {
    val context = LocalContext.current
    val emojiIds = remember(context) { BuiltInEmoji.items(context) }
    val recent = remember(context) { BuiltInEmoji.recent(context) }
    val state = remember(emojiIds.size, recent.size) {
        StickersPageUiState(emojiCount = emojiIds.size, recentCount = recent.size)
    }

    WxScreen(bg = WxColor.pageBg) {
        WxTopBar("表情", onBack = { nav.pop() })

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
        ) {
            Text(
                text = "表情",
                style = WxType.body.copy(fontWeight = FontWeight.Medium),
                color = WxColor.ink,
            )
            Text(
                text = stickersBuiltInSuffix(state.emojiCount),
                style = WxType.caption.copy(color = WxColor.ink3),
                modifier = Modifier.padding(start = 2.dp),
            )
        }

        Text(
            text = STICKERS_RECENT_TITLE,
            style = WxType.caption.copy(color = WxColor.ink2),
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )
        if (recent.isEmpty()) {
            Text(
                text = STICKERS_RECENT_EMPTY_HINT,
                style = WxType.caption.copy(fontSize = 10.sp, color = WxColor.ink3),
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )
        } else {
            LazyRow(
                modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                contentPadding = PaddingValues(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                rowItems(recent, key = { it }) { resId ->
                    StickersRecentTile(resId = resId, label = BuiltInEmoji.label(context, resId))
                }
            }
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 6.dp),
            verticalAlignment = androidx.compose.ui.Alignment.CenterVertically,
        ) {
            Text(
                text = STICKERS_ALL_TITLE,
                style = WxType.caption.copy(color = WxColor.ink2),
            )
            Text(
                text = stickersAllSuffix(state.emojiCount),
                style = WxType.caption.copy(fontSize = 10.sp, color = WxColor.ink3),
            )
        }

        LazyVerticalGrid(
            columns = GridCells.Fixed(STICKERS_GRID_COLUMNS),
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
            contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            items(emojiIds, key = { it }) { resId ->
                StickersGridTile(resId = resId, label = BuiltInEmoji.label(context, resId))
            }
        }

        Text(
            text = STICKERS_FOOTER,
            style = WxType.caption.copy(color = WxColor.ink3),
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 10.dp),
        )
    }
}
