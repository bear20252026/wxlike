package com.wxlike.mobile.ui.v2.pages.discover

/**
 * 发现线纯逻辑层（不依赖 android.* / compose）。
 *
 * 职责：
 *  - 发现主页 7 组顺序 / 文案 / 图标键 / 路由键的唯一事实源（[buildDiscoverGroups]）；
 *  - 朋友圈折叠条数、相对时间格式化等纯函数；
 *  - 每个二级页的四态判定（[DiscoverUiState]）与缺失层文案；
 *  - 附近的人定位权限状态机、扫一扫相机状态机、直播/游戏/小程序结构常量。
 *
 * 约束（架构边界新规）：本文件禁止 import uniffi.wxlike_ffi.*，页面只依赖
 * CoreRepository / UiModel / StateHolder；无真实接口的域一律落到 [DiscoverUiState.Unavailable]，
 * 绝不返回演示数据冒充。
 */

/* ============================================================ 发现主页分组 */

/** 发现线 10 个入口的稳定键（与 WxPage 枚举一一对应，不使用裸 String? 传 id）。 */
enum class DiscoverEntryKey {
    MOMENTS,        // 朋友圈
    CHANNELS,       // 视频号
    LIVE,           // 直播
    SCAN,           // 扫一扫
    LISTEN,         // 听一听
    LOOK,           // 看一看
    SEARCH_HUB,     // 搜一搜
    NEARBY,         // 附近的人
    GAME,           // 游戏
    MINI,           // 小程序
}

/** 主页行右侧摘要类型：直播行需要「灰色标题摘要 + 最近直播头像 + 红点」。 */
enum class DiscoverTrailingKind { NONE, LIVE_RECENT }

/**
 * 发现主页一行的静态描述。
 * @param iconKey 仅用于在 UI 层映射到现有 WxIcons/WxBrandIcons，逻辑层不持有 ImageVector。
 * @param tintToken 颜色令牌名（UI 层映射 WxColor），逻辑层不持有 Color。
 */
data class DiscoverEntry(
    val key: DiscoverEntryKey,
    val label: String,
    val iconKey: String,
    val tintToken: String,
    val trailing: DiscoverTrailingKind = DiscoverTrailingKind.NONE,
)

/** 主页一个白底分组；组间由 UI 放 8dp 浅灰间隙。 */
data class DiscoverGroup(
    val index: Int,
    val entries: List<DiscoverEntry>,
)

/**
 * 目标稿（01-discover-main）分组顺序，逐字对齐：
 *  ① 朋友圈单独一组；
 *  ② 视频号、直播（直播右侧带最近直播头像 + 红点 + 灰色标题摘要）；
 *  ③ 扫一扫、听一听；
 *  ④ 看一看、搜一搜；
 *  ⑤ 附近的人；
 *  ⑥ 游戏；
 *  ⑦ 小程序。
 *
 * 图标全部为细线彩色描边（UI 层映射 WxIcons.Discover.* / WxBrandIcons），
 * 不再使用旧「动态/短视频/推荐/搜索 + 4 组」结构。
 */
fun buildDiscoverGroups(): List<DiscoverGroup> = listOf(
    DiscoverGroup(0, listOf(
        DiscoverEntry(DiscoverEntryKey.MOMENTS, "朋友圈", "moments", "brandMulticolor"),
    )),
    DiscoverGroup(1, listOf(
        DiscoverEntry(DiscoverEntryKey.CHANNELS, "视频号", "shortVideo", "orange"),
        DiscoverEntry(DiscoverEntryKey.LIVE, "直播", "live", "red", DiscoverTrailingKind.LIVE_RECENT),
    )),
    DiscoverGroup(2, listOf(
        DiscoverEntry(DiscoverEntryKey.SCAN, "扫一扫", "scan", "blue"),
        DiscoverEntry(DiscoverEntryKey.LISTEN, "听一听", "listen", "red"),
    )),
    DiscoverGroup(3, listOf(
        DiscoverEntry(DiscoverEntryKey.LOOK, "看一看", "recommend", "yellowRec"),
        DiscoverEntry(DiscoverEntryKey.SEARCH_HUB, "搜一搜", "search", "red"),
    )),
    DiscoverGroup(4, listOf(
        DiscoverEntry(DiscoverEntryKey.NEARBY, "附近的人", "nearby", "blue"),
    )),
    DiscoverGroup(5, listOf(
        DiscoverEntry(DiscoverEntryKey.GAME, "游戏", "game", "brandMulticolor"),
    )),
    DiscoverGroup(6, listOf(
        DiscoverEntry(DiscoverEntryKey.MINI, "小程序", "miniProgram", "purpleMini"),
    )),
)

/** 拍平后的入口顺序（用于索引/测试/键盘可达性）。 */
fun discoverEntryOrder(): List<DiscoverEntryKey> =
    buildDiscoverGroups().flatMap { g -> g.entries.map { it.key } }

fun findDiscoverEntry(key: DiscoverEntryKey): DiscoverEntry? =
    buildDiscoverGroups().flatMap { it.entries }.firstOrNull { it.key == key }

/** 入口所在分组下标（找不到返回 -1）。 */
fun discoverGroupIndexOf(key: DiscoverEntryKey): Int =
    buildDiscoverGroups().indexOfFirst { g -> g.entries.any { it.key == key } }

/* ============================================================ 朋友圈折叠 / 时间 */

/**
 * 朋友圈「余下 N 条 >」折叠判定。
 * @param total 真实动态总数（来自 moment.* 通道；当前无通道时为 0）。
 * @param expanded 用户是否已展开。
 * @param collapsedVisible 折叠态首屏保留条数（目标稿首屏 1 条 + 「余下 N 条」）。
 * @return 折叠态需要展示的「余下」条数；展开或不足时为 0。
 */
fun remainingMoments(
    total: Int,
    expanded: Boolean,
    collapsedVisible: Int = 1,
): Int {
    if (total <= collapsedVisible || expanded) return 0
    return total - collapsedVisible
}

/**
 * 朋友圈相对时间（纯 JVM，不依赖 android.text）。
 * 规则：刚刚 / N分钟前 / N小时前 / N天前；超过 7 天回退为 MM-dd。
 * 时间戳均为 epoch 毫秒；nowMs 由调用方注入以便测试。
 */
fun formatMomentRelative(epochMs: Long, nowMs: Long): String {
    val diff = nowMs - epochMs
    if (diff < 0) return "刚刚"
    val minute = 60_000L
    val hour = 60 * minute
    val day = 24 * hour
    return when {
        diff < minute -> "刚刚"
        diff < hour -> "${diff / minute}分钟前"
        diff < day -> "${diff / hour}小时前"
        diff < 7 * day -> "${diff / day}天前"
        else -> {
            // 不引入 java.time：用固定 31 天近似仅用于极旧数据的兜底，真实通道接入后由 UI 层格式化。
            val days = diff / day
            "约${days}天前"
        }
    }
}

/* ============================================================ 四态模型 */

/**
 * 发现线二级页统一四态（架构边界新规第 4 条）：
 * Loading / Empty / Failed / Unavailable；[Ready] 仅在真实数据到达时使用。
 * 无 feed/live/music/game/mini/POI 接口的域默认 [Unavailable]，写清缺哪一层。
 */
sealed class DiscoverUiState {
    data object Loading : DiscoverUiState()
    data object Empty : DiscoverUiState()
    data class Failed(val message: String) : DiscoverUiState()
    data class Unavailable(val missingLayer: String) : DiscoverUiState()
    data class Ready(val itemCount: Int) : DiscoverUiState()
}

/**
 * 四态判定纯函数（页面只负责把真实仓库结果/权限结果喂进来）。
 * @param loading 是否正在加载
 * @param available 该域是否存在真实数据通道（当前发现线全部为 false，除相机/定位系统能力外）
 * @param error 真实错误信息（非空表示 Failed）
 * @param hasData 真实列表是否非空
 */
fun resolveDiscoverUiState(
    loading: Boolean,
    available: Boolean,
    error: String?,
    hasData: Boolean,
): DiscoverUiState = when {
    loading -> DiscoverUiState.Loading
    !available -> DiscoverUiState.Unavailable(
        "当前 Android 客户端没有该域的真实数据通道（FFI/服务端/媒体平面缺失），" +
            "不展示演示条目，也不产生伪造成功操作。",
    )
    error != null -> DiscoverUiState.Failed(error)
    hasData -> DiscoverUiState.Ready(0)
    else -> DiscoverUiState.Empty
}

/** 每个二级页的缺失层诚实文案（单一事实源，报告与 UI 共用）。 */
enum class DiscoverPageKey(val title: String, val missingLayer: String) {
    MOMENTS(
        "朋友圈",
        "FFI 无 moment.* 方法（动态列表/点赞/评论/发布均未导出）；服务端无 moment 路由；" +
            "无图片/视频媒体平面。当前仅保留封面/头像/信息流骨架与空态，不渲染莲花封面、脐橙广告或任何虚构昵称。",
    ),
    CHANNELS(
        "视频号",
        "FFI 无 video.feed / channels.* 方法；服务端无视频号路由；无视频媒体平面与播放管线。" +
            "不渲染虚构视频与 3.9万/1.1万 等计数。",
    ),
    LIVE(
        "直播",
        "FFI 无 live/rtc.* 方法；服务端无直播路由；无音视频媒体平面与拉流管线。" +
            "不复制任何主播/直播间封面与观看数。",
    ),
    SCAN(
        "扫一扫",
        "相机预览/手电/相册为系统能力（已真实申请 CAMERA 权限并接 Camera2/Photo Picker）；" +
            "但 AI 识别/翻译/记住此刻/记住朋友无识别服务接口，AI 胶囊按钮明确不可用。",
    ),
    LISTEN(
        "听一听",
        "FFI 无 music/audio.* 方法；服务端无音乐目录/推荐/播放路由；无音频媒体平面与播放器。" +
            "不使用 Adele/周兰等虚构歌曲与音乐人。",
    ),
    LOOK(
        "看一看",
        "FFI 无 article/feed/recommend.* 方法；服务端无文章/推荐路由；无图文媒体平面。" +
            "不渲染虚构头条、回答数与点赞数。",
    ),
    SEARCH_HUB(
        "搜一搜",
        "FFI 无 search/hot.* 全局搜索与热榜方法；服务端无搜索/热问路由。" +
            "不伪造 707 讨论/1.3万赞等热问数据。",
    ),
    NEARBY(
        "附近的人",
        "已真实申请 ACCESS_FINE/COARSE_LOCATION 并读取系统定位；但 FFI 无 discovery.location/POI/nearby.* " +
            "方法、服务端无附近用户路由，定位成功也不伪造附近用户。",
    ),
    GAME(
        "游戏",
        "FFI 无 game/center.* 方法；服务端无游戏中心/圈子/动态路由；无游戏媒体平面。" +
            "不复制任何游戏圈子、玩家昵称与动态。",
    ),
    MINI(
        "小程序",
        "FFI 无 miniapp.* 方法（目录/最近使用/启动/支付均未导出）；服务端无小程序路由；" +
            "无小程序包与运行时平面。不硬编码拼多多/政务平台等任何小程序名称与图标。",
    ),
}

/* ============================================================ 附近的人：定位状态机 */

/** 附近的人定位权限/系统状态（真实系统能力，非演示）。 */
enum class NearbyLocationState {
    /** 尚未发起权限请求（进入页面先请求）。 */
    NOT_REQUESTED,
    /** 正在请求系统权限。 */
    REQUESTING,
    /** 已授权且定位可用；但附近用户数据通道缺失 → 仍为 Unavailable。 */
    GRANTED,
    /** 用户拒绝权限。 */
    DENIED,
    /** 用户勾选不再询问 / 永久拒绝。 */
    DENIED_PERMANENTLY,
    /** 系统定位开关关闭或无定位提供者。 */
    LOCATION_DISABLED,
}

/** 目标稿 09 原文案（权限/定位失败时逐字展示，禁止改写）。 */
const val NEARBY_LOCATION_ERROR_TEXT: String =
    "无法获取你的位置信息。请尝试返回后重新进入本功能。"

/** 定位失败类状态 → 目标稿原文；GRANTED/REQUESTING/NOT_REQUESTED 不展示该错误句。 */
fun nearbyErrorText(state: NearbyLocationState): String? = when (state) {
    NearbyLocationState.DENIED,
    NearbyLocationState.DENIED_PERMANENTLY,
    NearbyLocationState.LOCATION_DISABLED,
    -> NEARBY_LOCATION_ERROR_TEXT
    else -> null
}

/**
 * 附近的人最终四态：
 *  - 权限/定位失败 → Failed（文案为目标稿原文，UI 用错误态样式）；
 *  - 已授权但无 nearby 数据通道 → Unavailable（写清缺失层，绝不伪造用户）；
 *  - 请求中 → Loading；其余 → Empty（理论上不会停留）。
 */
fun resolveNearbyState(
    state: NearbyLocationState,
    hasNearbyApi: Boolean = false,
): DiscoverUiState = when {
    state == NearbyLocationState.REQUESTING -> DiscoverUiState.Loading
    state == NearbyLocationState.GRANTED && !hasNearbyApi ->
        DiscoverUiState.Unavailable(DiscoverPageKey.NEARBY.missingLayer)
    state == NearbyLocationState.GRANTED -> DiscoverUiState.Empty
    state == NearbyLocationState.NOT_REQUESTED -> DiscoverUiState.Loading
    else -> DiscoverUiState.Failed(NEARBY_LOCATION_ERROR_TEXT)
}

/* ============================================================ 扫一扫：相机状态机 */

enum class ScanCameraState {
    /** 尚未请求 CAMERA 权限。 */
    NOT_REQUESTED,
    /** 正在请求 CAMERA 权限。 */
    REQUESTING,
    /** 权限被拒（展示去设置/重试，不放假预览）。 */
    PERMISSION_DENIED,
    /** 权限已授、相机正在打开。 */
    OPENING,
    /** 相机预览就绪（真实 Camera2 预览）。 */
    READY,
    /** 设备无可用相机或打开失败。 */
    UNAVAILABLE,
}

/** 预览是否可启动：权限已授且相机可用。 */
fun canStartCameraPreview(permissionGranted: Boolean, cameraAvailable: Boolean): Boolean =
    permissionGranted && cameraAvailable

/** AI 识别是否可用：当前无识别服务接口，恒为 false（按钮明确禁用，不做假成功）。 */
fun isScanAiAvailable(): Boolean = false

/* ============================================================ 结构常量（UI 骨架，非演示数据） */

/** 直播顶部分类（目标稿 04，仅为分类骨架；选中态本地保存，列表无数据）。 */
val LIVE_CATEGORIES: List<String> =
    listOf("推荐", "购物", "助眠", "看剧", "颜值", "资讯", "同城")

/** 游戏顶部页签（目标稿 10）。 */
val GAME_TABS: List<String> = listOf("朋友", "圈子", "找游戏")

/** 小程序「发现小程序」固定分类壳（目标稿 11 的分类名；具体小程序条目无目录接口，不硬编码）。 */
val MINI_CATEGORY_SHELLS: List<String> = listOf("政务民生", "交通出行")

/** 听一听分区标题（目标稿 06，仅骨架标题）。 */
val LISTEN_SECTION_TITLES: List<String> = listOf("推荐歌曲", "推荐音乐人", "推荐专辑")

/** 看一看头条/推荐/问一问骨架文案（结构标签，非虚构文章）。 */
const val LOOK_RECOMMEND_BAND: String = "推荐"
const val LOOK_ASK_ENTRY: String = "问一问"
const val SEARCH_HUB_ASK_ENTRY: String = "问一问"
const val SEARCH_HUB_GO_ASK: String = "前往问一问"
const val MINI_SEARCH_HINT: String = "搜索小程序"
const val MINI_RECENT_TITLE: String = "最近使用"
const val MINI_COMMON_TITLE: String = "我的常用"
const val MINI_MY_MINI: String = "我的小程序"
const val MINI_DISCOVER_BAND: String = "发现小程序"
const val LISTEN_MINI_PLAYER_EMPTY: String = "暂无歌曲"
