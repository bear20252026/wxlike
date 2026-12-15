package com.wxlike.mobile.ui.v2.pages.profile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.model.MeProfileUiModel
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStateHolder
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStatus
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** 我页主页 UiState（D7：一页一 UiState）。头部资料走真实 me() 投影，菜单为静态设计图条目。 */
data class MeHomeUiState(
    val status: ContactsStatus = ContactsStatus.LOADING,
    val profile: MeProfileUiModel? = null,
    val errorCode: String? = null,
    val errorMessage: String? = null,
)

/** 我页主页 StateHolder：仅头部资料需要加载；7 个入口为稳定导航描述，不造假数据。 */
class MeHomeStateHolder(
    private val repo: CoreRepository?,
    private val scope: CoroutineScope,
) : ContactsStateHolder<MeHomeUiState>(MeHomeUiState()) {

    fun load() {
        val repository = repo
        if (repository == null) {
            update { copy(status = ContactsStatus.UNAVAILABLE) }
            return
        }
        update { copy(status = ContactsStatus.LOADING, errorCode = null, errorMessage = null) }
        scope.launch {
            runCatching { repository.meProfile() }
                .onSuccess { profile -> update { copy(status = ContactsStatus.READY, profile = profile) } }
                .onFailure { t ->
                    val failure = t as? com.wxlike.mobile.core.CoreFailure
                    update {
                        copy(
                            status = ContactsStatus.FAILED,
                            errorCode = failure?.stableCode() ?: "UNKNOWN",
                            errorMessage = t.message ?: t.javaClass.simpleName,
                        )
                    }
                }
        }
    }
}

/** iconKey → WxIcons.Me.*Line 细线描边矢量 + 主题色（颜色只走 WxColor token）。 */
private fun meIconStyle(iconKey: String): Pair<ImageVector, Color> = when (iconKey) {
    "service" -> WxIcons.Me.ServiceLine to WxColor.green
    "favorite_cube" -> WxIcons.Me.FavoriteCubeLine to WxColor.blue
    "moments" -> WxIcons.Me.MomentsLine to WxColor.blue
    "works" -> WxIcons.Me.WorksLine to WxColor.blue
    "shop_awning" -> WxIcons.Me.ShopAwningLine to WxColor.brandRed
    "emoji_grin" -> WxIcons.Me.EmojiGrinLine to WxColor.yellowEmoji
    "settings_gear" -> WxIcons.Me.SettingsGearLine to WxColor.blue
    else -> WxIcons.Nav.ChevronRight to WxColor.ink4
}

/** 目的地字符串键 → WxDestination sealed 强类型（D8：禁止裸 String 路由）。 */
private fun meDestination(key: String): WxDestination = when (key) {
    MeDestKeys.SERVICES -> WxDestination.MeServices
    MeDestKeys.FAVORITES -> WxDestination.MeFavorites
    MeDestKeys.MOMENTS -> WxDestination.MeMoments
    MeDestKeys.WORKS -> WxDestination.MeWorks
    MeDestKeys.SHOP_CARDS -> WxDestination.MeShopCards
    MeDestKeys.STICKERS -> WxDestination.MeStickers
    MeDestKeys.SETTINGS -> WxDestination.MeSettings
    else -> WxDestination.MeHome
}

/**
 * 「我」Tab 主页（设计图 A 版 local-1200x1246.png 1:1 结构）：
 * 头像/昵称区（真实 me()）→ 组0 服务 → 组1 收藏/朋友圈/作品/小店与卡包/表情 → 组2 设置 → 底部 Tab。
 * 服务/收藏/作品/小店与卡包进入本线显式 Unavailable 屏；朋友圈/表情/设置复用既有真实路由。
 */
@Composable
fun MeHomeScreen(nav: WxNav) {
    val repo = LocalWxRepository.current
    val scope = rememberCoroutineScope()
    val holder = remember(repo) { MeHomeStateHolder(repo, scope) }
    val state by holder.state.collectAsState()
    LaunchedEffect(Unit) { holder.load() }

    val groups = remember { meEntryGroups() }

    WxScreen(bg = WxColor.page) {
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState()),
        ) {
            MeProfileHeader(
                profile = state.profile,
                status = state.status,
                onRetry = holder::load,
                onHeaderClick = { nav.push(WxDestination.MeProfileEdit) },
                onQrClick = { nav.push(WxDestination.MeMyCode) },
                errorCode = state.errorCode,
                errorMessage = state.errorMessage,
            )
            MeGroupGap()
            groups.forEach { group ->
                MeGroupCard {
                    group.forEachIndexed { index, entry ->
                        val (icon, tint) = meIconStyle(entry.iconKey)
                        MeMenuRow(
                            icon = icon,
                            tint = tint,
                            label = entry.label,
                            showDivider = index < group.lastIndex,
                            onClick = { nav.push(meDestination(entry.destination)) },
                        )
                    }
                }
                MeGroupGap()
            }
            Spacer(Modifier.height(12.dp))
        }
        WxTabBar(active = WxPage.ME, onSelect = { page -> nav.switchTab(page) }, discoverDot = false)
    }
}
