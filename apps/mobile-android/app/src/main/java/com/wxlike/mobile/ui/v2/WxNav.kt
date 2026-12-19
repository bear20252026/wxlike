/**
 * WxNav —— 手写页面栈与 v2 导航宿主（不引入 navigation-compose）。
 *
 * C-1 架构边界：**路由唯一入口 = [com.wxlike.mobile.ui.v2.navigation.WxDestination]**。
 * - 页面跳转（push）的唯一公开入口是 `WxNav.push(WxDestination)`；参数化路由（会话 id、
 *   联系人 id、转账收款人、红包模式等）必须封装为 WxDestination 子类，禁止在调用点手写
 *   navigate 字符串字面量路由（例如 route/{id} 形式的手工拼接）。
 * - `WxDestination.toPageAndArg()` 把强类型目的地适配到既有 [WxPage] 枚举栈，同一页面仍落在
 *   同一处、arg 原样透传，返回栈行为不变；[WxPage] 枚举保持不动。
 * - `switchTab` / `reset` / `replace` 是栈级 Tab 切换 / 重置 / 替换原语（操作栈底或当前项），
 *   不承载参数化路由，仍以 [WxPage] 枚举表达。
 * - 架构守卫 `scripts/qa/android-arch-guard.sh` 第 3 条禁止本文件出现裸 navigate 字符串字面量调用。
 */
package com.wxlike.mobile.ui.v2

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.launch
import com.wxlike.mobile.WxlikeApp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.call.CallSignalingGateway
import com.wxlike.mobile.data.favorites.FavoritesGateway
import com.wxlike.mobile.di.CoreState
import com.wxlike.mobile.di.SessionRestoreState
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxToastHost
import com.wxlike.mobile.ui.v2.pages.cards.CardsPage
import com.wxlike.mobile.ui.v2.pages.ChannelsPage
import com.wxlike.mobile.ui.v2.pages.chat.ChatPage
import com.wxlike.mobile.ui.v2.pages.ChatsPage
import com.wxlike.mobile.ui.v2.pages.DiscoverPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverChannelsPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverGamePage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverListenPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverLivePage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverLookPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverMainPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverMiniPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverMomentsPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverNearbyPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverScanPage
import com.wxlike.mobile.ui.v2.pages.discover.DiscoverSearchHubPage
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsHomeScreen
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsTagsScreen
import com.wxlike.mobile.ui.v2.pages.contacts.EnterpriseContactsScreen
import com.wxlike.mobile.ui.v2.pages.contacts.FriendProfileScreen
import com.wxlike.mobile.ui.v2.pages.contacts.GroupChatsScreen
import com.wxlike.mobile.ui.v2.pages.contacts.NewFriendsScreen
import com.wxlike.mobile.ui.v2.pages.contacts.OfficialAccountsScreen
import com.wxlike.mobile.ui.v2.pages.contacts.OnlyChatScreen
import com.wxlike.mobile.ui.v2.pages.contacts.ServiceAccountsScreen
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.navigation.toPageAndArg
import com.wxlike.mobile.ui.v2.feature.favorites.FavoritesSendScreen
import com.wxlike.mobile.ui.v2.feature.media.MediaPickerScreen
import com.wxlike.mobile.ui.v2.pages.favorites.FavoritesPage
import com.wxlike.mobile.ui.v2.pages.LocationPage
import com.wxlike.mobile.ui.v2.pages.auth.LoginPage
import com.wxlike.mobile.ui.v2.pages.profile.MeFavoritesScreen
import com.wxlike.mobile.ui.v2.pages.profile.MeHomeScreen
import com.wxlike.mobile.ui.v2.pages.profile.MeServicesScreen
import com.wxlike.mobile.ui.v2.pages.profile.MeShopCardsScreen
import com.wxlike.mobile.ui.v2.pages.profile.MeWorksScreen
import com.wxlike.mobile.ui.v2.pages.MiniPage
import com.wxlike.mobile.ui.v2.pages.MomentsHomePage
import com.wxlike.mobile.ui.v2.pages.MomentsPage
import com.wxlike.mobile.ui.v2.pages.profile.MyCodePage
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
import com.wxlike.mobile.ui.v2.pages.PayPage
import com.wxlike.mobile.ui.v2.pages.ReadingPage
import com.wxlike.mobile.ui.v2.pages.RedPacketPage
import com.wxlike.mobile.ui.v2.pages.ScanPage
import com.wxlike.mobile.ui.v2.pages.SearchPage
import com.wxlike.mobile.ui.v2.pages.settings.SettingsPage
import com.wxlike.mobile.ui.v2.pages.status.StatusPage
import com.wxlike.mobile.ui.v2.pages.stickers.StickersPage
import com.wxlike.mobile.ui.v2.pages.TransferPage
import com.wxlike.mobile.ui.v2.pages.UnavailableScreen
import com.wxlike.mobile.ui.v2.pages.WalletPage
import kotlinx.coroutines.delay

/**
 * 真实核心仓库（WxlikeClient 动作层）。为 null 表示核心未就绪/打开失败，
 * 页面必须退化为"演示数据"并显式标注，不得伪造成功。
 */
val LocalWxRepository = androidx.compose.runtime.compositionLocalOf<CoreRepository?> { null }

/**
 * 冷启动会话恢复被拒绝（密文篡改/密钥失效/Keystore 不可用）的原因。
 * 登录页据此展示真实降级原因，而不是静默停在登录屏或假成功。null 表示无拒绝原因。
 */
val LocalSessionRejectedReason = compositionLocalOf<String?> { null }

/**
 * 通话信令网关（AppContainer 生产装配，data 层薄 HTTP + 统一 401 续期）。
 * null 表示核心/会话未就绪，CallViewModel 落显式 Unavailable 态，不伪造接通。
 */
val LocalCallSignalingGateway = compositionLocalOf<CallSignalingGateway?> { null }

/** 收藏读取网关（AppContainer 生产装配）。null 时 FavoritesSendViewModel 落显式失败态。 */
val LocalFavoritesGateway = compositionLocalOf<FavoritesGateway?> { null }

/**
 * 一个导航目的地：页面 + 可选参数（会话 id / 联系人 id / 文章 id）。
 * [destination] 为 D8 强类型目的地（新线 Call/MediaPicker/FavoritesSend），
 * 旧栈 page/arg 仅作适配；新页面优先从 [destination] 取结构化参数，禁止裸 String? 混塞。
 */
data class WxDest(
    val page: WxPage,
    val arg: String? = null,
    val destination: WxDestination? = null,
)

/** 手写页面栈（不引入 navigation-compose 依赖，返回键行为可控）。 */
class WxNav(initial: WxPage = WxPage.LOGIN) {
    private val stack = mutableStateListOf(WxDest(initial))

    val current: WxDest get() = stack[stack.lastIndex]
    val depth: Int get() = stack.size
    val canGoBack: Boolean get() = stack.size > 1

    /**
     * 路由唯一入口（C-1）：强类型 [WxDestination] 适配到既有 WxPage 栈并保留 destination，
     * 返回栈行为不变。旧的「枚举 + 字符串参数」裸重载已移除，调用点一律走本方法。
     */
    fun push(dest: WxDestination) {
        val (page, arg) = dest.toPageAndArg()
        stack.add(WxDest(page, arg, dest))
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
    sessionRejectedReason: String? = null,
    callSignalingGateway: CallSignalingGateway? = null,
    favoritesGateway: FavoritesGateway? = null,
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
        LocalSessionRejectedReason provides sessionRejectedReason,
        LocalCallSignalingGateway provides callSignalingGateway,
        LocalFavoritesGateway provides favoritesGateway,
    ) {
        Box(Modifier.fillMaxSize().background(WxColor.page)) {
            when (nav.current.page) {
                WxPage.CHATS -> ChatsPage(nav)
                WxPage.CHAT -> ChatPage(nav, nav.current.arg)
                WxPage.CONTACTS -> ContactsHomeScreen(nav)
                WxPage.PROFILE -> FriendProfileScreen(nav, nav.current.arg ?: "")
                WxPage.NEWFRIENDS -> NewFriendsScreen(nav)
                WxPage.OFFICIAL -> OfficialAccountsScreen(nav)
                WxPage.ONLY_CHAT -> OnlyChatScreen(nav)
                WxPage.GROUP_CHAT -> GroupChatsScreen(nav)
                WxPage.CONTACTS_TAGS -> ContactsTagsScreen(nav)
                WxPage.SERVICE_ACCOUNT -> ServiceAccountsScreen(nav)
                WxPage.ENTERPRISE_CONTACTS -> EnterpriseContactsScreen(nav)
                WxPage.DISCOVER -> DiscoverMainPage(nav)
                WxPage.MOMENTS -> MomentsPage(nav)
                WxPage.CHANNELS -> DiscoverChannelsPage(nav)
                WxPage.MINI -> DiscoverMiniPage(nav)
                WxPage.SEARCH -> SearchPage(nav)
                WxPage.SCAN -> DiscoverScanPage(nav)
                /* ---- 发现线改版新增路由（discover/ 独立文件，D7/D8） ---- */
                WxPage.LIVE -> DiscoverLivePage(nav)
                WxPage.LISTEN -> DiscoverListenPage(nav)
                WxPage.LOOK -> DiscoverLookPage(nav)
                WxPage.SEARCH_HUB -> DiscoverSearchHubPage(nav)
                WxPage.NEARBY -> DiscoverNearbyPage(nav)
                WxPage.GAME -> DiscoverGamePage(nav)
                WxPage.READING -> ReadingPage(nav, nav.current.arg)
                WxPage.LOCATION -> LocationPage(nav)
                /* ---- 我线改版（ui/v2/pages/profile/，D7/D8）：ME Tab 指向新主页，4 个缺后端入口进 Unavailable 屏 ---- */
                WxPage.ME -> MeHomeScreen(nav)
                WxPage.ME_SERVICES -> MeServicesScreen(nav)
                WxPage.ME_FAVORITES -> MeFavoritesScreen(nav)
                WxPage.ME_WORKS -> MeWorksScreen(nav)
                WxPage.ME_SHOP_CARDS -> MeShopCardsScreen(nav)
                WxPage.STATUS -> StatusPage(nav)
                WxPage.MYCODE -> MyCodePage(nav)
                WxPage.FAVORITES -> FavoritesPage(nav)
                WxPage.CARDS -> CardsPage(nav)
                WxPage.STICKERS -> StickersPage(nav)
                WxPage.SETTINGS -> SettingsPage(nav)
                WxPage.LOGIN -> LoginPage(nav)
                WxPage.WALLET -> WalletPage(nav)
                WxPage.PAY -> PayPage(nav)
                WxPage.TRANSFER -> TransferPage(nav, nav.current.arg)
                WxPage.REDPACKET -> RedPacketPage(nav, nav.current.arg)
                WxPage.CALL -> UnavailableScreen(
                    featureName = "音视频通话",
                    deferredReason = "WebRTC 媒体面与 call/rtc.* FFI、服务端信令路由在 0.6.0 延后（501 Unavailable），不模拟通话计时/接通/挂断。",
                    nav = nav,
                )
                WxPage.MOMENTS_HOME -> DiscoverMomentsPage(nav)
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
                /* ---- Phase 1：单聊通话 / 媒体选择 / 发送收藏（feature/ 独立文件，D7/D8） ---- */
                WxPage.CALL_V2 -> UnavailableScreen(
                    featureName = "音视频通话",
                    deferredReason = "WebRTC 媒体面在 0.6.0 延后（501 Unavailable）；信令/媒体 FFI 未导出，不渲染半成品通话界面。",
                    nav = nav,
                )
                WxPage.MEDIA_PICKER -> MediaPickerScreen(nav)
                WxPage.FAVORITES_SEND -> {
                    val convId = (nav.current.destination as? WxDestination.FavoritesSend)
                        ?.conversationId?.value.orEmpty()
                    FavoritesSendScreen(nav, convId)
                }
            }
            WxToastHost(toast)
        }

        BackHandler(enabled = nav.canGoBack) { nav.pop() }
    }
}

/**
 * v2 UI 入口：把真实核心（AppContainer.repository）注入 CompositionLocal。
 *
 * 冷启动会话门（0.6.0 Task 5）：核心打开 + Keystore 会话恢复完成前显示启动加载，
 * 不闪登录屏；恢复成功直接 reset 到会话列表，无凭证/被拒绝则停在登录屏，拒绝原因
 * 经 [LocalSessionRejectedReason] 传给登录页如实展示。核心未就绪时 repository 为 null，
 * 页面自行退化到显式阻塞态。
 */
@Composable
fun WxV2Root() {
    val context = LocalContext.current
    val container = (context.applicationContext as WxlikeApp).container
    val coreState by container.coreState.collectAsStateWithLifecycle()
    val sessionState by container.sessionRestoreState.collectAsStateWithLifecycle()
    val nav = remember { WxNav(WxPage.LOGIN) }
    val scope = rememberCoroutineScope()
    // 冷启动重试按钮的屏级在途标记：点击后立即禁用按钮并显示「重试中…」，覆盖状态切到
    // Restoring（整屏切启动加载）前的短暂窗口；容器级单飞（AppContainer.retrySingleFlight）
    // 是最终防连点兜底，屏级标记只负责即时 UI 反馈。
    var retryInFlight by remember { mutableStateOf(false) }

    // 导航决策抽到纯函数 decideSessionNavigation（JVM 可单测，issue #514 P0-3）；
    // 这里只负责执行动作。记住上一次状态，区分「冷启动首次 Restored」与「运行期静默续期
    // Restored(v1)→Restored(v2)」：后者用户可能正在聊天详情页，绝不能踢回会话列表；
    // Rejected/LoggedOut 必须回登录页（旧实现这两条是 Unit，续期失败永远不回登录页）。
    var previousSessionState by remember {
        mutableStateOf<SessionRestoreState>(SessionRestoreState.Restoring)
    }
    LaunchedEffect(sessionState) {
        val action = decideSessionNavigation(
            previous = previousSessionState,
            current = sessionState,
            currentPage = nav.current.page,
        )
        when (action) {
            is SessionNavAction.ResetTo -> nav.reset(action.page)
            SessionNavAction.Stay -> Unit
        }
        previousSessionState = sessionState
    }

    if (coreState is CoreState.Loading || sessionState is SessionRestoreState.Restoring) {
        SessionBootSplash()
        return
    }

    // 冷启动过期 access 刷新因网络/5xx 失败：凭证保留、未踢登录，给一个显式重试屏，
    // 而不是落到登录页或「已登录但打不开」的卡死态。
    val unavailable = sessionState as? SessionRestoreState.Unavailable
    if (unavailable != null) {
        SessionUnavailableScreen(
            reason = unavailable.reason,
            inFlight = retryInFlight,
            onRetry = {
                // 屏级即时防连点；真正的在途互斥与容器级 appScope detach 由 AppContainer 内的单飞闸保证。
                if (!retryInFlight) {
                    retryInFlight = true
                    scope.launch {
                        try {
                            container.retrySessionRestore()
                        } finally {
                            retryInFlight = false
                        }
                    }
                }
            },
        )
        return
    }

    val repository = if (coreState is CoreState.Ready) container.repository else null
    val rejectedReason = (sessionState as? SessionRestoreState.Rejected)?.reason
    WxApp(
        nav = nav,
        repository = repository,
        sessionRejectedReason = rejectedReason,
        callSignalingGateway = container.callSignalingGateway,
        favoritesGateway = container.favoritesGateway,
    )
}

/**
 * 冷启动「临时不可用」屏：保留登录凭证，仅提示网络/服务瞬时问题并提供重试，绝不回登录页。
 * [inFlight] 为 true（重试在途）时按钮禁用并显示加载指示，防止慢网连点并发刷新同一枚一次性
 * refresh_token；容器级单飞在 AppContainer 内兜底。
 */
@Composable
private fun SessionUnavailableScreen(reason: String, inFlight: Boolean, onRetry: () -> Unit) {
    Box(
        modifier = Modifier.fillMaxSize().background(WxColor.page),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
            modifier = Modifier.padding(24.dp),
        ) {
            Text(
                text = "登录态暂时无法恢复",
                style = WxType.navTitle,
                color = WxColor.value,
            )
            Text(
                text = "网络或服务暂时不可用，已保留你的登录信息。请检查网络后重试，无需重新登录。",
                style = WxType.caption,
                color = WxColor.value,
                modifier = Modifier.padding(top = 12.dp),
            )
            Text(
                text = reason,
                style = WxType.caption,
                color = WxColor.value,
                modifier = Modifier.padding(top = 8.dp),
            )
            Button(
                onClick = onRetry,
                enabled = !inFlight,
                modifier = Modifier.padding(top = 20.dp),
            ) {
                if (inFlight) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = WxColor.green,
                    )
                    Spacer(Modifier.width(8.dp))
                    Text("重试中…")
                } else {
                    Text("重试")
                }
            }
        }
    }
}

/** 启动恢复中的全屏加载（不展示任何假会话/假首屏数据）。 */
@Composable
private fun SessionBootSplash() {
    Box(
        modifier = Modifier.fillMaxSize().background(WxColor.page),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
            CircularProgressIndicator(color = WxColor.green)
            Text(
                text = "正在恢复登录态…",
                style = WxType.caption,
                color = WxColor.value,
                modifier = Modifier.padding(top = 12.dp),
            )
        }
    }
}
