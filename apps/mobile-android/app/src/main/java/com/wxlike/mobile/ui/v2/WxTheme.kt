package com.wxlike.mobile.ui.v2

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * WxLike 手机端 UI v3 设计令牌（冻结基线，见 docs/ui-v3-spec.md 第 1/2/3 节）。
 *
 * 所有页面只允许引用这里的颜色 / 字号 / 尺寸，禁止在页面里写裸色值、禁止自造间距。
 * 末尾「兼容旧页面」分组保留了 v2 遗留令牌名，供尚未迁移的 27 个页面编译使用；
 * v3 基础层组件不再使用旧渐变与旧色值。
 */
object WxColor {
    /* ---------------- v3 颜色令牌（规范第 1 节，全部实测） ---------------- */

    /** 页面底色：顶栏、Tab 栏、分组间隙、二级页底 */
    val page = Color(0xFFEDEDED)
    /** 列表卡、搜索框、整页白底 */
    val card = Color(0xFFFFFFFF)
    /** 设置页分组卡（#FCFCFC） */
    val cardAlt = Color(0xFFFCFCFC)
    /** 行分割线（1px，可带 inset） */
    val hair = Color(0xFFF0F0F0)
    /** 分组之间的视觉缝隙 / Tab 顶线 */
    val gap = Color(0xFFECECEC)
    /** 一切灰块占位：头像、图片、商品图、封面缩略图 */
    val placeholder = Color(0xFFCED4DA)
    /** 搜索框/输入框浅底（08 搜索框实测 #F2F2F2） */
    val field = Color(0xFFF2F2F2)
    /** 主文字、图标线 */
    val ink = Color(0xFF191919)
    /** 次级文字（消息预览） */
    val ink2 = Color(0xFF7D7D7D)
    /** 时间、说明文字、弱提示 */
    val ink3 = Color(0xFFB2B2B2)
    /** chevron、禁用 */
    val ink4 = Color(0xFFC9C9C9)
    /** 分组标题（页面级 band 与卡内标题） */
    val section = Color(0xFF4F4F4F)
    /** 主按钮、Tab 选中、开关、添加按钮 */
    val green = Color(0xFF5BBE6C)
    /** 服务页顶部绿卡（与主绿区分，勿混用） */
    val greenCard = Color(0xFF56AC6F)
    /** 订阅号 / 服务通知图标底 */
    val blue = Color(0xFF3C76E6)
    /** 02「服务通知」方块底（稿面实测 #53B0FE） */
    val blueNotify = Color(0xFF53B0FE)
    /** 05 服务网格品牌色（稿面实测）：信用卡绿 / 理财通蓝 / 出行深蓝 / 火车浅绿 */
    val brandGreen = Color(0xFF3FA866)
    val brandBlue = Color(0xFF3FA9F5)
    val brandBlueDeep = Color(0xFF3B86E1)
    val brandGreenLight = Color(0xFF4FC150)
    /** 08 商品卡「平台保障」盾牌金（稿面实测 #C9A24B） */
    val gold = Color(0xFFC9A24B)
    /** 04「设置」图标蓝灰（稿面实测 #6383A7） */
    val blueGray = Color(0xFF6383A7)
    /** 07 两个动作方块的图标与文字蓝灰（稿面 #6B7AA8） */
    val tileInk = Color(0xFF6B7AA8)
    /** 05 保险服务橙（稿面 #E3A337）、积分充值蓝（#4BA6F7）、公益红（#EC554E） */
    val brandOrange = Color(0xFFE3A337)
    val brandBlueSoft = Color(0xFF4BA6F7)
    val brandRed = Color(0xFFEC554E)
    /** 新的朋友等图标底 */
    val orange = Color(0xFFEDA14D)
    /** 03/04 表情图标黄（实测 #F2C230） */
    val yellowEmoji = Color(0xFFF2C230)
    /** 03 推荐图标黄（实测 #E8B53C） */
    val yellowRec = Color(0xFFE8B53C)
    /** 03 小程序图标紫（实测 #7A5AF0） */
    val purpleMini = Color(0xFF7A5AF0)
    /** 未读角标、红点 */
    val red = Color(0xFFFA5151)
    /** 平台提示条底 */
    val warmBg = Color(0xFFFCF1ED)
    /** 平台提示条文字 / 图标 */
    val warmFg = Color(0xFFE8542F)
    /** Tab 栏背景（规范第 4.13 节 #FBFBFB） */
    /** 状态胶囊 1px 描边（04 实测 #DCDCDC） */
    val pillBorder = Color(0xFFDCDCDC)
    val tabBg = Color(0xFFF6F6F6)
    /** Tab 栏顶部 1px 分割线（03/04 实测 #E8E8E8） */
    val tabHair = Color(0xFFE8E8E8)
    /** 点击态覆盖色（规范第 9 节） */
    val pressed = Color(0xFFE9E9E9)

    /* ---------------- v4 二级页令牌（ui-v4-spec.md 第 1 节，400×890dp 画布） ---------------- */

    /** v4 二级页页面底色（实测 #EEEEEE；与 v3 [page] #EDEDED 不同，勿混用） */
    val pageBg = Color(0xFFEEEEEE)
    /** v4 通栏白卡内分割线（1px，左缩进 16dp，右到边） */
    val divider = Color(0xFFE7E7E7)
    /** 开关关态轨道 / 输入栏顶 hairline（#E5E5E5） */
    val switchOff = Color(0xFFE5E5E5)
    /** 开关开态 / 主按钮绿（#07C160；与兼容区 [tileGreen] 同值，语义名独立） */
    val switchOn = Color(0xFF07C160)
    /** 行右 chevron（#B2B2B2；与 [ink3] 同值，语义名独立） */
    val chevron = Color(0xFFB2B2B2)
    /** 行右侧值 / 页脚说明文字（#999999） */
    val value = Color(0xFF999999)
    /** 聊天输入栏 / 附件面板底色（#F8F8F8） */
    val chatBar = Color(0xFFF8F8F8)
    /** 附件宫格标签文字（#666666） */
    val attachLabel = Color(0xFF666666)
    /** 成员「+」虚线格描边（#C8C8C8） */
    val memberDash = Color(0xFFC8C8C8)

    /** 导航栏未读胶囊底色（v4 实测 17/04 稿面 #D5D5D5）。 */
    val pillBg = Color(0xFFD5D5D5)

    /* ---------------- 兼容旧页面（未迁移的 27 页仍在引用，勿删） ---------------- */

    /** 更浅的底：分组标题条、置顶分组 */
    val pageTint = Color(0xFFF7F7F7)
    val hairStrong = Color(0xFFE2E2E2)
    val greenDeep = Color(0xFF06AD56)
    val greenSoft = Color(0xFFE8F8EE)
    /** 自己发出的聊天气泡 */
    val bubble = Color(0xFF95EC69)
    /** 链接蓝（中性色，仅用于文字链接） */
    val link = Color(0xFF576B95)
    val white = Color(0xFFFFFFFF)
    val mask = Color(0x4D000000)

    /** 功能入口九宫格色（彩色描边块，旧页面使用） */
    val tileGreen = Color(0xFF07C160)
    val tileBlue = Color(0xFF3E7BFA)
    val tileOrange = Color(0xFFFA9D3B)
    val tileRed = Color(0xFFFA5151)
    val tilePurple = Color(0xFF8A6ED6)
    val tileTeal = Color(0xFF12B5B0)
    val tileGray = Color(0xFF8A8A8A)

    /**
     * 旧头像占位渐变（按名字 hash 取一组，全离线）。
     * @deprecated v3 头像统一为 [placeholder] 纯灰块，不再使用渐变；字段仅为旧页面编译保留。
     */
    @Deprecated("v3 头像使用 WxColor.placeholder 灰块，不再使用渐变")
    val avatarGradients: List<Pair<Color, Color>> = listOf(
        Color(0xFFA9CBB8) to Color(0xFF6FA287),
        Color(0xFFE5C9A8) to Color(0xFFC08A5A),
        Color(0xFFB9C7E8) to Color(0xFF7C93C9),
        Color(0xFFE3B7C2) to Color(0xFFC07A8C),
        Color(0xFFB8DCCF) to Color(0xFF6FB598),
        Color(0xFFD9C9EE) to Color(0xFF9A82C9),
    )

    /**
     * 旧图片占位渐变（动态 / 短视频 / 文章封面，全离线）。
     * @deprecated v3 图片统一为 [placeholder] 纯灰块，不再使用渐变；字段仅为旧页面编译保留。
     */
    @Deprecated("v3 图片使用 WxColor.placeholder 灰块，不再使用渐变")
    val photoGradients: List<Pair<Color, Color>> = listOf(
        Color(0xFFBFD7C9) to Color(0xFF7BA793),
        Color(0xFFD8C7B4) to Color(0xFFA98363),
        Color(0xFFC6D2E6) to Color(0xFF8A9CBF),
        Color(0xFFE2C6CC) to Color(0xFFB48690),
        Color(0xFFCBD9C0) to Color(0xFF8FA57D),
        Color(0xFFD5CBE6) to Color(0xFF9E8FBE),
        Color(0xFFC9DDE3) to Color(0xFF88A9B3),
    )
}

/** 字号阶梯（规范第 2 节，实测换算）。 */
object WxType {
    /* ---------------- v3 字号令牌 ---------------- */

    /** 22sp SemiBold：「用户昵称」「今天」「2024年」等大标题 */
    val bigTitle = TextStyle(fontSize = 22.sp, fontWeight = FontWeight.SemiBold, color = WxColor.ink)
    /** 17sp SemiBold：顶栏标题 */
    val navTitle = TextStyle(fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = WxColor.ink)
    /** 17sp SemiBold：01 会话名、02 星标联系人 */
    val chatName = TextStyle(fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = WxColor.ink)
    /** 17sp Normal：列表项标题 */
    val rowTitle = TextStyle(fontSize = 17.sp, fontWeight = FontWeight.Normal, color = WxColor.ink)
    /** 14sp Normal ink2：消息预览、副标题 */
    val rowSub = TextStyle(fontSize = 14.sp, fontWeight = FontWeight.Normal, color = WxColor.ink2)
    /** 12sp ink3：时间、说明文字 */
    val caption = TextStyle(fontSize = 12.sp, fontWeight = FontWeight.Normal, color = WxColor.ink3)
    /** 13sp section：分组标题（不再大写、不加字距） */
    val section = TextStyle(fontSize = 13.sp, fontWeight = FontWeight.Normal, color = WxColor.section)
    /** 10sp：底部 Tab 文案（选中绿、未选中 ink，由组件着色） */
    val tab = TextStyle(fontSize = 10.sp, fontWeight = FontWeight.Normal, color = WxColor.ink)
    /** 16sp Medium white：绿色主按钮 */
    val button = TextStyle(fontSize = 16.sp, fontWeight = FontWeight.Medium, color = WxColor.white)
    /** 13sp ink：「添加」胶囊按钮 */
    val smallButton = TextStyle(fontSize = 13.sp, fontWeight = FontWeight.Normal, color = WxColor.ink)
    /** 14sp ink3：「ID：wxlike_00000000」 */
    val idText = TextStyle(fontSize = 14.sp, fontWeight = FontWeight.Normal, color = WxColor.ink3)

    /* ---------------- 兼容旧页面（未迁移页面仍在引用，勿删） ---------------- */

    val navTitleSmall = TextStyle(fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = WxColor.ink)
    val navSub = TextStyle(fontSize = 9.sp, color = WxColor.ink3)
    val rowTitleSm = TextStyle(fontSize = 14.sp, color = WxColor.ink)
    val body = TextStyle(fontSize = 14.sp, color = WxColor.ink, lineHeight = 21.sp)
    val bodySm = TextStyle(fontSize = 13.sp, color = WxColor.ink2, lineHeight = 19.sp)
    val bigNumber = TextStyle(fontSize = 34.sp, fontWeight = FontWeight.Medium, color = WxColor.ink)
}

/** 尺寸令牌（规范第 3 节）。 */
object WxDimen {
    /* ---------------- v3 尺寸令牌 ---------------- */

    /** 顶栏内容高（不含状态栏） */
    val navHeight = 44.dp
    /** 标准列表行（02/03/04/11） */
    val cellHeight = 49.dp
    /** 01 会话行 */
    val chatCellHeight = 65.dp
    /** 页面级分组标题带 */
    val sectionBand = 31.dp
    /** Tab 内容高 + 系统手势区 */
    val tabBarHeight = 49.dp
    /** 左右安全边距 */
    val pagePad = 16.dp
    /** 白卡左右外边距 */
    val cardPad = 8.dp
    /** 白卡圆角 */
    val cardRadius = 8.dp
    /** 灰块头像 / 缩略图圆角 */
    val radiusSm = 6.dp
    /** 01/02/03 列表头像（实测 39dp） */
    val avatar = 40.dp
    /** 04 个人页头像（实测 57dp，勿用 68dp） */
    val avatarLg = 57.dp
    /** 03 发现页彩色线性图标（实测 18dp） */
    val icon = 18.dp
    /** 02 通讯录功能图标方块（实测 33dp / 8dp 圆角） */
    val iconSquare = 33.dp
    /** 04 状态胶囊高度（实测 21dp） */
    val pill = 21.dp
    /** 小图标：二维码/铃铛/相机等（实测 15~16dp） */
    val iconSm = 16.dp
    /** 右侧箭头 */
    val chevron = 16.dp
    /** 分割线厚度：1px */
    val hairline: Dp = Dp.Hairline

    /* ---------------- 兼容旧页面（未迁移页面仍在引用，勿删） ---------------- */

    val pagePadding = 16.dp
    val cellMinHeight = 49.dp
    val cellHPad = 16.dp
    val avatarSm = 32.dp
    val avatarMd = 40.dp
    val radius = 8.dp
    val radiusLg = 12.dp
    val radiusSheet = 20.dp
    /** 旧名别名，等价 [navHeight] */
    val topBarHeight = 44.dp
}

/** 品牌文案（统一出口，页面里不要硬编码品牌词）。 */
object WxBrand {
    const val appName = "WxLike"
    const val appNameCn = "WxLike"
    const val slogan = "连接每一次对话"
    const val loginSlogan = "不只是聊天，更是连接"
    const val accountLabel = "WxLike 号"
    const val payName = "WxLike 支付"
    const val version = "0.2.1-ui"
    const val tabChat = "WxLike"
    const val tabContacts = "通讯录"
    const val tabDiscover = "发现"
    const val tabMe = "我"
}

/** 页面注册表：30 个手机端页面（27 个现有路由 + 3 个 v3 新增路由）。 */
enum class WxPage(val title: String) {
    CHATS("WxLike"),
    CHAT("聊天"),
    CONTACTS("通讯录"),
    PROFILE("详细资料"),
    NEWFRIENDS("新的朋友"),
    OFFICIAL("公众号"),
    /* ---- 通讯录线二级页（contacts/ 独立文件，D7 一屏一文件） ---- */
    ONLY_CHAT("仅聊天的朋友"),
    GROUP_CHAT("群聊"),
    CONTACTS_TAGS("通讯录标签"),
    SERVICE_ACCOUNT("服务号"),
    ENTERPRISE_CONTACTS("企业联系人"),
    DISCOVER("发现"),
    MOMENTS("朋友圈"),
    CHANNELS("视频号"),
    MINI("小程序"),
    SEARCH("搜索"),
    SCAN("扫一扫"),
    /* ---- 发现线改版新增路由（ui/v2/pages/discover/ 独立文件，D7 一屏一文件 / D8 强类型目的地） ---- */
    LIVE("直播"),
    LISTEN("听一听"),
    LOOK("看一看"),
    SEARCH_HUB("搜一搜"),
    NEARBY("附近的人"),
    GAME("游戏"),
    READING("文章"),
    LOCATION("位置共享"),
    ME("我"),
    STATUS("我的状态"),
    MYCODE("我的二维码"),
    FAVORITES("收藏"),
    CARDS("卡包"),
    STICKERS("表情"),
    SETTINGS("设置"),
    LOGIN("登录"),
    WALLET("服务"),
    PAY("收付款"),
    TRANSFER("转账"),
    REDPACKET("红包"),
    CALL("视频通话"),
    /* ---- v3 新增路由（规范第 8 节） ---- */
    MOMENTS_HOME("动态主页"),
    SHOP_CARDS("小店与卡包"),
    STICKER_WORK("贴图作品页"),

    /* ---- v4 二级页新增路由（ui-v4-spec.md 第 2 节，400×890dp 画布） ---- */
    GROUP_INFO("聊天信息"),
    SETTINGS_OTHER("其他功能"),
    CHAT_HISTORY("聊天记录管理"),
    AV_CALL_SETTINGS("音视频通话"),
    CHAT_SETTINGS("聊天设置"),
    MORE_SETTINGS("更多"),
    STORAGE("存储空间"),
    FRIEND_PERMISSIONS("朋友权限"),
    DISPLAY_SETTINGS("界面与显示"),
    NOTIFICATION_SETTINGS("通知"),
    PRIVACY_PERMISSIONS("个人信息与权限"),
    ACCOUNT_SECURITY("账号安全"),
    PROFILE_EDIT("个人资料"),
    PAY_CHAT("支付消息"),
    /* 聊天详情内的组件态（非独立路由，仅作注册表/分发占位；01/02/04 复用 CHAT） */
    CHAT_EMPTY_STATE("聊天空态"),
    CHAT_ATTACHMENT_SHEET("聊天附件面板"),
    /* ---- Phase 1 单聊通话 / 媒体选择 / 发送收藏（feature/ 独立文件，D7/D8） ---- */
    CALL_V2("单聊通话"),
    MEDIA_PICKER("媒体选择"),
    FAVORITES_SEND("发送收藏"),
    /* ---- 我线改版新增路由（ui/v2/pages/profile/ 独立文件，D7 一屏一文件 / D8 强类型目的地） ---- */
    ME_SERVICES("服务"),
    ME_FAVORITES("收藏"),
    ME_WORKS("作品"),
    ME_SHOP_CARDS("小店与卡包"),
}
