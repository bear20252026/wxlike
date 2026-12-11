package com.wxlike.mobile.ui.v2

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.wxlike.mobile.WxlikeApp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.di.CoreState
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxToastHost
import com.wxlike.mobile.ui.v2.pages.CardsPage
import com.wxlike.mobile.ui.v2.pages.CallPage
import com.wxlike.mobile.ui.v2.pages.ChannelsPage
import com.wxlike.mobile.ui.v2.pages.ChatPage
import com.wxlike.mobile.ui.v2.pages.ChatsPage
import com.wxlike.mobile.ui.v2.pages.ContactsPage
import com.wxlike.mobile.ui.v2.pages.DiscoverPage
import com.wxlike.mobile.ui.v2.pages.FavoritesPage
import com.wxlike.mobile.ui.v2.pages.LocationPage
import com.wxlike.mobile.ui.v2.pages.LoginPage
import com.wxlike.mobile.ui.v2.pages.MePage
import com.wxlike.mobile.ui.v2.pages.MiniPage
import com.wxlike.mobile.ui.v2.pages.MomentsHomePage
import com.wxlike.mobile.ui.v2.pages.MomentsPage
import com.wxlike.mobile.ui.v2.pages.MyCodePage
import com.wxlike.mobile.ui.v2.pages.ShopCardsPage
import com.wxlike.mobile.ui.v2.pages.StickerWorkPage
import com.wxlike.mobile.ui.v2.pages.AccountSecurityPage
import com.wxlike.mobile.ui.v2.pages.AvCallSettingsPage
import com.wxlike.mobile.ui.v2.pages.ChatHistoryPage
import com.wxlike.mobile.ui.v2.pages.ChatSettingsPage
import com.wxlike.mobile.ui.v2.pages.DisplaySettingsPage
import com.wxlike.mobile.ui.v2.pages.FriendPermissionsPage
import com.wxlike.mobile.ui.v2.pages.GroupInfoPage
import com.wxlike.mobile.ui.v2.pages.MoreSettingsPage
import com.wxlike.mobile.ui.v2.pages.NotificationSettingsPage
import com.wxlike.mobile.ui.v2.pages.PaymentChatPage
import com.wxlike.mobile.ui.v2.pages.PrivacyPermissionsPage
import com.wxlike.mobile.ui.v2.pages.ProfileEditPage
import com.wxlike.mobile.ui.v2.pages.SettingsOtherPage
import com.wxlike.mobile.ui.v2.pages.StoragePage
import com.wxlike.mobile.ui.v2.pages.NewFriendsPage
import com.wxlike.mobile.ui.v2.pages.OfficialPage
import com.wxlike.mobile.ui.v2.pages.PayPage
import com.wxlike.mobile.ui.v2.pages.ProfilePage
import com.wxlike.mobile.ui.v2.pages.ReadingPage
import com.wxlike.mobile.ui.v2.pages.RedPacketPage
import com.wxlike.mobile.ui.v2.pages.ScanPage
import com.wxlike.mobile.ui.v2.pages.SearchPage
import com.wxlike.mobile.ui.v2.pages.SettingsPage
import com.wxlike.mobile.ui.v2.pages.StatusPage
import com.wxlike.mobile.ui.v2.pages.StickersPage
import com.wxlike.mobile.ui.v2.pages.TransferPage
import com.wxlike.mobile.ui.v2.pages.WalletPage
import kotlinx.coroutines.delay

/**
 * 真实核心仓库（WxlikeClient 动作层）。为 null 表示核心未就绪/打开失败，
 * 页面必须退化为"演示数据"并显式标注，不得伪造成功。
 */
val LocalWxRepository = androidx.compose.runtime.compositionLocalOf<CoreRepository?> { null }

/** 一个导航目的地：页面 + 可选参数（会话 id / 联系人 id / 文章 id）。 */
data class WxDest(val page: WxPage, val arg: String? = null)

/** 手写页面栈（不引入 navigation-compose 依赖，返回键行为可控）。 */
class WxNav(initial: WxPage = WxPage.LOGIN) {
    private val stack = mutableStateListOf(WxDest(initial))

    val current: WxDest get() = stack[stack.lastIndex]
    val depth: Int get() = stack.size
    val canGoBack: Boolean get() = stack.size > 1

    fun push(page: WxPage, arg: String? = null) {
        stack.add(WxDest(page, arg))
    }

    fun replace(page: WxPage, arg: String? = null) {
        stack[stack.lastIndex] = WxDest(page, arg)
    }

    fun pop(): Boolean {
        if (stack.size <= 1) return false
        stack.removeAt(stack.lastIndex)
        return true
    }

    fun popToRoot() {
        while (stack.size > 1) stack.removeAt(stack.lastIndex)
    }

    /** 切换底部主 Tab：回到栈底并替换成目标 Tab 页。 */
    fun switchTab(page: WxPage) {
        popToRoot()
        stack[0] = WxDest(page)
    }

    /** 重置整个栈（登录成功、退出登录）。 */
    fun reset(page: WxPage) {
        stack.clear()
        stack.add(WxDest(page))
    }
}

@Composable
fun WxApp(
    nav: WxNav = remember { WxNav() },
    repository: CoreRepository? = null,
) {
    var toast by remember { mutableStateOf<String?>(null) }
    val showToast: (String) -> Unit = { toast = it }

    LaunchedEffect(toast) {
        if (toast != null) {
            delay(1800)
            toast = null
        }
    }

    CompositionLocalProvider(
        LocalWxToast provides showToast,
        LocalWxRepository provides repository,
    ) {
        Box(Modifier.fillMaxSize().background(WxColor.page)) {
            when (nav.current.page) {
                WxPage.CHATS -> ChatsPage(nav)
                WxPage.CHAT -> ChatPage(nav, nav.current.arg)
                WxPage.CONTACTS -> ContactsPage(nav)
                WxPage.PROFILE -> ProfilePage(nav, nav.current.arg)
                WxPage.NEWFRIENDS -> NewFriendsPage(nav)
                WxPage.OFFICIAL -> OfficialPage(nav)
                WxPage.DISCOVER -> DiscoverPage(nav)
                WxPage.MOMENTS -> MomentsPage(nav)
                WxPage.CHANNELS -> ChannelsPage(nav)
                WxPage.MINI -> MiniPage(nav)
                WxPage.SEARCH -> SearchPage(nav)
                WxPage.SCAN -> ScanPage(nav)
                WxPage.READING -> ReadingPage(nav, nav.current.arg)
                WxPage.LOCATION -> LocationPage(nav)
                WxPage.ME -> MePage(nav)
                WxPage.STATUS -> StatusPage(nav)
                WxPage.MYCODE -> MyCodePage(nav)
                WxPage.FAVORITES -> FavoritesPage(nav)
                WxPage.CARDS -> CardsPage(nav)
                WxPage.STICKERS -> StickersPage(nav)
                WxPage.SETTINGS -> SettingsPage(nav)
                WxPage.LOGIN -> LoginPage(nav)
                WxPage.WALLET -> WalletPage(nav)
                WxPage.PAY -> PayPage(nav)
                WxPage.TRANSFER -> TransferPage(nav)
                WxPage.REDPACKET -> RedPacketPage(nav)
                WxPage.CALL -> CallPage(nav)
                WxPage.MOMENTS_HOME -> MomentsHomePage(nav)
                WxPage.SHOP_CARDS -> ShopCardsPage(nav)
                WxPage.STICKER_WORK -> StickerWorkPage(nav)
                /* ---- v4 二级页（14 个新页面；2 个聊天组件态暂复用 ChatPage） ---- */
                WxPage.GROUP_INFO -> GroupInfoPage(nav)
                WxPage.SETTINGS_OTHER -> SettingsOtherPage(nav)
                WxPage.CHAT_HISTORY -> ChatHistoryPage(nav)
                WxPage.AV_CALL_SETTINGS -> AvCallSettingsPage(nav)
                WxPage.CHAT_SETTINGS -> ChatSettingsPage(nav)
                WxPage.MORE_SETTINGS -> MoreSettingsPage(nav)
                WxPage.STORAGE -> StoragePage(nav)
                WxPage.FRIEND_PERMISSIONS -> FriendPermissionsPage(nav)
                WxPage.DISPLAY_SETTINGS -> DisplaySettingsPage(nav)
                WxPage.NOTIFICATION_SETTINGS -> NotificationSettingsPage(nav)
                WxPage.PRIVACY_PERMISSIONS -> PrivacyPermissionsPage(nav)
                WxPage.ACCOUNT_SECURITY -> AccountSecurityPage(nav)
                WxPage.PROFILE_EDIT -> ProfileEditPage(nav)
                WxPage.PAY_CHAT -> PaymentChatPage(nav)
                // 组件态非独立路由（01 空态 / 02 附件面板）：暂复用 ChatPage 分发，
                // 后续由聊天页内部面板与 WxChat 控件承接。
                WxPage.CHAT_EMPTY_STATE -> ChatPage(nav, nav.current.arg)
                WxPage.CHAT_ATTACHMENT_SHEET -> ChatPage(nav, nav.current.arg)
            }
            WxToastHost(toast)
        }

        BackHandler(enabled = nav.canGoBack) { nav.pop() }
    }
}

/**
 * v2 UI 入口：把真实核心（AppContainer.repository）注入 CompositionLocal。
 * 核心未就绪时 repository 为 null，页面自行退化到演示态。
 */
@Composable
fun WxV2Root() {
    val context = LocalContext.current
    val container = (context.applicationContext as WxlikeApp).container
    val coreState by container.coreState.collectAsStateWithLifecycle()
    val repository = if (coreState is CoreState.Ready) container.repository else null
    val nav = remember { WxNav(WxPage.LOGIN) }

    WxApp(nav = nav, repository = repository)
}
