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

/** 作品页 UiState：无作品列表/发布投影，终态 UNAVAILABLE。 */
data class MeWorksUiState(val status: ContactsStatus = ContactsStatus.UNAVAILABLE)

class MeWorksStateHolder(
    @Suppress("unused") private val scope: CoroutineScope,
) : ContactsStateHolder<MeWorksUiState>(MeWorksUiState()) {
    fun load() = update { copy(status = ContactsStatus.UNAVAILABLE) }
}

/**
 * 「作品」二级屏（设计图 A 版第四行）。
 * 真实情况：FFI 无 works/creation/sticker.* 作品投影，不伪造作品封面与计数。
 */
@Composable
fun MeWorksScreen(nav: WxNav) {
    val scope = rememberCoroutineScope()
    val holder = remember { MeWorksStateHolder(scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    MeUnavailableScaffold(
        title = "作品",
        reason = ME_WORKS_REASON,
        status = state.status,
        onBack = { nav.pop() },
        onRetry = holder::load,
    )
}
