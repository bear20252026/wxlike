package com.wxlike.mobile.ui.v2.pages.contacts

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.components.WxAvatar

/** 公众号/服务号列表行 UiModel（未来 official 通道接入后由 data 层映射，UI 不碰 FFI）。 */
data class AccountEntry(
    val id: String,
    val name: String,
    val avatar: String = "",
)

/**
 * 公众号/服务号通用「字母分组 + 44dp 头像 + 右侧 A-Z 索引」主体（截图 06/07）。
 * 当前无 official 通道，调用方传入空列表并走 UNAVAILABLE；本组件与 [groupByInitial]/[indexLetters]
 * 纯逻辑已就绪并由 JUnit 覆盖，通道接入后无需改 UI 结构。
 */
@Composable
fun AlphabeticAccountsBody(
    entries: List<AccountEntry>,
    onOpen: (AccountEntry) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (entries.isEmpty()) return
    val groups = groupByInitial(entries) { it.name }
    Box(modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize()) {
            groups.forEach { group ->
                item(key = "band-${group.initial}") { ContactsSectionBand(group.initial) }
                items(group.items, key = { it.id }) { entry ->
                    ContactsListRow(
                        avatar = { WxAvatar(name = entry.name, size = 44.dp) },
                        name = entry.name,
                        onClick = { onOpen(entry) },
                        dividerInset = 72.dp,
                    )
                }
            }
        }
        ContactsAlphabetIndex(
            letters = indexLetters(groups),
            onSelect = { /* 通道接入后接入 LazyListState 滚动 */ },
            modifier = Modifier.align(Alignment.CenterEnd),
        )
    }
}
