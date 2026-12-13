package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxSheet

/**
 * 页面级真实度矩阵（任务要求重写旧合集 REAL/PARTIAL/DEMO 自述表；B-2 已把旧合集拆到
 * auth/settings/status/favorites/cards/stickers/profile 各域，本文件仅保留矩阵与状态 Sheet）。
 *
 * 分类口径（与 artifacts/agent-reports/android-report.md 一致）：
 * - REAL：主数据/写操作经 CoreRepository 的 45 个类型化 FFI 方法接通，且具备加载/空/错误三态，错误透出真实 code/message。
 * - PARTIAL：仅有局部真实接线（头部/部分字段/导航壳/少量动作），主域或多数入口仍 BLOCKED。
 * - BLOCKED：FFI 无方法 / 服务端无路由 / 无媒体平面，页面渲染 WxBlockedScreen 或保留交接入口，不渲染伪造条目。
 *
 * 每行 evidence 为当前工作树可抽查的 `文件:行号`（页面 Composable 声明行 + 关键接线行）。
 * 扫码/同步代理接管项在 detail 中以「交接」标注，本轮未改其实现，状态一律 BLOCKED，不记 REAL/PARTIAL。
 */
internal data class IntegrationRow(
    val title: String,
    val status: String, // REAL / PARTIAL / BLOCKED
    val evidence: String,
    val detail: String,
    val handoff: Boolean = false,
)

/** 扫码/同步代理交接项的固定原因（任务指定原文，禁止改写）。 */
internal const val HANDOFF_REASON =
    "由扫码/同步代理接管，缺 FFI scanText/scanImageBase64/scanConfirm/qrEncode 与真机相机验证"

internal val integrationMatrix: List<IntegrationRow> = listOf(
    // —— REAL（5）——
    IntegrationRow(
        "会话列表", "REAL",
        "ChatsPage.kt:69；conversations() ChatsPage.kt:84；三态 resolveChatsUiState ChatsPage.kt:191；核心未就绪 ChatsPage.kt:126；“+”锚定菜单 HomePlusMenu ChatsPage.kt:108",
        "会话列表/未读/连接态来自 CoreRepository.conversations()；加载/空/错误三态齐全，repo 为空显示核心未就绪而非演示列表。右上角“+”改为锚定深色菜单（HomePlusMenu 独立组件），移除底部四宫格 WxSheet；发起群聊无 group.* 能力时 toast 阻塞，不伪造群创建。",
    ),
    IntegrationRow(
        "聊天详情", "REAL",
        "聊天详情 chat/ChatPageScreen.kt（B-1 拆分：ChatPageScreen/ChatLogic/ChatBubbles/ChatOverlays/ChatDialogs/ChatBars/ChatActions）；markRead/history/sendText/sendImage/错误态见 chat/ChatActions.kt 与 ChatPageScreen.kt",
        "历史消息、已读、文本/图片发送、outbox 重试均走 FFI；历史加载失败显示真实错误与重试；无演示消息/伪造群系统流。",
    ),
    IntegrationRow(
        "通讯录", "REAL",
        "ui/v2/pages/contacts/ContactsHomeScreen.kt:129；contactFriends() CoreRepository.kt:350；图标重画 WxIcons.kt:187；路由 WxNav.kt:153",
        "主页改由 contacts/ContactsHomeScreen 独立实现：7 个功能入口图标按「纯色底板+白色实心剪影」重画（WxIcons.Contacts，平涂更方圆角更小），去掉 Anna Chen/周予然/唐一讲 等演示联系人；好友来自 CoreRepository.contactFriends()（friends() 投影），A-Z 分组/右侧索引/星标带均由真实数据计算（ContactsLogic.groupByInitial），Loading/Empty/Failed/Unavailable 四态齐全；底部 Tab 保留。",
    ),
    IntegrationRow(
        "好友资料", "REAL",
        "ui/v2/pages/contacts/FriendProfileScreen.kt:79；contactProfile() CoreRepository.kt:374；发消息 directConvId FriendProfileScreen.kt:122；路由 WxNav.kt:154",
        "按强类型 ContactId 拉真实 profile（FfiProfile 无 wxId 字段，故省略微信号不臆造）；星标由 contactFriends() 只读判定；「发消息」走 directConvId→CHAT 真实会话；朋友圈/音视频通话无通道时明确 toast 不可用；四态齐全。",
    ),
    IntegrationRow(
        "新的朋友", "REAL",
        "ui/v2/pages/contacts/NewFriendsScreen.kt:94；contactFriendRequests() CoreRepository.kt:357；近三天/三天前 ContactsLogic.kt:119；accept/decline NewFriendsScreen.kt:63；路由 WxNav.kt:155",
        "incoming/outgoing 申请合并为时间线（contactFriendRequests 用 profile 富化名称），本地搜索过滤，近三天/三天前灰带分组（groupRequestsByRecency），接受/拒绝走真实 FFI，已添加行 ↗ 进好友资料；空态诚实，不造假申请。",
    ),
    IntegrationRow(
        "仅聊天的朋友", "BLOCKED",
        "ui/v2/pages/contacts/OnlyChatScreen.kt:49；缺失说明 ContactsLogic.kt:35；路由 WxNav.kt:157",
        "FfiFriend 无 only_chat/朋友权限字段、friend.permission.* 写接口未接入；投影为空、计数真实为 0，底部「添加/移出」禁用，绝不按截图伪造「1个朋友」；说明文案按原图展示。",
    ),
    IntegrationRow(
        "群聊", "REAL",
        "ui/v2/pages/contacts/GroupChatsScreen.kt:61；contactGroupConversations() CoreRepository.kt:370；群判定 ContactsLogic.kt:91；路由 WxNav.kt:158",
        "从 conversations() 投影并按 kind 含 group 或 members>2 过滤真实群聊（filterGroupConversations 保序不重排），灰带「群聊」+48dp 头像+群名，底部真实「N个群聊」计数，点击经 OpenChat(ConversationId) 进真实会话。",
    ),
    IntegrationRow(
        "通讯录标签", "PARTIAL",
        "ui/v2/pages/contacts/ContactsTagsScreen.kt:64；contactFriends() CoreRepository.kt:350；标签汇总 ContactsLogic.kt:187；路由 WxNav.kt:159",
        "只读 friends().tags 投影：buildTagSummary 计算「未设置标签的朋友 (N)」与标签组（真实计数/姓名摘要）；新建/编辑无 tag.* 写 FFI，点击仅说明缺失层，不拿截图 q/36 当数据。",
    ),
    IntegrationRow(
        "服务号", "BLOCKED",
        "ui/v2/pages/contacts/ServiceAccountsScreen.kt:41；缺失说明 ContactsLogic.kt:40；路由 WxNav.kt:160",
        "与公众号共用 official 通道缺失事实：无 official/account.* 方法，空态诚实，不复制截图示例；字母分组+44dp 头像+索引组件 AccountsShared.kt 与纯逻辑已就绪。",
    ),
    IntegrationRow(
        "企业联系人", "BLOCKED",
        "ui/v2/pages/contacts/EnterpriseContactsScreen.kt:33；缺失说明 ContactsLogic.kt:45；路由 WxNav.kt:161",
        "FFI 无 enterprise/contact.* 方法、服务端无企业联系人路由；空态说明缺失层，不硬编码截图中的公司名与姓名。",
    ),

    // —— PARTIAL（4）——
    IntegrationRow(
        "发现（主页改版）", "PARTIAL",
        "ui/v2/pages/discover/DiscoverMainPage.kt:64；分组顺序 DiscoverLogic.kt:44；路由 WxNav.kt:173",
        "7 组顺序/文案/细线彩色图标由 DiscoverLogic.buildDiscoverGroups 唯一提供（朋友圈单独组→视频号/直播→扫一扫/听一听→看一看/搜一搜→附近的人→游戏→小程序）；" +
            "主页为真实导航骨架，二级页多为 BLOCKED/PARTIAL，故不记 REAL；直播右侧最近直播槽位无 live 通道时为诚实空槽，不渲染虚构主播。",
    ),
    IntegrationRow(
        "我", "PARTIAL",
        "ui/v2/pages/profile/MeHomeScreen.kt:91（主页）；MeHomeStateHolder MeHomeScreen.kt:41；" +
            "头部 MeProfileHeader MeWidgets.kt:108；meProfile() CoreRepository.kt:352；" +
            "8 个细线图标 WxIcons.kt:538-660（WxIcons.Me.*Line）；目的地 WxDestination.kt:87-105/140-149；" +
            "路由 WxNav.kt:205-209；旧 MePage.kt 保留未删，WxPage.ME 已改指 MeHomeScreen",
        "头部头像/昵称/真实 ID 经 meProfile() 投影（FfiProfile 无 wxId，不伪造微信号，ID 中段脱敏），" +
            "四态复用 contacts/ContactsStateBody（ContactsWidgets.kt:59）；7 入口按设计图 A 版顺序：" +
            "服务/收藏/作品/小店与卡包进本线显式 Unavailable 屏（MeServices/MeFavorites/MeWorks/MeShopCards，写明缺失层），" +
            "朋友圈/表情/设置经 WxDestination 复用 MOMENTS_HOME/STICKERS/SETTINGS 既有真实路由；" +
            "头部二维码走 MeMyCode→MYCODE 交接目标。旧 MePage.kt 不再被 WxNav 引用但文件保留。",
    ),
    IntegrationRow(
        "设置", "PARTIAL",
        "settings/SettingsPageScreen.kt（连接态/发件箱/补发/登出编排）；settings/SettingsPageLogic.kt（副文案派生）；状态 Sheet IntegrationMatrix.kt",
        "登出、服务器地址只读、连接态、发件箱状态与手动补发为真实动作；其余二级设置页均 BLOCKED。",
    ),
    IntegrationRow(
        "个人资料编辑", "PARTIAL",
        "ProfileEditPage.kt:50；me() ProfileEditPage.kt:68；updateProfile ProfileEditPage.kt:87；二维码行 ProfileEditPage.kt:180",
        "名字/签名经 updateProfile 真实保存并显示错误；头像上传、性别/地区/手机号、铃声、地址无通道，诚实标注未接入。" +
            "“我的二维码”行按交接保留未改，其入口状态见下方【交接】行。",
    ),

    // —— BLOCKED：扫码/同步代理交接项（登录/二维码等仍为交接；扫一扫已由发现线 discover/ 承接）——
    IntegrationRow(
        "登录（扫码登录二维码与扫码登录流程）", "BLOCKED",
        "auth/LoginPageScreen.kt（登录编排）；auth/LoginPageWidgets.kt（二维码表单/WxQrPlaceholder）；auth/LoginPageLogic.kt（wxQrMatrix/qrStatusText/PKCE）",
        "【交接】" + HANDOFF_REASON + "。本轮保持 WxQrPlaceholder 生成与扫码登录流程原样，未改登录流程；" +
            "短信/账号密码链路虽已接 AuthRepository 三层（sendSmsChallenge/verifySms/login，见 auth/LoginPageScreen.kt），" +
            "但本页含交接的扫码登录流程，按交接口径整页标 BLOCKED，不记 REAL/PARTIAL。",
        handoff = true,
    ),
    IntegrationRow(
        "扫一扫", "PARTIAL",
        "ui/v2/pages/discover/DiscoverScanPage.kt:63；平台实现 platform/AndroidDiscoverPlatform.kt:31；路由 WxNav.kt:178",
        "真实 CAMERA 运行时权限 + Camera2 预览/手电/前后摄切换 + Photo Picker 相册（D10 走 platform.api，ActivityResult 集中在平台文件）；" +
            "AI 识别/翻译/记住此刻/记住朋友无服务接口，胶囊明确禁用并提示，不做假识别；无模拟器/真机，相机预览运行时行为待设备验收。",
    ),
    IntegrationRow(
        "我的二维码（名片码）", "BLOCKED",
        "profile/MyCodePageScreen.kt（me() 经 MeRepository）；profile/MyCodePageWidgets.kt（二维码灰块）",
        "【交接】" + HANDOFF_REASON + "；本轮仅把昵称/ID 从已删除演示对象改为真实 me()，二维码灰块与“保存图片”入口保持原样。",
        handoff = true,
    ),
    IntegrationRow(
        "【交接】我页·右上角“我的二维码”入口", "BLOCKED",
        "MePage.kt:183",
        "【交接】" + HANDOFF_REASON + "；入口与点击 toast 保持 HEAD 原样，未删除、未改实现。",
        handoff = true,
    ),
    IntegrationRow(
        "【交接】个人资料编辑·“我的二维码”入口", "BLOCKED",
        "ProfileEditPage.kt:180",
        "【交接】" + HANDOFF_REASON + "；入口与点击 toast 保持原样，未删除、未改实现。",
        handoff = true,
    ),
    IntegrationRow(
        "【交接】群聊信息·群二维码入口", "BLOCKED",
        "GroupInfoPage.kt:12；blockedRows 群二维码 GroupInfoPage.kt:19",
        "【交接】" + HANDOFF_REASON + "；群二维码入口在重写中保留为只读 blockedRows 一行，未删除、未改实现。",
        handoff = true,
    ),

    // —— BLOCKED：其余无真实通道的页面（28）——
    IntegrationRow(
        "朋友圈", "BLOCKED",
        "ui/v2/pages/discover/DiscoverMomentsPage.kt:73；折叠纯逻辑 DiscoverLogic.kt:120；路由 WxNav.kt:201",
        "全幅封面/返回/相机/右下头像昵称槽位 + 白底信息流卡片（头像/蓝昵称/正文/九宫格/时间/两点）+「余下 N 条」折叠骨架已就绪；" +
            "FFI 无 moment.*、服务端无路由、无媒体平面，默认 Unavailable 空态，不塞莲花封面/脐橙广告/008。",
    ),
    IntegrationRow(
        "视频号", "BLOCKED",
        "ui/v2/pages/discover/DiscoverChannelsPage.kt:59；路由 WxNav.kt:175",
        "沉浸黑底 + 关注/朋友/推荐下划线 tab + 顶部小窗/搜索/个人页 + 底部账号与点赞/转发/收藏/评论图标骨架；" +
            "FFI 无 video.feed/channels.*、无播放管线，中央 Unavailable，不造假视频与 3.9万 等计数。",
    ),
    IntegrationRow(
        "直播", "BLOCKED",
        "ui/v2/pages/discover/DiscoverLivePage.kt:57；分类常量 DiscoverLogic.kt:236；路由 WxNav.kt:180",
        "黑底 + 推荐/购物/助眠/看剧/颜值/资讯/同城横向分类（本地可切换）+ 双列直播卡结构预留；" +
            "FFI 无 live/rtc.*、无拉流媒体平面，列表 Unavailable，不复制韦东奕/雷老等主播与观看数。",
    ),
    IntegrationRow(
        "听一听", "BLOCKED",
        "ui/v2/pages/discover/DiscoverListenPage.kt:56；路由 WxNav.kt:181",
        "灰圆角搜索 + 推荐歌曲双卡/推荐音乐人横滑+换一批/推荐专辑骨架 + 底部迷你播放器「暂无歌曲」；" +
            "FFI 无 music/audio.*、无播放器，Unavailable，不用 Adele/周兰等虚构歌曲与音乐人。",
    ),
    IntegrationRow(
        "看一看", "BLOCKED",
        "ui/v2/pages/discover/DiscoverLookPage.kt:57；路由 WxNav.kt:182",
        "头条占位 + 灰带「推荐」+「问一问」入口 + 文章卡（标题/回答赞/三图/关闭 x）骨架；" +
            "FFI 无 article/feed.*，Unavailable，不造假头条与回答/点赞数。",
    ),
    IntegrationRow(
        "搜一搜", "BLOCKED",
        "ui/v2/pages/discover/DiscoverSearchHubPage.kt:56；路由 WxNav.kt:183",
        "居中红色标识 + 白色搜索框/相机 + 绿色问一问 + 热问卡 + 底部「前往问一问」骨架；" +
            "FFI 无 search/hot.*，热问区 Unavailable，不伪造 707 讨论/1.3万赞。",
    ),
    IntegrationRow(
        "附近的人", "PARTIAL",
        "ui/v2/pages/discover/DiscoverNearbyPage.kt:58；定位平台 platform/AndroidDiscoverPlatform.kt:113；路由 WxNav.kt:184",
        "真实 ACCESS_FINE/COARSE_LOCATION 权限 + LocationManager 开关检测（D10）；拒绝/关闭时展示目标稿原句" +
            "「无法获取你的位置信息。请尝试返回后重新进入本功能。」；已授权但无 discovery.location/POI/nearby.* 通道时落 Unavailable，绝不伪造附近用户。",
    ),
    IntegrationRow(
        "游戏", "BLOCKED",
        "ui/v2/pages/discover/DiscoverGamePage.kt:61；路由 WxNav.kt:185",
        "朋友/圈子/找游戏 tab + 横滑圈子（更多圈子入口+占位）+ 信息流卡结构 + 底部更多游戏入口；" +
            "FFI 无 game/center.*，Unavailable，不复制任何游戏圈子/玩家昵称/动态。",
    ),
    IntegrationRow(
        "公众号", "BLOCKED", "ui/v2/pages/contacts/OfficialAccountsScreen.kt:41；OFFICIAL_UNAVAILABLE_REASON ContactsLogic.kt:40；路由 WxNav.kt:156",
        "FFI 无 official/article.*；服务端无公众号/文章路由；无图文媒体平面。已由 contacts/OfficialAccountsScreen 独立页承接（原 PagesB.OfficialPage 不再路由），空态诚实、不复制 AbroadRadio/DeepSeek；字母分组+44dp 头像+索引组件 AccountsShared.kt 与纯逻辑已就绪。",
    ),
    IntegrationRow(
        "小程序", "BLOCKED",
        "ui/v2/pages/discover/DiscoverMiniPage.kt:56；路由 WxNav.kt:176",
        "搜索「搜索小程序」+ 最近使用/我的常用 4 空槽 + 我的小程序 + 发现小程序灰带 + 政务民生/交通出行分类壳；" +
            "FFI 无 miniapp.*、无运行时/目录，Unavailable，不硬编码拼多多/政务平台等名称与图标。",
    ),
    IntegrationRow(
        "搜索", "PARTIAL", "PagesC.kt:61 委托；ui/v2/pages/search/SearchPageV2.kt",
        "搜索页壳已接：最近搜索 SharedPreferences 持久化（去重/展开/清空）；聊天记录走 CoreRepository.searchMessages，会话/联系人本地过滤；Loading/Empty/Failed/Unavailable 四态；公众号/文章与语音/AI 未接入并诚实提示，不造假结果。",
    ),
    IntegrationRow(
        "文章阅读", "BLOCKED", "PagesC.kt:179",
        "FFI 无 article.*；服务端无文章路由；无图文媒体平面。",
    ),
    IntegrationRow(
        "位置共享", "BLOCKED", "PagesC.kt:194",
        "FFI 无 discovery.location.*；服务端无位置/地图路由；无定位与实时位置平面。",
    ),
    IntegrationRow(
        "我的状态", "BLOCKED", "status/StatusPageScreen.kt",
        "FFI 无 status.*；服务端无状态路由；无图片/视频媒体平面。",
    ),
    IntegrationRow(
        "收藏", "BLOCKED", "favorites/FavoritesPageScreen.kt；我页入口 ui/v2/pages/profile/MeFavoritesScreen.kt:28（Unavailable）",
        "FFI 无 favorite.* 列表读取（仅有 favoriteMessage 写快照）；服务端无收藏路由；无收藏媒体平面。" +
            "我页「收藏」行进入 MeFavoritesScreen 显式 Unavailable 空态并写明缺失层，不复制设计图示例条目。",
    ),
    IntegrationRow(
        "卡包", "BLOCKED", "cards/CardsPageScreen.kt；我页入口 ui/v2/pages/profile/MeShopCardsScreen.kt:28（Unavailable）",
        "FFI 无 card.*；服务端无卡券/核销路由；无卡券媒体平面。我页「小店与卡包」行进入 MeShopCardsScreen 显式 Unavailable；" +
            "walletBalance 仅为钱包余额，不等同卡包/小店。",
    ),
    IntegrationRow(
        "表情", "PARTIAL", "stickers/StickersPageScreen.kt；面板 ui/v2/components/BuiltInEmojiPanel.kt；我页入口 WxDestination.MeStickers→WxPage.STICKERS（WxDestination.kt:146）",
        "本地内置 86 个表情已进 APK；聊天面板含全部/最近/节庆三栏，最近使用 SharedPreferences 持久化（≤24、去重、最近优先，EmojiRecentRepositoryTest 5 例 OK）；" +
            "草稿 tokens 经 EmojiTokenLogic.composePayload 合并为单条 text，EmojiTokenLogicTest 9 例断言 3 表情=1 次发送调用且解析出 3 个 emoji 段；" +
            "气泡经 InlineEmojiText 内联渲染，历史消息 token 原样落库（server/src/history/model.rs:167-171，server/src 无 emoji 转换）；" +
            "桌面端 apps/desktop-web EmojiText 以同源 webp 内联（emoji-token.test.tsx 8 例 OK）；会话列表/引用/搜索/通知/分享预览统一 sanitizeTokens 降级。" +
            "sticker.* 商店/下载/添加仍缺服务端资源平面；我页「表情」行复用既有 STICKERS 路由（MeStickers 目的地），不另起一套。",
    ),
    IntegrationRow(
        "服务（钱包）", "BLOCKED", "PagesE.kt:14",
        "FFI 无 commerce/wallet.*；服务端无支付/资金路由；无支付清算平面。不渲染伪造余额与服务网格。",
    ),
    IntegrationRow(
        "收付款", "BLOCKED", "PagesE.kt:31",
        "FFI 无 pay.*；服务端无支付路由；无相机扫码与支付清算平面。",
    ),
    IntegrationRow(
        "转账", "BLOCKED", "PagesE.kt:47",
        "FFI 无 transfer.*；服务端无资金转账路由；无支付清算平面。",
    ),
    IntegrationRow(
        "红包", "BLOCKED", "PagesE.kt:62",
        "FFI 无 redpacket.*；服务端无红包路由；无资金与媒体平面。",
    ),
    IntegrationRow(
        "音视频通话", "BLOCKED", "PagesE.kt:77",
        "FFI 无 call/rtc.*；服务端无通话信令路由；无 WebRTC/音视频媒体平面。",
    ),
    IntegrationRow(
        "朋友圈主页", "BLOCKED",
        "ui/v2/pages/discover/DiscoverMomentsPage.kt:73；路由 WxNav.kt:201",
        "MOMENTS_HOME 已改由 discover/DiscoverMomentsPage 承接（原 PagesF.MomentsHomePage 不再路由）；" +
            "同朋友圈：FFI 无 moment.*、服务端无路由、无媒体平面，默认 Unavailable 空态。",
    ),
    IntegrationRow(
        "小店与卡包", "BLOCKED", "PagesF.kt:29",
        "FFI 无 shop/card.*；服务端无电商/卡券路由；无商品/支付媒体平面。",
    ),
    IntegrationRow(
        "贴图作品", "BLOCKED", "PagesF.kt:44",
        "FFI 无 sticker.*；服务端无表情资源路由；无图片创作与资源平面。",
    ),
    IntegrationRow(
        "我页·服务入口", "BLOCKED",
        "ui/v2/pages/profile/MeServicesScreen.kt:29；缺失文案 MeLogic.kt:60",
        "服务聚合九宫格无 CoreRepository.services()/serviceGrid() 投影；本线不跨引旧钱包页、不渲染设计图示例网格；" +
            "walletBalance/walletStatement 资金通道虽在 data 层存在，但服务聚合项与路由未在本线接通。",
    ),
    IntegrationRow(
        "我页·作品入口", "BLOCKED",
        "ui/v2/pages/profile/MeWorksScreen.kt:28；缺失文案 MeLogic.kt:70",
        "FFI 无 works/creation/sticker.* 作品列表与发布投影，服务端无作品路由与媒体平面；不伪造作品封面/数量。",
    ),
    IntegrationRow(
        "群聊信息", "BLOCKED", "GroupInfoPage.kt:12",
        "FFI 无 group.*（成员/名称/公告/设置均未导出）；服务端无群路由。群二维码入口见上方【交接】行。",
    ),
    IntegrationRow(
        "聊天设置", "BLOCKED", "ChatSettingsPage.kt:12",
        "FFI 无 settings.* 持久化；服务端无 settings 路由；开关不伪造生效。",
    ),
    IntegrationRow(
        "存储空间", "BLOCKED", "StoragePage.kt:12",
        "FFI 无 storage.*；CoreRepository 无本地缓存清理入口；不显示伪造占用数字。",
    ),
    IntegrationRow(
        "支付消息", "BLOCKED", "PaymentChatPage.kt:12",
        "FFI 无 commerce/pay.*；服务端无支付路由；不渲染伪造账单通知。",
    ),
    IntegrationRow(
        "账号安全", "BLOCKED", "AccountSecurityPage.kt:12",
        "FFI 无 account.security.*（改密/设备/应急联系人/保护）；服务端无路由。",
    ),
    IntegrationRow(
        "音视频通话设置", "BLOCKED", "AvCallSettingsPage.kt:11",
        "无 call/rtc FFI、无媒体平面、无 settings 持久化。",
    ),
    IntegrationRow(
        "聊天记录管理", "BLOCKED", "ChatHistoryPage.kt:12",
        "FFI 无 history.manage.*；服务端无路由；CoreRepository 无本地消息库清理方法。",
    ),
    IntegrationRow(
        "界面与显示", "BLOCKED", "DisplaySettingsPage.kt:11",
        "FFI 无 settings.* 持久化（深色/字号/语言）；服务端无路由。",
    ),
    IntegrationRow(
        "朋友权限", "BLOCKED", "FriendPermissionsPage.kt:12",
        "FFI 无 friend.permission.*；服务端无权限字段；好友申请仅 create/accept/decline。",
    ),
    IntegrationRow(
        "更多设置", "BLOCKED", "MoreSettingsPage.kt:11",
        "FFI 无 settings.* 持久化；服务端无路由。",
    ),
    IntegrationRow(
        "通知设置", "BLOCKED", "NotificationSettingsPage.kt:12",
        "FFI 无 settings.notification.*；registerPushToken 仅注册 token，不提供通知偏好读写。",
    ),
    IntegrationRow(
        "个人信息与权限", "BLOCKED", "PrivacyPermissionsPage.kt:11",
        "FFI 无 privacy.*；服务端无隐私路由。",
    ),
    IntegrationRow(
        "其他功能", "BLOCKED", "SettingsOtherPage.kt:11",
        "FFI 无 discover/assist.*；服务端无对应路由。",
    ),
)

@Composable
fun IntegrationStatusSheet(onDismiss: () -> Unit) {
    val realCount = integrationMatrix.count { it.status == "REAL" }
    val partialCount = integrationMatrix.count { it.status == "PARTIAL" }
    val blockedCount = integrationMatrix.count { it.status == "BLOCKED" }

    WxSheet(visible = true, onDismiss = onDismiss) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 8.dp, top = 14.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("版本与接入状态", style = WxType.navTitle, modifier = Modifier.weight(1f))
            WxButtons.WxNavIconButton(
                onClick = onDismiss,
                icon = WxIcons.Nav.Close,
                iconSize = 18.dp,
                hotZone = 32.dp,
                contentDescription = "关闭",
            )
        }
        Text(
            "REAL $realCount · PARTIAL $partialCount · BLOCKED $blockedCount（共 ${integrationMatrix.size} 条；" +
                "44 个路由页面 + 3 个二维码交接入口子项）。证据为当前工作树 file:line，可抽查；" +
                "BLOCKED 均写明缺失层，不渲染伪造条目；发现线改版新增 LIVE/LISTEN/LOOK/SEARCH_HUB/NEARBY/GAME 路由。",
            fontSize = 11.sp,
            color = WxColor.ink3,
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StatusBadge("REAL $realCount", WxColor.green)
            StatusBadge("PARTIAL $partialCount", WxColor.orange)
            StatusBadge("BLOCKED $blockedCount", WxColor.ink3)
        }
        LazyColumn(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 520.dp),
        ) {
            items(integrationMatrix, key = { it.title }) { row ->
                IntegrationStatusRow(row)
            }
        }
    }
}

@Composable
private fun StatusBadge(text: String, color: androidx.compose.ui.graphics.Color) {
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(4.dp))
            .background(color.copy(alpha = 0.12f))
            .padding(horizontal = 8.dp, vertical = 3.dp),
    ) {
        Text(text = text, fontSize = 11.sp, color = color, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun IntegrationStatusRow(row: IntegrationRow) {
    val color = when (row.status) {
        "REAL" -> WxColor.green
        "PARTIAL" -> WxColor.orange
        else -> WxColor.ink3
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = row.title + if (row.handoff) "（交接）" else "",
                fontSize = 15.sp,
                color = WxColor.ink,
                maxLines = 1,
            )
            Text(
                text = row.evidence,
                fontSize = 10.sp,
                color = WxColor.link,
                maxLines = 2,
                modifier = Modifier.padding(top = 2.dp),
            )
            Text(
                text = row.detail,
                fontSize = 11.sp,
                color = WxColor.ink3,
                maxLines = 5,
                modifier = Modifier.padding(top = 2.dp),
            )
        }
        Spacer(Modifier.width(10.dp))
        StatusBadge(text = row.status, color = color)
    }
}
