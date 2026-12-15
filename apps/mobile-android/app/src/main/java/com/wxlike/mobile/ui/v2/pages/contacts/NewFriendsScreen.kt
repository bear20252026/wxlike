package com.wxlike.mobile.ui.v2.pages.contacts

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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.model.ContactFriendRequest
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.navigation.ContactId
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

data class NewFriendsUiState(
    val status: ContactsStatus = ContactsStatus.LOADING,
    val requests: List<ContactFriendRequest> = emptyList(),
    val query: String = "",
    val actionId: String? = null,
)

class NewFriendsStateHolder(
    private val repo: CoreRepository?,
    private val scope: CoroutineScope,
) : ContactsStateHolder<NewFriendsUiState>(NewFriendsUiState()) {

    fun load() {
        val repository = repo ?: run { update { copy(status = ContactsStatus.UNAVAILABLE) }; return }
        update { copy(status = ContactsStatus.LOADING) }
        scope.launch {
            runCatching { repository.contactFriendRequests() }
                .onSuccess { update { copy(status = ContactsStatus.READY, requests = it) } }
                .onFailure { update { copy(status = ContactsStatus.FAILED) } }
        }
    }

    fun onQueryChange(q: String) = update { copy(query = q) }

    fun accept(req: ContactFriendRequest) {
        val repository = repo ?: return
        update { copy(actionId = req.id) }
        scope.launch {
            runCatching {
                repository.acceptFriendRequest(req.id)
                Unit
            }
                .onSuccess { load() }
                .onFailure { update { copy(actionId = null) } }
        }
    }

    fun decline(req: ContactFriendRequest) {
        val repository = repo ?: return
        update { copy(actionId = req.id) }
        scope.launch {
            runCatching {
                repository.declineFriendRequest(req.id)
                Unit
            }
                .onSuccess { load() }
                .onFailure { update { copy(actionId = null) } }
        }
    }
}

/** 新的朋友（截图 02）：搜索 + 近三天/三天前灰带 + 48dp 头像行 + 状态/操作。 */
@Composable
fun NewFriendsScreen(nav: WxNav) {
    val repo = com.wxlike.mobile.ui.v2.LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(repo) { NewFriendsStateHolder(repo, scope) }
    val state by holder.state.collectAsState()
    val toast = LocalWxToast.current
    LaunchedEffect(Unit) { holder.load() }

    val filtered = remember(state.requests, state.query) {
        filterRequests(state.requests, state.query)
    }
    val bands = remember(filtered) {
        groupRequestsByRecency(filtered, System.currentTimeMillis())
    }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(
            title = "新的朋友",
            onBack = { nav.pop() },
            actions = {
                WxButtons.WxNavIconButton(onClick = { toast("更多操作当前版本未接入") }, icon = WxIcons.Nav.More)
            },
        )
        ContactsSearchBar(value = state.query, onValueChange = holder::onQueryChange, hint = "搜索 账号/手机号")
        ContactsStateBody(
            status = state.status,
            onRetry = holder::load,
            unavailableTitle = "核心未就绪",
            unavailableReason = "好友申请需要核心连接（CoreRepository.contactFriendRequests），当前仓库为空。",
        ) {
            if (filtered.isEmpty()) {
                WxEmpty(
                    title = if (state.query.isBlank()) "暂无新的朋友申请" else "没有匹配的申请",
                    desc = if (state.query.isBlank()) "收到或发出的好友申请会显示在这里。" else "换个关键词试试。",
                )
            } else {
                LazyColumn(Modifier.fillMaxSize()) {
                    bands.forEach { band ->
                        item(key = "band-${band.band}") { ContactsSectionBand(band.band) }
                        items(band.items, key = { it.id }) { req ->
                            FriendRequestRow(
                                req = req,
                                busy = state.actionId == req.id,
                                onAccept = { holder.accept(req) },
                                onDecline = { holder.decline(req) },
                                onOpenProfile = {
                                    nav.push(WxDestination.FriendProfile(ContactId(req.counterpartId)))
                                },
                            )
                        }
                    }
                    item { Spacer(Modifier.height(12.dp)) }
                }
            }
        }
    }
}

@Composable
private fun FriendRequestRow(
    req: ContactFriendRequest,
    busy: Boolean,
    onAccept: () -> Unit,
    onDecline: () -> Unit,
    onOpenProfile: () -> Unit,
) {
    val sub = when {
        req.message.isBlank() -> if (req.incoming) "请求添加你为好友" else "已发送好友申请"
        req.incoming -> req.message
        else -> "我: ${req.message}"
    }
    ContactsListRow(
        avatar = { WxAvatar(name = req.displayName, size = 48.dp) },
        name = req.displayName,
        sub = sub,
        dividerInset = 76.dp,
        onClick = if (req.status.equals("accepted", ignoreCase = true)) onOpenProfile else null,
        trailing = {
            when {
                isPendingIncoming(req) -> Row(verticalAlignment = Alignment.CenterVertically) {
                    RequestPill("接受", WxColor.green, WxColor.white, busy, onAccept)
                    Spacer(Modifier.width(8.dp))
                    RequestPill("拒绝", WxColor.field, WxColor.ink2, busy, onDecline)
                }
                else -> Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = requestStatusLabel(req.status, req.incoming),
                        style = WxType.rowSub,
                        color = WxColor.ink2,
                    )
                    if (req.status.equals("accepted", ignoreCase = true)) {
                        Spacer(Modifier.width(6.dp))
                        Text(
                            "↗",
                            fontSize = 16.sp,
                            color = WxColor.ink3,
                            modifier = Modifier.clickable(onClick = onOpenProfile),
                        )
                    }
                }
            }
        },
    )
}

@Composable
private fun RequestPill(text: String, bg: androidx.compose.ui.graphics.Color, fg: androidx.compose.ui.graphics.Color, enabled: Boolean, onClick: () -> Unit) {
    Box(
        Modifier
            .clip(RoundedCornerShape(4.dp))
            .background(if (enabled) bg else WxColor.ink4)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Text(text, fontSize = 13.sp, color = fg)
    }
}
