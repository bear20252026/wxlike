package com.wxlike.mobile.ui.v2.pages.contacts

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxTopBar
import kotlinx.coroutines.CoroutineScope

/** 仅聊天的朋友 UiState：当前核心无 only-chat 投影，固定 UNAVAILABLE。 */
data class OnlyChatUiState(
    val status: ContactsStatus = ContactsStatus.UNAVAILABLE,
    val query: String = "",
)

class OnlyChatStateHolder(
    @Suppress("unused") private val scope: CoroutineScope,
) : ContactsStateHolder<OnlyChatUiState>(OnlyChatUiState()) {
    fun load() = update { copy(status = ContactsStatus.UNAVAILABLE) }
    fun onQueryChange(q: String) = update { copy(query = q) }
}

/**
 * 仅聊天的朋友（截图 03）。
 * 真实情况：FfiFriend 无 only_chat/朋友权限字段，friend.permission.* 写接口未接入，
 * 因此投影为空、计数为 0、底部「添加/移出」禁用；绝不按截图伪造「1个朋友」。
 */
@Composable
fun OnlyChatScreen(nav: WxNav) {
    val scope = rememberCoroutineScope()
    val holder = remember { OnlyChatStateHolder(scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(title = "仅聊天的朋友", onBack = { nav.pop() })
        ContactsSearchBar(value = state.query, onValueChange = holder::onQueryChange, hint = "搜索")

        Text(
            text = "你们将互相看不到对方的朋友圈、状态、微信运动、看一看以及第三方登录授权分享的内容。",
            style = WxType.bodySm,
            color = WxColor.ink2,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
        )

        Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.padding(32.dp)) {
                // 真实投影为空 → 0 个朋友（不是截图里的 1）
                Text("0个朋友", fontSize = 20.sp, color = WxColor.ink3)
                Spacer(Modifier.height(16.dp))
                Text(
                    text = ONLY_CHAT_UNAVAILABLE_REASON,
                    style = WxType.caption,
                    color = WxColor.ink3,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }

        ContactsBottomBar {
            DisabledBottomAction("添加")
            DisabledBottomAction("移出")
        }
    }
}

@Composable
private fun DisabledBottomAction(label: String) {
    Row(
        Modifier.padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        Text(label, style = WxType.rowTitle, color = WxColor.ink4)
    }
}
