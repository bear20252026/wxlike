package com.wxlike.mobile.ui.v2.navigation

import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.feature.call.CallKind

/**
 * 全 App 强类型目的地（架构边界 D8 / C-1：路由唯一入口 = [WxDestination]）。
 *
 * 所有页面跳转（push）都走本密封接口；[toPageAndArg] 适配到既有 [WxPage] 枚举栈，
 * 同一个页面仍落在同一处、arg 原样透传，返回栈行为不变。通讯录 / 发现 / 我线及旧栈二级页
 * 均已收口到本文件，禁止在调用点手写 `navigate("route/{id}")` 或拼接路由字符串。
 */
@JvmInline
value class ContactId(val value: String)

@JvmInline
value class ConversationId(val value: String)

sealed interface WxDestination {
    /** 通讯录主页（图标重画 + 真实好友分组）。 */
    data object ContactsHome : WxDestination

    /** 新的朋友。 */
    data object NewFriends : WxDestination

    /** 仅聊天的朋友（无投影 → Unavailable + 操作禁用）。 */
    data object OnlyChat : WxDestination

    /** 群聊（conversations() 过滤 group）。 */
    data object GroupChats : WxDestination

    /** 通讯录标签（只读 friends().tags 投影；写操作缺失）。 */
    data object ContactsTags : WxDestination

    /** 公众号（无 official 通道 → Unavailable）。 */
    data object OfficialAccounts : WxDestination

    /** 服务号（无 official 通道 → Unavailable）。 */
    data object ServiceAccounts : WxDestination

    /** 企业联系人（无 enterprise 通道 → Unavailable）。 */
    data object EnterpriseContacts : WxDestination

    /** 好友资料（参数为强类型 [ContactId]，不再是裸字符串）。 */
    data class FriendProfile(val contactId: ContactId) : WxDestination

    /** 从群聊/好友行进入真实会话（强类型 [ConversationId]）。 */
    data class OpenChat(val conversationId: ConversationId) : WxDestination

    /* ---- 发现线（ui/v2/pages/discover/，D7 一屏一文件；全部无参，禁止裸 String? 区分） ---- */
    data object DiscoverMain : WxDestination
    data object DiscoverMoments : WxDestination
    data object DiscoverChannels : WxDestination
    data object DiscoverLive : WxDestination
    data object DiscoverScan : WxDestination
    data object DiscoverListen : WxDestination
    data object DiscoverLook : WxDestination
    data object DiscoverSearchHub : WxDestination
    data object DiscoverNearby : WxDestination
    data object DiscoverGame : WxDestination
    data object DiscoverMini : WxDestination

    /* ---- Phase 1：单聊通话 / 媒体选择 / 发送收藏（ui/v2/feature/，D8 强类型，禁止裸 String? 混塞） ---- */

    /**
     * 单聊通话（一套路由、一个状态模型，三态复用）。
     * @param conversationId 强类型会话 id（[OpenChat] 同款）；@param peerId 对端 user_id；
     * @param kind 真实通话类型（audio/video），由信令决定，不能只改 UI 标签；
     * @param isCaller true=主叫（等待对方接受），false=被叫（来电接听）。
     */
    data class Call(
        val conversationId: ConversationId,
        val peerId: String,
        val peerName: String,
        val peerWxid: String = "",
        val kind: CallKind = CallKind.AUDIO,
        val isCaller: Boolean = true,
    ) : WxDestination

    /** 全屏媒体选择（多选 + 原图 + 预览/发送）；无参，配置走页面内默认值。 */
    data object MediaPicker : WxDestination

    /** 发送收藏页；[conversationId] 为目标会话，null 表示从收藏入口独立浏览（Phase 2 再接发送）。 */
    data class FavoritesSend(val conversationId: ConversationId? = null) : WxDestination

    /* ---- 我线（ui/v2/pages/profile/，D7 一屏一文件 / D8 强类型目的地；全部无参，禁止裸 String? 区分） ---- */
    /** 「我」Tab 主页（头像/昵称区 + 7 入口）。 */
    data object MeHome : WxDestination
    /** 服务（无服务聚合投影 → 本线 Unavailable 屏）。 */
    data object MeServices : WxDestination
    /** 收藏（无收藏列表读取 → Unavailable 屏）。 */
    data object MeFavorites : WxDestination
    /** 朋友圈（复用发现线 MOMENTS_HOME，目标页自身 Unavailable）。 */
    data object MeMoments : WxDestination
    /** 作品（无作品投影 → Unavailable 屏）。 */
    data object MeWorks : WxDestination
    /** 小店与卡包（无 shop/card 投影 → Unavailable 屏）。 */
    data object MeShopCards : WxDestination
    /** 表情（复用既有 STICKERS 路由：本地表情真实，商店缺失）。 */
    data object MeStickers : WxDestination
    /** 设置（复用既有 SETTINGS 路由）。 */
    data object MeSettings : WxDestination
    /** 头部头像/昵称区点击 → 既有个人资料编辑页。 */
    data object MeProfileEdit : WxDestination
    /** 头部二维码 → 既有我的二维码页（交接 BLOCKED 目标，真实存在）。 */
    data object MeMyCode : WxDestination

    /* ---- C-1：旧 WxPage 栈全部 push 路由补全为强类型目的地（toPageAndArg 映射保持原页面/原 arg） ---- */

    /** 聊天 Tab 主页（WxPage.CHATS）。 */
    data object ChatsHome : WxDestination

    /** 收藏列表（WxPage.FAVORITES；区别于我线 [MeFavorites] → ME_FAVORITES）。 */
    data object Favorites : WxDestination

    /** 转账（参数为收款人/会话 id，原样透传到 WxPage.TRANSFER 的 arg）。 */
    data class Transfer(val peerId: String) : WxDestination

    /**
     * 红包（WxPage.REDPACKET）。
     * @param conversationId 会话 id（聊天内发红包）；@param openCovers true=打开红包封面选择（旧 arg="covers"）。
     */
    data class RedPacket(val conversationId: String = "", val openCovers: Boolean = false) : WxDestination

    /** 聊天信息（WxPage.GROUP_INFO）。 */
    data object GroupInfo : WxDestination
    /** 聊天设置（WxPage.CHAT_SETTINGS）。 */
    data object ChatSettings : WxDestination
    /** 全局搜索（WxPage.SEARCH）。 */
    data object Search : WxDestination
    /** 收付款（WxPage.PAY）。 */
    data object Pay : WxDestination
    /** 我的状态（WxPage.STATUS）。 */
    data object Status : WxDestination
    /** 服务/钱包（WxPage.WALLET）。 */
    data object Wallet : WxDestination
    /** 贴图作品页（WxPage.STICKER_WORK）。 */
    data object StickerWork : WxDestination
    /** 小店与卡包（WxPage.SHOP_CARDS；区别于我线 [MeShopCards] → ME_SHOP_CARDS）。 */
    data object ShopCards : WxDestination
    /** 账号安全（WxPage.ACCOUNT_SECURITY）。 */
    data object AccountSecurity : WxDestination
    /** 个人信息与权限（WxPage.PRIVACY_PERMISSIONS）。 */
    data object PrivacyPermissions : WxDestination
    /** 通知设置（WxPage.NOTIFICATION_SETTINGS）。 */
    data object NotificationSettings : WxDestination
    /** 界面与显示（WxPage.DISPLAY_SETTINGS）。 */
    data object DisplaySettings : WxDestination
    /** 朋友权限（WxPage.FRIEND_PERMISSIONS）。 */
    data object FriendPermissions : WxDestination
    /** 存储空间（WxPage.STORAGE）。 */
    data object Storage : WxDestination
    /** 更多设置（WxPage.MORE_SETTINGS）。 */
    data object MoreSettings : WxDestination
    /** 其他功能（WxPage.SETTINGS_OTHER）。 */
    data object SettingsOther : WxDestination
    /** 音视频通话设置（WxPage.AV_CALL_SETTINGS）。 */
    data object AvCallSettings : WxDestination
    /** 聊天记录管理（WxPage.CHAT_HISTORY）。 */
    data object ChatHistory : WxDestination
    /** 支付消息（WxPage.PAY_CHAT）。 */
    data object PayChat : WxDestination
}

/** 适配到既有 WxPage 枚举 + 单 arg（仅 PROFILE/CHAT 需要 id，且各自只有一种 id 类型）。 */
fun WxDestination.toPageAndArg(): Pair<WxPage, String?> = when (this) {
    WxDestination.ContactsHome -> WxPage.CONTACTS to null
    WxDestination.NewFriends -> WxPage.NEWFRIENDS to null
    WxDestination.OnlyChat -> WxPage.ONLY_CHAT to null
    WxDestination.GroupChats -> WxPage.GROUP_CHAT to null
    WxDestination.ContactsTags -> WxPage.CONTACTS_TAGS to null
    WxDestination.OfficialAccounts -> WxPage.OFFICIAL to null
    WxDestination.ServiceAccounts -> WxPage.SERVICE_ACCOUNT to null
    WxDestination.EnterpriseContacts -> WxPage.ENTERPRISE_CONTACTS to null
    is WxDestination.FriendProfile -> WxPage.PROFILE to contactId.value
    is WxDestination.OpenChat -> WxPage.CHAT to conversationId.value

    /* ---- 发现线：无参目的地 → 对应 WxPage 枚举 ---- */
    WxDestination.DiscoverMain -> WxPage.DISCOVER to null
    WxDestination.DiscoverMoments -> WxPage.MOMENTS_HOME to null
    WxDestination.DiscoverChannels -> WxPage.CHANNELS to null
    WxDestination.DiscoverLive -> WxPage.LIVE to null
    WxDestination.DiscoverScan -> WxPage.SCAN to null
    WxDestination.DiscoverListen -> WxPage.LISTEN to null
    WxDestination.DiscoverLook -> WxPage.LOOK to null
    WxDestination.DiscoverSearchHub -> WxPage.SEARCH_HUB to null
    WxDestination.DiscoverNearby -> WxPage.NEARBY to null
    WxDestination.DiscoverGame -> WxPage.GAME to null
    WxDestination.DiscoverMini -> WxPage.MINI to null

    /* ---- Phase 1：feature 线目的地 → 新 WxPage 枚举；结构化参数由 WxNav 保留 destination ---- */
    is WxDestination.Call -> WxPage.CALL_V2 to conversationId.value
    WxDestination.MediaPicker -> WxPage.MEDIA_PICKER to null
    is WxDestination.FavoritesSend -> WxPage.FAVORITES_SEND to conversationId?.value

    /* ---- 我线：无参目的地 → 对应 WxPage 枚举（朋友圈/表情/设置/资料/二维码复用既有路由） ---- */
    WxDestination.MeHome -> WxPage.ME to null
    WxDestination.MeServices -> WxPage.ME_SERVICES to null
    WxDestination.MeFavorites -> WxPage.ME_FAVORITES to null
    WxDestination.MeMoments -> WxPage.MOMENTS_HOME to null
    WxDestination.MeWorks -> WxPage.ME_WORKS to null
    WxDestination.MeShopCards -> WxPage.ME_SHOP_CARDS to null
    WxDestination.MeStickers -> WxPage.STICKERS to null
    WxDestination.MeSettings -> WxPage.SETTINGS to null
    WxDestination.MeProfileEdit -> WxPage.PROFILE_EDIT to null
    WxDestination.MeMyCode -> WxPage.MYCODE to null

    /* ---- C-1 补全：旧栈 push 路由 → 同一 WxPage + 同一 arg，语义与返回栈不变 ---- */
    WxDestination.ChatsHome -> WxPage.CHATS to null
    WxDestination.Favorites -> WxPage.FAVORITES to null
    is WxDestination.Transfer -> WxPage.TRANSFER to peerId
    is WxDestination.RedPacket -> WxPage.REDPACKET to if (openCovers) "covers" else conversationId
    WxDestination.GroupInfo -> WxPage.GROUP_INFO to null
    WxDestination.ChatSettings -> WxPage.CHAT_SETTINGS to null
    WxDestination.Search -> WxPage.SEARCH to null
    WxDestination.Pay -> WxPage.PAY to null
    WxDestination.Status -> WxPage.STATUS to null
    WxDestination.Wallet -> WxPage.WALLET to null
    WxDestination.StickerWork -> WxPage.STICKER_WORK to null
    WxDestination.ShopCards -> WxPage.SHOP_CARDS to null
    WxDestination.AccountSecurity -> WxPage.ACCOUNT_SECURITY to null
    WxDestination.PrivacyPermissions -> WxPage.PRIVACY_PERMISSIONS to null
    WxDestination.NotificationSettings -> WxPage.NOTIFICATION_SETTINGS to null
    WxDestination.DisplaySettings -> WxPage.DISPLAY_SETTINGS to null
    WxDestination.FriendPermissions -> WxPage.FRIEND_PERMISSIONS to null
    WxDestination.Storage -> WxPage.STORAGE to null
    WxDestination.MoreSettings -> WxPage.MORE_SETTINGS to null
    WxDestination.SettingsOther -> WxPage.SETTINGS_OTHER to null
    WxDestination.AvCallSettings -> WxPage.AV_CALL_SETTINGS to null
    WxDestination.ChatHistory -> WxPage.CHAT_HISTORY to null
    WxDestination.PayChat -> WxPage.PAY_CHAT to null
}

/**
 * 底部 Tab 栏（WxTabBar 只发 CHATS / CONTACTS / DISCOVER / ME）→ 强类型目的地。
 * 仅用于把 Tab 选择适配到 [WxDestination] 单入口；非 Tab 页返回 null，由调用方忽略。
 * 注意：Tab 点击在既有交互里走 push（保留原行为），不在这里改成 switchTab。
 */
fun WxPage.toTabDestinationOrNull(): WxDestination? = when (this) {
    WxPage.CHATS -> WxDestination.ChatsHome
    WxPage.CONTACTS -> WxDestination.ContactsHome
    WxPage.DISCOVER -> WxDestination.DiscoverMain
    WxPage.ME -> WxDestination.MeHome
    else -> null
}
