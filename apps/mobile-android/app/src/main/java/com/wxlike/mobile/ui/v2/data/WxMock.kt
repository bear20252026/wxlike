package com.wxlike.mobile.ui.v2.data

/**
 * 纯前端 demo 数据：不联网、不读后端、不引用远程图片。
 * 所有头像/封面由 [com.wxlike.mobile.ui.v2.components.WxAvatar] / `WxPhoto` 用渐变+首字生成。
 * 新增字段只允许在这里加，页面不要自己造状态。
 */

data class WxPerson(
    val id: String,
    val name: String,
    val note: String = "",
    val region: String = "",
    val online: Boolean = false,
    val star: Boolean = false,
)

object WxMe {
    const val name = "WxLike 用户"
    const val account = "wxlike_demo_001"
    const val region = "中国 · 十堰"
    const val note = "把日常过成喜欢的样子。"
    const val phone = "138****8888"
}

val wxPeople: List<WxPerson> = listOf(
    WxPerson("anna", "Anna Chen", "品牌设计师", "上海", online = true, star = true),
    WxPerson("lin", "林小满", "一起去看展吧", "杭州", online = true, star = true),
    WxPerson("mama", "妈妈", "记得按时吃饭", "苏州", star = true),
    WxPerson("zhixia", "陈知夏", "独立摄影师", "成都", online = true),
    WxPerson("yuran", "周予然", "在路上的第 143 天", "大理"),
    WxPerson("jiang", "江屿", "产品 · 咖啡 · 电影", "北京", online = true),
    WxPerson("zhang", "张野", "摄影工作室主理人", "杭州"),
    WxPerson("ge", "葛一鸣", "户外爱好者", "厦门", online = true),
    WxPerson("lu", "陆青", "建筑设计师", "昆明"),
    WxPerson("hao", "郝然", "今天也要骑远一点", "南京", online = true),
    WxPerson("qi", "齐北", "制片人", "广州"),
    WxPerson("tang", "唐一诺", "插画师 · 接稿中", "杭州", online = true),
)

fun wxPerson(id: String?): WxPerson = wxPeople.firstOrNull { it.id == id } ?: wxPeople.first()

data class WxChat(
    val id: String,
    val name: String,
    val last: String,
    val time: String,
    val unread: Int = 0,
    val pinned: Boolean = false,
    val muted: Boolean = false,
    val draft: String? = null,
    val isGroup: Boolean = false,
    val members: Int = 0,
    val isOfficial: Boolean = false,
    val isFolder: Boolean = false,
)

val wxChats: List<WxChat> = listOf(
    WxChat("anna", "Anna Chen", "那版配色我再调一版发你", "10:24", unread = 2, pinned = true),
    WxChat("group_design", "WxLike 设计小组", "林小满：周五评审记得带 pad", "09:58", unread = 6, pinned = true, isGroup = true, members = 9, muted = true),
    WxChat("mama", "妈妈", "记得按时吃饭", "昨天"),
    WxChat("official", "WxLike 团队", "你关注的「版本日志」更新了", "昨天", isOfficial = true),
    WxChat("jiang", "江屿", "[语音] 12\"", "昨天", draft = "我刚看完那部片子"),
    WxChat("yuran", "周予然", "[图片]", "周一", muted = true),
    WxChat("file", "文件传输助手", "wxlike-ui-v2.zip", "周一"),
    WxChat("zhang", "张野", "下周外拍改到周四？", "周一"),
    WxChat("tang", "唐一诺", "表情包收下了哈哈", "周日", unread = 1),
    WxChat("folder", "折叠的群聊", "2 个群", "", isFolder = true),
)

data class WxMessage(
    val id: String,
    val text: String,
    val time: String,
    val fromMe: Boolean = false,
    val sender: String? = null,
    val kind: WxMsgKind = WxMsgKind.TEXT,
    val photoSeed: Int = 0,
    val voiceSeconds: Int = 0,
    val cardTitle: String? = null,
)

enum class WxMsgKind { TEXT, IMAGE, VOICE, SYSTEM, TRANSFER, REDPACKET, CARD, FILE, LINK }

val wxMessages: Map<String, List<WxMessage>> = mapOf(
    "anna" to listOf(
        WxMessage("m1", "昨天 20:14", time = "", kind = WxMsgKind.SYSTEM),
        WxMessage("m2", "在吗？新一版的组件规范我看完了", "20:15", sender = "Anna Chen"),
        WxMessage("m3", "在的，你说", "20:16", fromMe = true),
        WxMessage("m4", "列表密度和留白都更顺了，就是绿色在深色底上有点飘", "20:16", sender = "Anna Chen"),
        WxMessage("m5", "配图", "20:17", sender = "Anna Chen", kind = WxMsgKind.IMAGE, photoSeed = 2),
        WxMessage("m6", "我把强调色压到 #06AD56 试了一版，早上给你", "20:18", fromMe = true),
        WxMessage("m7", "那版配色我再调一版发你", "10:24", sender = "Anna Chen", kind = WxMsgKind.VOICE, voiceSeconds = 8),
    ),
    "group_design" to listOf(
        WxMessage("g1", "林小满 邀请 唐一诺 加入群聊", "", kind = WxMsgKind.SYSTEM),
        WxMessage("g2", "周五评审记得带 pad", "09:52", sender = "林小满"),
        WxMessage("g3", "我把 27 个页面的清单同步到文档了", "09:55", sender = "江屿", kind = WxMsgKind.LINK),
        WxMessage("g4", "收到，我今晚把登录页的次级入口收一收", "09:58", fromMe = true),
        WxMessage("g5", "设计稿-v2-final.psd", "09:58", sender = "Anna Chen", kind = WxMsgKind.FILE),
    ),
    "mama" to listOf(
        WxMessage("b1", "周末回来吃饭吗", "昨天 18:20", sender = "妈妈"),
        WxMessage("b2", "回，周六下午到", "昨天 18:26", fromMe = true),
        WxMessage("b3", "给你转了点钱，别省着", "昨天 18:27", sender = "妈妈", kind = WxMsgKind.TRANSFER, cardTitle = "¥ 500.00"),
        WxMessage("b4", "记得按时吃饭", "昨天 18:28", sender = "妈妈"),
    ),
    "jiang" to listOf(
        WxMessage("c1", "那部片子你看了吗", "昨天 21:02", sender = "江屿"),
        WxMessage("c2", "还没，今晚补", "昨天 21:04", fromMe = true),
        WxMessage("c3", "语音", "昨天 21:05", sender = "江屿", kind = WxMsgKind.VOICE, voiceSeconds = 12),
    ),
)

/** 通讯录分组（字母索引） */
val wxContactIndex: List<Pair<String, List<WxPerson>>> = wxPeople
    .sortedBy { it.name.firstOrNull()?.uppercaseChar() ?: 'Z' }
    .groupBy { p -> (p.name.firstOrNull()?.uppercaseChar() ?: 'Z').toString() }
    .toList()

data class WxMoment(
    val id: String,
    val authorId: String,
    val text: String,
    val whenText: String,
    val photos: Int = 0,
    val likes: List<String> = emptyList(),
    val comments: List<Pair<String, String>> = emptyList(),
    val location: String? = null,
)

val wxMoments: List<WxMoment> = listOf(
    WxMoment(
        "mo1", "lin", "把工位搬到窗边以后，下午四点的光终于能照到桌上了。", "12 分钟前",
        photos = 3, likes = listOf("Anna Chen", "江屿", "唐一诺"),
        comments = listOf("Anna Chen" to "这光也太好了", "唐一诺" to "求同款台灯"),
        location = "杭州 · 天目里",
    ),
    WxMoment(
        "mo2", "zhixia", "一组关于雨天的高光。", "1 小时前",
        photos = 4, likes = listOf("张野", "葛一鸣"),
        comments = listOf("张野" to "第二张的层次绝了"),
    ),
    WxMoment(
        "mo3", "yuran", "第 143 天，风把云吹成了海。", "3 小时前",
        photos = 1, likes = listOf("林小满", "周予然", "郝然", "陆青"),
    ),
    WxMoment(
        "mo4", "jiang", "今天的豆子是耶加，酸得刚刚好。", "昨天 22:10",
        photos = 2, likes = listOf("Anna Chen"),
        comments = listOf("齐北" to "哪家店"),
    ),
    WxMoment(
        "mo5", "tang", "新画的一套表情，正在画第 12 个。", "昨天 19:40",
        photos = 1, likes = listOf("唐一诺", "林小满", "江屿", "陈知夏", "葛一鸣"),
    ),
)

val wxDiscoverFeed: List<WxMoment> = wxMoments.take(3)

data class WxVideo(val id: String, val title: String, val author: String, val likes: String, val seed: Int, val live: Boolean = false)

val wxVideos: List<WxVideo> = listOf(
    WxVideo("v1", "凌晨四点的海边，只有浪和光", "陈知夏", "2.3 万", 0, live = true),
    WxVideo("v2", "一杯手冲的 90 秒", "江屿", "8621", 3),
    WxVideo("v3", "把 6㎡ 阳台改成小花园", "陆青", "1.1 万", 5),
    WxVideo("v4", "城市骑行 · 沿江 20 公里", "郝然", "4372", 2),
)

data class WxMiniApp(val id: String, val name: String, val desc: String, val color: Long)

val wxMiniApps: List<WxMiniApp> = listOf(
    WxMiniApp("mp1", "日程清单", "今天 3 件事", 0xFF3E7BFA),
    WxMiniApp("mp2", "记账本", "本月支出 ¥2,480", 0xFF07C160),
    WxMiniApp("mp3", "地铁码", "扫码进站", 0xFFFA9D3B),
    WxMiniApp("mp4", "天气", "多云 12°", 0xFF12B5B0),
    WxMiniApp("mp5", "共享单车", "附近 8 辆", 0xFF8A6ED6),
    WxMiniApp("mp6", "电影票", "本周热映", 0xFFFA5151),
    WxMiniApp("mp7", "翻译", "拍照即译", 0xFF3E7BFA),
    WxMiniApp("mp8", "发票助手", "抬头管理", 0xFF8A8A8A),
)

data class WxFavorite(val id: String, val title: String, val source: String, val kind: WxFavKind, val whenText: String)

enum class WxFavKind { NOTE, IMAGE, LINK, FILE, VOICE }

val wxFavorites: List<WxFavorite> = listOf(
    WxFavorite("f1", "设计系统 · 间距与字号对照表", "我 · 笔记", WxFavKind.NOTE, "今天 09:12"),
    WxFavorite("f2", "窗边的光（3 张）", "林小满 · 图片", WxFavKind.IMAGE, "今天 08:40"),
    WxFavorite("f3", "一份关于离线优先的清单", "WxLike 团队 · 链接", WxFavKind.LINK, "昨天"),
    WxFavorite("f4", "设计稿-v2-final.psd", "Anna Chen · 文件", WxFavKind.FILE, "昨天"),
    WxFavorite("f5", "语音备忘 0:23", "我 · 语音", WxFavKind.VOICE, "周一"),
    WxFavorite("f6", "耶加雪菲的冲煮参数", "江屿 · 链接", WxFavKind.LINK, "周日"),
)

data class WxCard(val id: String, val name: String, val sub: String, val color: Long)

val wxCards: List<WxCard> = listOf(
    WxCard("c1", "会员卡 · 山野咖啡", "余额 ¥128.00", 0xFF07C160),
    WxCard("c2", "优惠券 · 满 100 减 20", "3 天后过期", 0xFFFA9D3B),
    WxCard("c3", "电影票 · 周六 19:30", "2 张 · 7 排 8 座", 0xFF3E7BFA),
    WxCard("c4", "登机牌 · 10:40 起飞", "T3 · 12 号登机口", 0xFF8A6ED6),
)

val wxStickers: List<String> = listOf(
    "好耶", "OK", "笑哭", "鼓掌", "抱抱", "加油", "无语", "摸鱼",
    "冲", "晚安", "干杯", "比心", "震惊", "叹气", "收到", "嘿嘿",
)

data class WxService(val id: String, val name: String, val color: Long)

val wxServicesGrid: List<WxService> = listOf(
    WxService("s1", "收付款", 0xFF07C160),
    WxService("s2", "钱包", 0xFFFA9D3B),
    WxService("s3", "转账", 0xFF3E7BFA),
    WxService("s4", "红包", 0xFFFA5151),
    WxService("s5", "手机充值", 0xFF12B5B0),
    WxService("s6", "生活缴费", 0xFF8A6ED6),
    WxService("s7", "出行", 0xFF3E7BFA),
    WxService("s8", "火车票机票", 0xFF07C160),
    WxService("s9", "电影演出", 0xFFFA5151),
    WxService("s10", "医疗健康", 0xFF12B5B0),
    WxService("s11", "快递", 0xFF8A8A8A),
    WxService("s12", "更多", 0xFF8A8A8A),
)

data class WxArticle(
    val id: String,
    val title: String,
    val author: String,
    val whenText: String,
    val views: String,
    val seed: Int,
    val summary: String,
)

val wxArticles: List<WxArticle> = listOf(
    WxArticle("a1", "把一个聊天产品的前 27 个界面做对", "WxLike 设计团队", "2 小时前", "1.2 万", 0, "界面不是画出来的，是被约束出来的。"),
    WxArticle("a2", "离线优先：让界面在没有网络时也体面", "WxLike 工程团队", "昨天", "8632", 3, "先保证不崩，再谈体验。"),
    WxArticle("a3", "绿色在深色底上为什么会飘", "Anna Chen", "2 天前", "5210", 5, "感知亮度与饱和度的博弈。"),
)

data class WxSettingItem(val id: String, val label: String, val value: String? = null, val danger: Boolean = false)

data class WxSettingGroup(val title: String?, val items: List<WxSettingItem>)

val wxSettings: List<WxSettingGroup> = listOf(
    WxSettingGroup(null, listOf(
        WxSettingItem("account", "账号与安全", "已保护"),
        WxSettingItem("privacy", "隐私", null),
        WxSettingItem("general", "通用", null),
    )),
    WxSettingGroup("消息", listOf(
        WxSettingItem("notify", "新消息通知", "已开启"),
        WxSettingItem("chat", "聊天", "字体、背景"),
        WxSettingItem("storage", "存储空间", "1.2 GB"),
    )),
    WxSettingGroup("支持", listOf(
        WxSettingItem("help", "帮助与反馈", null),
        WxSettingItem("about", "关于 WxLike", "0.2.0-ui"),
    )),
    WxSettingGroup(null, listOf(
        WxSettingItem("logout", "退出登录", null, danger = true),
    )),
)

/** 首页「+」面板与聊天工具栏的快捷动作 */
val wxQuickActions: List<Pair<String, String>> = listOf(
    "发起群聊" to "群",
    "添加朋友" to "加",
    "扫一扫" to "扫",
    "收付款" to "付",
)

val wxChatTools: List<Pair<String, String>> = listOf(
    "相册" to "图", "拍摄" to "拍", "视频通话" to "话", "位置" to "位",
    "红包" to "包", "转账" to "转", "语音输入" to "音", "收藏" to "藏",
)

/** 新的朋友 */
data class WxFriendRequest(val id: String, val name: String, val source: String, val state: String)

val wxFriendRequests: List<WxFriendRequest> = listOf(
    WxFriendRequest("r1", "苏叶", "来自群聊「WxLike 设计小组」", "接受"),
    WxFriendRequest("r2", "林一野", "来自搜索 WxLike 号", "接受"),
    WxFriendRequest("r3", "K.", "来自扫一扫", "已添加"),
)
