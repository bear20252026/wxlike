package com.wxlike.mobile.ui.v2.components

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items as rowItems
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.ui.v2.WxColor

private val PANEL_H = 352.dp
private val PANEL_BG = WxColor.chatBar
private val TAB_SIZE = 40.dp
private val TILE_SIZE = 42.dp

private enum class EmojiTab { All, Recent, Festive }

/**
 * 聊天底部内置表情面板。
 *
 * 设计意图对齐微信表情面板：
 * - 顶部是表情包分栏（这里按真实数据适配为「全部 / 最近 / 节庆」）；
 * - 面板内先「最近使用」，再「所有表情」；
 * - 点选只把表情加入输入栏草稿，用户可连续点多个，最后一次发送成一条消息。
 *
 * 不请求服务端、不依赖 sticker.*；新增图片只需放 drawable + 追加资源清单。
 */
@Composable
fun BuiltInEmojiPanel(
    onPick: (Int) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val all = remember(context) { BuiltInEmoji.items(context) }
    val festive = remember(context) { BuiltInEmoji.festive(context) }
    var tab by remember { mutableStateOf(EmojiTab.All) }
    var recent by remember(context) { mutableStateOf(BuiltInEmoji.recent(context)) }

    fun pick(resId: Int) {
        BuiltInEmoji.recordRecent(context, listOf(resId))
        recent = BuiltInEmoji.recent(context)
        onPick(resId)
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .height(PANEL_H)
            .clip(RoundedCornerShape(topStart = 14.dp, topEnd = 14.dp))
            .background(PANEL_BG),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(15.dp),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier
                    .width(34.dp)
                    .height(4.dp)
                    .clip(RoundedCornerShape(2.dp))
                    .background(WxColor.ink4.copy(alpha = 0.55f)),
            )
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 14.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "表情",
                fontSize = 15.sp,
                fontWeight = FontWeight.Medium,
                color = WxColor.ink,
            )
            Text(
                text = " · ${all.size} 个内置",
                fontSize = 11.sp,
                color = WxColor.ink3,
                modifier = Modifier.padding(start = 2.dp),
            )
            Spacer(Modifier.weight(1f))
            Text(
                text = "收起",
                fontSize = 12.sp,
                color = WxColor.link,
                modifier = Modifier
                    .clip(RoundedCornerShape(4.dp))
                    .clickable(onClick = onDismiss)
                    .padding(horizontal = 6.dp, vertical = 4.dp),
            )
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            EmojiTabButton(
                selected = tab == EmojiTab.All,
                contentDescription = "全部表情",
                onClick = { tab = EmojiTab.All },
            ) {
                all.firstOrNull()?.let { cover ->
                    Image(
                        painter = painterResource(cover),
                        contentDescription = null,
                        modifier = Modifier.fillMaxSize().padding(2.dp),
                        contentScale = ContentScale.Fit,
                    )
                }
            }
            EmojiTabButton(
                selected = tab == EmojiTab.Recent,
                contentDescription = "最近使用",
                onClick = { tab = EmojiTab.Recent },
            ) {
                Icon(
                    // WxIconsV4 无 Favorites 分组；收藏/最近心形图标在 WxIcons.Favorites.Heart。
                    WxIcons.Favorites.Heart,
                    contentDescription = null,
                    tint = if (tab == EmojiTab.Recent) WxColor.ink else WxColor.ink2,
                    modifier = Modifier.size(24.dp),
                )
            }
            EmojiTabButton(
                selected = tab == EmojiTab.Festive,
                contentDescription = "节庆表情",
                onClick = { tab = EmojiTab.Festive },
            ) {
                (festive.firstOrNull() ?: all.firstOrNull())?.let { cover ->
                    Image(
                        painter = painterResource(cover),
                        contentDescription = null,
                        modifier = Modifier.fillMaxSize().padding(2.dp),
                        contentScale = ContentScale.Fit,
                    )
                }
            }
            Spacer(Modifier.weight(1f))
            if (recent.isNotEmpty()) {
                Text(
                    text = "最近 ${recent.size}",
                    fontSize = 10.sp,
                    color = WxColor.ink3,
                )
            }
        }

        Box(Modifier.fillMaxWidth().height(6.dp))

        when (tab) {
            EmojiTab.All -> AllEmojiGrid(all = all, recent = recent, onPick = ::pick)
            EmojiTab.Recent -> RecentEmojiGrid(recent = recent, onPick = ::pick)
            EmojiTab.Festive -> FestiveEmojiGrid(festive = festive, onPick = ::pick)
        }
    }
}

@Composable
private fun EmojiTabButton(
    selected: Boolean,
    contentDescription: String,
    onClick: () -> Unit,
    content: @Composable () -> Unit,
) {
    Box(
        modifier = Modifier
            .size(TAB_SIZE)
            .clip(RoundedCornerShape(10.dp))
            .background(if (selected) WxColor.card else Color.Transparent)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(28.dp), contentAlignment = Alignment.Center) { content() }
    }
}

@Composable
private fun ColumnScope.AllEmojiGrid(
    all: List<Int>,
    recent: List<Int>,
    onPick: (Int) -> Unit,
) {
    LazyVerticalGrid(
        columns = GridCells.Fixed(8),
        modifier = Modifier.fillMaxWidth().weight(1f),
        contentPadding = PaddingValues(start = 8.dp, end = 8.dp, top = 0.dp, bottom = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(3.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) {
            SectionTitle("最近使用", if (recent.isEmpty()) null else "点选即记录")
        }
        item(span = { GridItemSpan(maxLineSpan) }) {
            if (recent.isEmpty()) {
                EmptyRecentRow()
            } else {
                LazyRow(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 3.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    rowItems(recent, key = { it }) { resId ->
                        RecentEmojiCell(resId, onPick)
                    }
                }
            }
        }
        item(span = { GridItemSpan(maxLineSpan) }) {
            SectionTitle("所有表情", "${all.size} 个")
        }
        items(all, key = { it }) { resId ->
            EmojiCell(resId, onPick)
        }
        item(span = { GridItemSpan(maxLineSpan) }) {
            Text(
                text = "点选可连续添加多个，发送时合并为一条表情消息",
                fontSize = 10.sp,
                color = WxColor.ink3,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp),
            )
        }
    }
}

@Composable
private fun ColumnScope.RecentEmojiGrid(recent: List<Int>, onPick: (Int) -> Unit) {
    LazyVerticalGrid(
        columns = GridCells.Fixed(8),
        modifier = Modifier.fillMaxWidth().weight(1f),
        contentPadding = PaddingValues(start = 8.dp, end = 8.dp, top = 0.dp, bottom = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(3.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) {
            SectionTitle("最近使用", if (recent.isEmpty()) null else "${recent.size} 个")
        }
        if (recent.isEmpty()) {
            item(span = { GridItemSpan(maxLineSpan) }) {
                Box(
                    Modifier.fillMaxWidth().height(84.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text("还没有最近使用的表情", fontSize = 12.sp, color = WxColor.ink3)
                }
            }
        } else {
            items(recent, key = { it }) { resId ->
                EmojiCell(resId, onPick)
            }
        }
    }
}

@Composable
private fun ColumnScope.FestiveEmojiGrid(festive: List<Int>, onPick: (Int) -> Unit) {
    LazyVerticalGrid(
        columns = GridCells.Fixed(8),
        modifier = Modifier.fillMaxWidth().weight(1f),
        contentPadding = PaddingValues(start = 8.dp, end = 8.dp, top = 0.dp, bottom = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(3.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) {
            SectionTitle("节庆表情", "${festive.size} 个")
        }
        items(festive, key = { it }) { resId ->
            EmojiCell(resId, onPick)
        }
        item(span = { GridItemSpan(maxLineSpan) }) {
            Text(
                text = "礼盒、红包、烟花等节庆表情，随安装包内置。",
                fontSize = 10.sp,
                color = WxColor.ink3,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp),
            )
        }
    }
}

@Composable
private fun SectionTitle(title: String, trailing: String?) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, fontSize = 12.sp, color = WxColor.ink2)
        Spacer(Modifier.weight(1f))
        if (trailing != null) Text(trailing, fontSize = 10.sp, color = WxColor.ink3)
    }
}

@Composable
private fun EmptyRecentRow() {
    Row(
        modifier = Modifier.fillMaxWidth().height(48.dp).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = "点选表情后会出现在这里",
            fontSize = 11.sp,
            color = WxColor.ink3,
        )
    }
}

@Composable
private fun RecentEmojiCell(resId: Int, onPick: (Int) -> Unit) {
    val context = LocalContext.current
    Box(
        modifier = Modifier
            .size(TILE_SIZE)
            .clip(RoundedCornerShape(8.dp))
            .clickable { onPick(resId) }
            .padding(3.dp),
        contentAlignment = Alignment.Center,
    ) {
        Image(
            painter = painterResource(resId),
            contentDescription = BuiltInEmoji.label(context, resId),
            modifier = Modifier.fillMaxSize(),
            contentScale = ContentScale.Fit,
        )
    }
}

@Composable
private fun EmojiCell(resId: Int, onPick: (Int) -> Unit) {
    val context = LocalContext.current
    Box(
        modifier = Modifier
            .aspectRatio(1f)
            .clip(RoundedCornerShape(8.dp))
            .clickable { onPick(resId) }
            .padding(3.dp),
        contentAlignment = Alignment.Center,
    ) {
        Image(
            painter = painterResource(resId),
            contentDescription = BuiltInEmoji.label(context, resId),
            modifier = Modifier.fillMaxSize(),
            contentScale = ContentScale.Fit,
        )
    }
}
