package com.wxlike.mobile.ui.v2.pages.profile

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStateHolder
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStatus
import kotlinx.coroutines.CoroutineScope

/** 收藏页 UiState：无收藏列表读取投影，终态 UNAVAILABLE。 */
data class MeFavoritesUiState(val status: ContactsStatus = ContactsStatus.UNAVAILABLE)

class MeFavoritesStateHolder(
    @Suppress("unused") private val scope: CoroutineScope,
) : ContactsStateHolder<MeFavoritesUiState>(MeFavoritesUiState()) {
    fun load() = update { copy(status = ContactsStatus.UNAVAILABLE) }
}

/**
 * 「收藏」二级屏（设计图 A 版第二行）。
 * 真实情况：仅有 favoriteMessage 写快照，无 favorites() 列表查询；不复制设计图示例收藏条目。
 */
@Composable
fun MeFavoritesScreen(nav: WxNav) {
    val scope = rememberCoroutineScope()
    val holder = remember { MeFavoritesStateHolder(scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    MeUnavailableScaffold(
        title = "收藏",
        reason = ME_FAVORITES_REASON,
        status = state.status,
        onBack = { nav.pop() },
        onRetry = holder::load,
    )
}
