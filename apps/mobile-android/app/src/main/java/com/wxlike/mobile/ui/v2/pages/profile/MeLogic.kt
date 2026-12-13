package com.wxlike.mobile.ui.v2.pages.profile

import com.wxlike.mobile.data.model.MeProfileUiModel

/**
 * 「我」页纯 Kotlin 逻辑（架构边界：不依赖 android.* / compose / uniffi，可用 kotlinc + JUnit4 直接跑）。
 *
 * 覆盖：设计图 A 版（local-1200x1246.png）条目顺序与分组、入口可用性/目的地判定、
 * 各缺失层的诚实说明、头部昵称与 ID 脱敏。UI 层只把 [MeEntry.iconKey] 映射到 WxIcons.Me.*Line，
 * 逻辑层不持有 ImageVector（与 DiscoverLogic 同一口径）。
 */

/** 我页 7 个二级入口（按设计图 A 版自上而下顺序）。 */
enum class MeEntryKey {
    SERVICES,
    FAVORITES,
    MOMENTS,
    WORKS,
    SHOP_CARDS,
    STICKERS,
    SETTINGS,
}

/** 入口落地形态：BLOCKED_SCREEN=本线新建的显式 Unavailable 屏；EXISTING_ROUTE=复用既有真实路由。 */
enum class MeEntryKind { BLOCKED_SCREEN, EXISTING_ROUTE }

/**
 * 我页菜单条目。
 * @param group 白卡分组序号（0=服务单卡；1=收藏/朋友圈/作品/小店与卡包/表情；2=设置单卡）。
 * @param iconKey UI 层映射 WxIcons.Me.*Line 的稳定键。
 * @param destination 强类型目的地键（UI 层映射到 WxDestination sealed）。
 * @param blocked true=进入后为显式 Unavailable 空态（缺后端层）；false=跳到既有真实目标。
 */
data class MeEntry(
    val key: MeEntryKey,
    val label: String,
    val iconKey: String,
    val group: Int,
    val destination: String,
    val kind: MeEntryKind,
    val blocked: Boolean,
    val reason: String = "",
)

/** 目的地字符串键（UI 层 when 映射到 WxDestination，禁止裸 String 路由）。 */
object MeDestKeys {
    const val SERVICES = "me_services"
    const val FAVORITES = "me_favorites"
    const val MOMENTS = "me_moments"
    const val WORKS = "me_works"
    const val SHOP_CARDS = "me_shop_cards"
    const val STICKERS = "me_stickers"
    const val SETTINGS = "me_settings"
    const val PROFILE_EDIT = "me_profile_edit"
    const val MY_CODE = "me_my_code"
}

/* ---------------- 缺失层说明（写明缺哪一层，禁止用设计图示例内容填充） ---------------- */

const val ME_SERVICES_REASON =
    "「服务」聚合九宫格缺失：CoreRepository 没有 services()/serviceGrid() 投影，data 层未接通服务聚合层，" +
        "本线不跨引旧钱包页、也不渲染设计图里的理财/出行/缴费等示例网格。" +
        "注：walletBalance/walletStatement 资金通道已在 data 层存在，但「服务」入口的聚合服务项与路由未在本线接通。"

const val ME_FAVORITES_REASON =
    "收藏列表读取缺失：CoreRepository 仅有 favoriteMessage(...) 写快照（把一条消息收藏），" +
        "没有 favorites()/favoriteList() 查询投影；FFI 无 favorite.* 列表方法、服务端无收藏路由与媒体平面，" +
        "因此不复制设计图中的示例收藏条目。"

const val ME_WORKS_REASON =
    "作品（个人动态/贴图作品聚合）缺失：FFI 无 works/creation/sticker.* 作品列表与发布投影，" +
        "服务端无作品路由与图片/视频媒体平面；不伪造作品封面、数量与点赞。"

const val ME_SHOP_CARDS_REASON =
    "小店与卡包缺失：FFI 无 shop.*/card.* 方法，服务端无电商/卡券/核销路由与商品媒体平面；" +
        "walletBalance 仅为钱包余额，不等同于卡包/小店；不渲染设计图中的示例卡券与商品。"

/** 朋友圈：复用发现线 DiscoverMomentsPage（其自身在无 moment.* 时落 Unavailable）。 */
const val ME_MOMENTS_DELEGATE_NOTE =
    "朋友圈复用发现线 MOMENTS_HOME（DiscoverMomentsPage）；FFI 无 moment.*、服务端无路由、无媒体平面，" +
        "目标页默认 Unavailable 空态，不塞莲花封面/广告/示例动态。"

/** 表情：本地内置表情可真实发送；表情商店/下载/添加缺 sticker.* 资源平面。 */
const val ME_STICKERS_DELEGATE_NOTE =
    "表情复用既有 STICKERS 路由：本地内置表情已进 APK 并可作为 text 消息发送；" +
        "sticker.* 商店/下载/添加仍缺服务端资源平面。"

/** 设置：复用既有 SETTINGS 路由（登出/连接态/发件箱为真实动作，其余二级设置页 BLOCKED）。 */
const val ME_SETTINGS_DELEGATE_NOTE =
    "设置复用既有 SETTINGS 路由：登出、服务器地址、连接态、发件箱状态与手动补发为真实动作；" +
        "其余二级设置项缺 settings.* 持久化，由目标页自行诚实标注。"

/**
 * 设计图 A 版（local-1200x1246.png）条目顺序与分组：
 * 组0 服务；组1 收藏 / 朋友圈 / 作品 / 小店与卡包 / 表情；组2 设置。
 */
fun buildMeEntries(): List<MeEntry> = listOf(
    MeEntry(
        key = MeEntryKey.SERVICES, label = "服务", iconKey = "service", group = 0,
        destination = MeDestKeys.SERVICES, kind = MeEntryKind.BLOCKED_SCREEN, blocked = true,
        reason = ME_SERVICES_REASON,
    ),
    MeEntry(
        key = MeEntryKey.FAVORITES, label = "收藏", iconKey = "favorite_cube", group = 1,
        destination = MeDestKeys.FAVORITES, kind = MeEntryKind.BLOCKED_SCREEN, blocked = true,
        reason = ME_FAVORITES_REASON,
    ),
    MeEntry(
        key = MeEntryKey.MOMENTS, label = "朋友圈", iconKey = "moments", group = 1,
        destination = MeDestKeys.MOMENTS, kind = MeEntryKind.EXISTING_ROUTE, blocked = false,
        reason = ME_MOMENTS_DELEGATE_NOTE,
    ),
    MeEntry(
        key = MeEntryKey.WORKS, label = "作品", iconKey = "works", group = 1,
        destination = MeDestKeys.WORKS, kind = MeEntryKind.BLOCKED_SCREEN, blocked = true,
        reason = ME_WORKS_REASON,
    ),
    MeEntry(
        key = MeEntryKey.SHOP_CARDS, label = "小店与卡包", iconKey = "shop_awning", group = 1,
        destination = MeDestKeys.SHOP_CARDS, kind = MeEntryKind.BLOCKED_SCREEN, blocked = true,
        reason = ME_SHOP_CARDS_REASON,
    ),
    MeEntry(
        key = MeEntryKey.STICKERS, label = "表情", iconKey = "emoji_grin", group = 1,
        destination = MeDestKeys.STICKERS, kind = MeEntryKind.EXISTING_ROUTE, blocked = false,
        reason = ME_STICKERS_DELEGATE_NOTE,
    ),
    MeEntry(
        key = MeEntryKey.SETTINGS, label = "设置", iconKey = "settings_gear", group = 2,
        destination = MeDestKeys.SETTINGS, kind = MeEntryKind.EXISTING_ROUTE, blocked = false,
        reason = ME_SETTINGS_DELEGATE_NOTE,
    ),
)

/** 按白卡分组返回（组号升序、组内保持设计图顺序）。 */
fun meEntryGroups(entries: List<MeEntry> = buildMeEntries()): List<List<MeEntry>> =
    entries.groupBy { it.group }.toSortedMap().values.toList()

/** 入口是否为「本线显式 Unavailable 屏」（true=缺后端层，点进去是空态说明页）。 */
fun isMeEntryBlocked(key: MeEntryKey): Boolean =
    buildMeEntries().firstOrNull { it.key == key }?.blocked ?: true

/** 入口是否跳到既有真实路由（朋友圈/表情/设置）。 */
fun isMeEntryExistingRoute(key: MeEntryKey): Boolean =
    buildMeEntries().firstOrNull { it.key == key }?.kind == MeEntryKind.EXISTING_ROUTE

/** 取入口缺失层/委托说明；未知键返回空串（不臆造文案）。 */
fun meEntryReason(key: MeEntryKey): String =
    buildMeEntries().firstOrNull { it.key == key }?.reason ?: ""

/** 按目的地键查条目（UI 路由映射用）；未知键返回 null。 */
fun meEntryByDestination(destination: String): MeEntry? =
    buildMeEntries().firstOrNull { it.destination == destination }

/* ---------------- 头部资料展示（真实 me() 投影；无 wxId 不伪造） ---------------- */

/** 头部昵称：优先真实 displayName；无资料时给诚实占位（加载/失败态由 UI 状态机另行覆盖）。 */
fun meHeaderName(profile: MeProfileUiModel?): String =
    profile?.displayName?.takeIf { it.isNotBlank() } ?: "未登录"

/**
 * 头部 ID 行：FfiProfile 无 wxId，只展示真实 userId 并做中段脱敏（head/tail 保留）。
 * 无 userId 时返回「WxLike ID：暂不可用」，绝不编造微信号。
 */
fun meHeaderIdLine(profile: MeProfileUiModel?): String {
    val uid = profile?.userId?.trim().orEmpty()
    return if (uid.isBlank()) "WxLike ID：暂不可用" else "WxLike ID：${maskMeId(uid)}"
}

/**
 * 中段脱敏：保留头 [head] 位与尾 [tail] 位，中间以 * 替代；长度不足时保留头部、其余掩码。
 * 与通讯录 maskMiddle 同口径，收口在我页纯逻辑内便于单测。
 */
fun maskMeId(value: String, head: Int = 4, tail: Int = 4): String {
    if (value.isEmpty()) return ""
    if (value.length <= head + tail) {
        return value.mapIndexed { i, c -> if (i < head) c else '*' }.joinToString("")
    }
    val keepHead = value.take(head)
    val keepTail = value.takeLast(tail)
    val maskLen = (value.length - head - tail).coerceAtLeast(1)
    return keepHead + "*".repeat(maskLen) + keepTail
}
