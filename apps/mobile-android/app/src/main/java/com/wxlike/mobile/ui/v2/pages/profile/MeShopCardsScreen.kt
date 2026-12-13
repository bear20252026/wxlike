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

/** 小店与卡包页 UiState：无 shop/card 投影，终态 UNAVAILABLE。 */
data class MeShopCardsUiState(val status: ContactsStatus = ContactsStatus.UNAVAILABLE)

class MeShopCardsStateHolder(
    @Suppress("unused") private val scope: CoroutineScope,
) : ContactsStateHolder<MeShopCardsUiState>(MeShopCardsUiState()) {
    fun load() = update { copy(status = ContactsStatus.UNAVAILABLE) }
}

/**
 * 「小店与卡包」二级屏（设计图 A 版第五行）。
 * 真实情况：FFI 无 shop 与 card 系列方法，walletBalance 不等同卡包/小店；不渲染示例卡券与商品。
 */
@Composable
fun MeShopCardsScreen(nav: WxNav) {
    val scope = rememberCoroutineScope()
    val holder = remember { MeShopCardsStateHolder(scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    MeUnavailableScaffold(
        title = "小店与卡包",
        reason = ME_SHOP_CARDS_REASON,
        status = state.status,
        onBack = { nav.pop() },
        onRetry = holder::load,
    )
}
