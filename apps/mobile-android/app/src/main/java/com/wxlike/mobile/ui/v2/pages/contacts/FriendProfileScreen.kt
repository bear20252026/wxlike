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
import androidx.compose.material3.Icon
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
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.model.ContactProfile
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.navigation.ConversationId
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

data class FriendProfileUiState(
    val status: ContactsStatus = ContactsStatus.LOADING,
    val profile: ContactProfile? = null,
    val starred: Boolean = false,
)

/** 好友资料 StateHolder（D7）：profile() 读取资料，friends() 判定星标；无星标写接口。 */
class FriendProfileStateHolder(
    private val repo: CoreRepository?,
    private val scope: CoroutineScope,
    private val userId: String,
) : ContactsStateHolder<FriendProfileUiState>(FriendProfileUiState()) {

    fun load() {
        val repository = repo
        if (repository == null || userId.isBlank()) {
            update { copy(status = ContactsStatus.UNAVAILABLE) }
            return
        }
        update { copy(status = ContactsStatus.LOADING) }
        scope.launch {
            runCatching {
                val profile = repository.contactProfile(userId)
                val starred = runCatching {
                    repository.contactFriends().any { it.friendId == userId && it.starred }
                }.getOrDefault(false)
                profile to starred
            }.onSuccess { (profile, starred) ->
                update { copy(status = ContactsStatus.READY, profile = profile, starred = starred) }
            }.onFailure { update { copy(status = ContactsStatus.FAILED) } }
        }
    }
}

/** 好友资料（截图 09 Helen / 10 AOO凯，同一页参数化）。 */
@Composable
fun FriendProfileScreen(nav: WxNav, userId: String) {
    val repo = com.wxlike.mobile.ui.v2.LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(userId) { FriendProfileStateHolder(repo, scope, userId) }
    val state by holder.state.collectAsState()
    val toast = LocalWxToast.current
    LaunchedEffect(userId) { holder.load() }

    Column(Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(
            title = "",
            bg = WxColor.card,
            onBack = { nav.pop() },
            actions = {
                androidx.compose.material3.IconButton(onClick = { toast("更多操作当前版本未接入") }) {
                    Icon(WxIcons.Nav.More, contentDescription = null, tint = WxColor.ink)
                }
            },
        )
        ContactsStateBody(
            status = state.status,
            onRetry = holder::load,
            unavailableTitle = "资料不可用",
            unavailableReason = "未提供有效好友 id 或核心连接未就绪，无法读取 profile()。",
        ) {
            val profile = state.profile
            if (profile != null) {
                LazyColumn(Modifier.fillMaxSize()) {
                    item { ProfileHeader(profile, state.starred) {
                        toast("星标写接口未接入（无 friend.star FFI），当前仅展示真实星标状态。")
                    } }
                    item { Spacer(Modifier.height(8.dp)) }
                    item { ProfileInfoCard {
                        toast("朋友资料编辑未接入（备注/电话/标签/权限写通道缺失）。")
                    } }
                    item { Spacer(Modifier.height(8.dp)) }
                    item { MomentsCard {
                        toast("朋友圈未接入（FFI 无 moment.* 通道）。")
                    } }
                    item { Spacer(Modifier.height(8.dp)) }
                    item {
                        ProfileActions(
                            onMessage = {
                                val conv = repo?.directConvId(userId).orEmpty()
                                if (conv.isBlank()) {
                                    toast("无法建立会话：directConvId 返回为空。")
                                } else {
                                    nav.push(WxDestination.OpenChat(ConversationId(conv)))
                                }
                            },
                            onCall = { toast("音视频通话未接入（无 call/rtc FFI 与媒体面）。") },
                        )
                    }
                    item { Spacer(Modifier.height(16.dp)) }
                }
            }
        }
    }
}

@Composable
private fun ProfileHeader(profile: ContactProfile, starred: Boolean, onStar: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().background(WxColor.card).padding(16.dp),
        verticalAlignment = Alignment.Top,
    ) {
        WxAvatar(name = profile.name, size = 64.dp, radius = 8.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(profile.name, style = WxType.bigTitle)
                Spacer(Modifier.width(6.dp))
                when (genderMark(profile.gender)) {
                    GenderMark.MALE -> Text("♂", fontSize = 18.sp, color = WxColor.blue)
                    GenderMark.FEMALE -> Text("♀", fontSize = 18.sp, color = WxColor.red)
                    GenderMark.UNKNOWN -> Unit
                }
            }
            if (profile.region.isNotBlank()) {
                Spacer(Modifier.height(8.dp))
                Text("地区：${profile.region}", style = WxType.rowSub, color = WxColor.ink2)
            }
        }
        Icon(
            WxIcons.Favorites.Star,
            contentDescription = "星标",
            tint = if (starred) WxColor.yellowEmoji else WxColor.ink4,
            modifier = Modifier.size(24.dp).clickable(onClick = onStar),
        )
    }
}

@Composable
private fun ProfileInfoCard(onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().background(WxColor.card).clickable(onClick = onClick).padding(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text("朋友资料", style = WxType.rowTitle)
            Spacer(Modifier.height(4.dp))
            Text(
                "添加朋友的备注名、电话、标签、备忘、照片等，并设置朋友权限。",
                style = WxType.caption,
                color = WxColor.ink3,
            )
        }
        Icon(WxIcons.Nav.ChevronRight, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(18.dp))
    }
}

@Composable
private fun MomentsCard(onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().background(WxColor.card).clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 15.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("朋友圈", style = WxType.rowTitle, modifier = Modifier.weight(1f))
        Icon(WxIcons.Nav.ChevronRight, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(18.dp))
    }
}

@Composable
private fun ProfileActions(onMessage: () -> Unit, onCall: () -> Unit) {
    Column(Modifier.fillMaxWidth().background(WxColor.card)) {
        ProfileActionRow(
            icon = WxIcons.Moments.ChatBubble,
            label = "发消息",
            onClick = onMessage,
        )
        Box(Modifier.fillMaxWidth().padding(start = 64.dp).height(1.dp).background(WxColor.hair))
        ProfileActionRow(
            icon = WxIcons.DiscoverMore.Video,
            label = "音视频通话",
            onClick = onCall,
        )
    }
}

@Composable
private fun ProfileActionRow(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(vertical = 15.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        Icon(icon, contentDescription = null, tint = WxColor.tileInk, modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(8.dp))
        Text(label, style = WxType.rowTitle, color = WxColor.tileInk)
    }
}
